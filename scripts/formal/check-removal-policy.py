#!/usr/bin/env python3
"""Replay Lean's generated CLI input pairs, checking verdicts and stable records."""
import argparse
import json
import subprocess
from copy import deepcopy
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(binary, paths, flags, fmt="json"):
    return subprocess.run(
        [binary, "diff", *paths, "--format", fmt, "--fail-on-breaking", *flags],
        capture_output=True,
        text=True,
        timeout=15,
    )


def matching(document, native_kind):
    candidates = [row for row in document["changes"] if row["native_kind"] == native_kind]
    assert len(candidates) == 1, (native_kind, candidates)
    return candidates[0]


def check(name, base, result, expected, native_kind):
    verdicts = ("breaking", "non_breaking", "review")
    for key in set(base) | set(result):
        if key not in ("changes", "summary"):
            assert base[key] == result[key], (name, key)
    assert len(result["changes"]) == len(base["changes"]), name
    target = matching(result, native_kind)
    assert matching(base, native_kind)["severity"] == expected["base"], name
    assert target["severity"] == expected["severity"], (name, target["severity"], expected)
    for original, actual in zip(base["changes"], result["changes"], strict=True):
        if original["id"] == target["id"]:
            original = {**original, "severity": target["severity"]}
        assert original == actual, (name, original, actual)
    assert set(result["summary"]) == set(base["summary"]), name
    for key, count in result["summary"].items():
        expected_count = (
            sum(row["severity"] == key for row in result["changes"])
            if key in verdicts else base["summary"][key]
        )
        assert count == expected_count, (name, key, count, expected_count)


def replay(binary, root, vector):
    facts = vector["input"]
    expected = vector["output"]
    name = facts["name"]
    paths = [root / f"{side}.{facts['extension']}" for side in ("old", "new")]
    for side, path in zip(("old", "new"), paths, strict=True):
        path.write_text(facts[side], encoding="utf-8")

    flags = ["--exact-paths"] if facts["exact"] else []
    args = facts["args"]
    if args["exclude_extension"] is not None:
        flags += ["--exclude-extension", args["exclude_extension"]]
    base_run = run(binary, paths, flags)
    if args["days"] is not None:
        flags += ["--deprecation-notice-days", str(args["days"])]
    for date in ("old_date", "evaluation_date"):
        if args[date] is not None:
            flag = "--old-snapshot-date" if date == "old_date" else "--evaluation-date"
            flags += [flag, args[date]]
    policy_run = run(binary, paths, flags)
    for outcome in (base_run, policy_run):
        assert outcome.returncode in (0, 3), (name, outcome.returncode, outcome.stderr)
    if expected["gate"] is not None:
        assert policy_run.returncode == expected["gate"], (name, policy_run.returncode, expected)
    base, result = (json.loads(outcome.stdout) for outcome in (base_run, policy_run))
    if facts["extension"] == "proto":
        assert run(binary, paths, ["--breaking", "wire"]).returncode == run(
            binary, paths, flags + ["--breaking", "wire"]
        ).returncode, name
    native_kind = facts["target"]
    check(name, base, result, expected, native_kind)
    assert run(binary, paths, flags, fmt="markdown").returncode == policy_run.returncode, name
    # Independently flip just the guarded verdict and repair its summary. A
    # test that only checks counts, IDs or that the command succeeds could
    # accept this change despite a missing guard.
    corrupted = deepcopy(result)
    row = matching(corrupted, native_kind)
    incorrect = "review" if row["severity"] != "review" else "breaking"
    corrupted["summary"][row["severity"]] -= 1
    corrupted["summary"][incorrect] += 1
    row["severity"] = incorrect
    try:
        check(name, base, corrupted, expected, native_kind)
    except AssertionError:
        pass
    else:
        raise AssertionError(f"{name}: harness accepted a re-rated removal")


def check_invocation(binary, root, vector):
    facts = vector["input"]
    paths = [root / f"{side}.json" for side in ("old", "new")]
    for side, path in zip(("old", "new"), paths, strict=True):
        path.write_text(facts[side], encoding="utf-8")
    valid = ["--deprecation-notice-days", "30",
             "--old-snapshot-date", "2024-02-01", "--evaluation-date", "2024-03-02"]
    review = run(binary, paths, valid + ["--report"], fmt="markdown")
    assert review.returncode == 0, review.stderr
    assert "## Needs review (1)" in review.stdout and "## Breaking changes" not in review.stdout
    assert "## Deltas" in review.stdout
    assert run(binary, paths, [], fmt="markdown").returncode == 3

    output = root / "must-not-exist.md"
    output_flag = ["-o", output]
    for invalid in (
        ["--deprecation-notice-days", "0"],
        ["--old-snapshot-date", "2024-02-01"],
        ["--deprecation-notice-days", "30", "--old-snapshot-date", "1900-02-29"],
        ["--deprecation-notice-days", "30", "--evaluation-date", "2024-03-32"],
        ["--deprecation-notice-days", "30", "--evaluation-date", "2024-3-02"],
        valid + ["--contract", "1"],
    ):
        failed = run(binary, paths, invalid + output_flag)
        assert failed.returncode in (1, 2), (invalid, failed.returncode, failed.stderr)
        assert not output.exists(), invalid

    # A report exclusion can look like removal when the old subject survives.
    surviving = json.loads(facts["old"])
    surviving["paths"]["/old"]["get"]["x-internal"] = True
    paths[1].write_text(json.dumps(surviving), encoding="utf-8")
    excluded = run(binary, paths, valid + ["--exclude-extension", "x-internal=true"])
    assert excluded.returncode == 3, excluded.stderr
    assert matching(json.loads(excluded.stdout), "endpoint_removed")["severity"] == "breaking"
    paths[1].write_text(facts["new"], encoding="utf-8")

    # Prove exact UTC-independent Gregorian handling across century years.
    for old, end in (("1900-02-28", "1900-03-01"), ("2000-02-29", "2000-03-01")):
        passed = run(binary, paths, ["--deprecation-notice-days", "1",
                                     "--old-snapshot-date", old, "--evaluation-date", end])
        assert passed.returncode == 0, (old, end, passed.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    vectors = json.loads((ROOT / "formal/oracle/Removal.json").read_text())
    cases = vectors["functions"][0]["cases"]
    with tempfile.TemporaryDirectory() as tmp:
        binary, root = args.binary.resolve(), Path(tmp)
        for vector in cases:
            replay(binary, root, vector)
        check_invocation(binary, root, cases[0])
    print(f"replayed {len(cases)} Lean deprecation-policy pairs and rejected every mutated verdict")


if __name__ == "__main__":
    main()
