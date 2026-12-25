#!/usr/bin/env python3
"""Precision and recall of `vimanam diff` breaking verdicts on labelled version pairs.

The corpus, the labelling rubric and the labels are in `scripts/labelled-accuracy/`.
The labels were made by AI agents before any tool had run on the corpus. No person
checked them.

    # Download the pinned inputs and check their SHA-256.
    python3 scripts/benchmark-labelled-accuracy.py fetch

    # Score Vimanam and the baselines, and write the results.
    python3 scripts/benchmark-labelled-accuracy.py run --binary target/release/vimanam \\
        --output scripts/benchmark-labelled-accuracy-v29-results.json

    # What CI runs: Vimanam only, against the committed results.
    python3 scripts/benchmark-labelled-accuracy.py gate --binary target/release/vimanam

    # After a change in Vimanam's change IDs: bind the new IDs to the labels.
    python3 scripts/benchmark-labelled-accuracy.py bind --binary target/release/vimanam

    # Every change with both sides and no tool verdict, for labelling a sample again.
    python3 scripts/benchmark-labelled-accuracy.py worksheet --pair gitea-1.23.8-1.24.0

Standard library only. `run` also needs `yq` (for YAML inputs), `oasdiff`, `buf` and
`graphql-inspector`. Tools run one at a time under a memory cap, a time limit and an
output cap. Inputs are downloaded text: nothing from them is executed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
DATA = HERE / "labelled-accuracy"
sys.dont_write_bytecode = True
sys.path.insert(0, str(DATA))
import compare  # noqa: E402
import match  # noqa: E402

RESULTS = HERE / "benchmark-labelled-accuracy-v29-results.json"
LABELS = ("breaking", "needs-review", "non-breaking", "out-of-scope")
VERDICT = {"breaking": "breaking", "review": "needs-review", "non_breaking": "non-breaking"}
MEMORY_CAP = 4 << 30
OUTPUT_CAP = 300 << 20
TIME_LIMIT = 300


class Problem(SystemExit):
    def __init__(self, message: str):
        super().__init__(f"error: {message}")


# ------------------------------------------------------------------- inputs

def load_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path: Path, value) -> None:
    path.write_text(json.dumps(value, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


def corpus(only: list[str] | None = None) -> list[dict]:
    pairs = load_json(DATA / "corpus.json")["pairs"]
    if unknown := set(only or []) - {p["id"] for p in pairs}:
        raise Problem(f"no such pair: {', '.join(sorted(unknown))}")
    return [p for p in pairs if not only or p["id"] in only]


def labels_path(pair: dict) -> Path:
    return DATA / "labels" / f"{pair['id']}.json"


def download(repo: str, commit: str, path: str) -> bytes:
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    quoted = urllib.request.quote(path)
    if token:
        request = urllib.request.Request(f"https://api.github.com/repos/{repo}/contents/{quoted}?ref={commit}",
                                         headers={"Accept": "application/vnd.github.raw", "Authorization": f"Bearer {token}"})
    else:
        request = urllib.request.Request(f"https://raw.githubusercontent.com/{repo}/{commit}/{quoted}")
    for attempt in range(4):
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                return response.read()
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            if attempt == 3 or getattr(error, "code", 500) in (401, 403, 404):
                raise Problem(f"can't download {repo}@{commit[:12]}:{path}: {error}") from error
            time.sleep(2 ** attempt * 2)
    raise AssertionError


def fetch(pairs: list[dict], cache: Path) -> None:
    for pair in pairs:
        for side in ("old", "new"):
            for f in pair[side]["files"]:
                dest = cache / pair["id"] / side / f["path"]
                if not dest.exists():
                    data = download(pair["repo"], pair[side]["commit"], f["path"])
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    dest.write_bytes(data)
                if (got := hashlib.sha256(dest.read_bytes()).hexdigest()) != f["sha256"]:
                    raise Problem(f"{pair['id']} {side} {f['path']}: SHA-256 is {got}, corpus.json has {f['sha256']}")


def document(path: Path):
    """An OpenAPI document as JSON. YAML goes through yq, which doesn't execute anything."""
    if path.suffix in (".yaml", ".yml"):
        out = subprocess.run(["yq", "-p=yaml", "-o=json", "-I=0", ".", str(path)], capture_output=True, check=True).stdout
        return json.loads(out)
    return json.loads(path.read_text(encoding="utf-8"))


def sides(pair: dict, cache: Path):
    return [cache / pair["id"] / s / pair[s]["files"][0]["path"] for s in ("old", "new")]


def structural(pair: dict, cache: Path) -> list[dict]:
    if pair["format"] == "protobuf":
        root = pair.get("proto_root") or ""
        texts = [{str(Path(f["path"]).relative_to(root)): (cache / pair["id"] / s / f["path"]).read_text(encoding="utf-8")
                  for f in pair[s]["files"]} for s in ("old", "new")]
        return compare.protobuf(*texts)
    if pair["format"] == "graphql":
        return compare.graphql(*(p.read_text(encoding="utf-8") for p in sides(pair, cache)))
    return compare.openapi(*(document(p) for p in sides(pair, cache)))


# -------------------------------------------------------------------- tools

def capped(command: list[str], ok: tuple[int, ...], cwd: Path | None = None) -> str:
    """Run one command, killing it when it goes over a cap, and return its output."""
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        process = subprocess.Popen(command, stdout=out, stderr=err, cwd=cwd)
        start, why = time.monotonic(), None
        while process.poll() is None:
            probe = subprocess.run(["ps", "-o", "rss=", "-p", str(process.pid)], capture_output=True, text=True).stdout.strip()
            if int(probe or 0) * 1024 > MEMORY_CAP:
                why = "memory cap"
            elif os.fstat(out.fileno()).st_size > OUTPUT_CAP:
                why = "output cap"
            elif time.monotonic() - start > TIME_LIMIT:
                why = "time limit"
            if why:
                process.kill()
                process.wait()
                raise Problem(f"{command[0]} went over the {why}")
            time.sleep(0.02)
        out.seek(0)
        err.seek(0)
        text, errors = out.read().decode("utf-8", "replace"), err.read().decode("utf-8", "replace")
    if process.returncode not in ok:
        raise Problem(f"{' '.join(command[:3])} exited {process.returncode}: {errors[-400:]}")
    return text


def vimanam_changes(pair: dict, cache: Path, binary: str) -> list[dict]:
    """The v2 records of a pair, each ID once. A protobuf pair is compared file by file."""
    base = {s: cache / pair["id"] / s for s in ("old", "new")}
    runs = []
    if pair["format"] == "protobuf":
        both = [f["path"] for f in pair["old"]["files"] if f["path"] in {g["path"] for g in pair["new"]["files"]}]
        roots = ["--old-proto-path", str(base["old"] / (pair.get("proto_root") or "")),
                 "--new-proto-path", str(base["new"] / (pair.get("proto_root") or ""))]
        runs = [[str(base["old"] / p), str(base["new"] / p), *roots] for p in both]
    else:
        runs = [[str(p) for p in sides(pair, cache)]]
    found: dict[str, dict] = {}
    for args in runs:
        for change in json.loads(capped([binary, "diff", *args, "--format", "json", "--omit-surfaces"], (0,)))["changes"]:
            found.setdefault(change["id"], change)
    return list(found.values())


def oasdiff_findings(pair: dict, cache: Path, index: match.Index) -> list[dict]:
    docs = [document(p) for p in sides(pair, cache)]
    with tempfile.TemporaryDirectory() as tmp:
        paths = []
        for name, doc in zip(("old.json", "new.json"), docs):
            paths.append(str(Path(tmp) / name))
            Path(paths[-1]).write_text(json.dumps(doc, indent=1), encoding="utf-8")
        items = json.loads(capped(["oasdiff", "changelog", "--format", "json", "--include-path-params", *paths], (0,)) or "[]") or []
    walker = match.Walker(*docs)
    verdict = {3: "breaking", 2: "needs-review", 1: "non-breaking"}
    return [{"covers": match.oasdiff(index, i, walker), "verdict": verdict[i["level"]], "rule": i["id"],
             "what": f"{i['id']}: {i.get('operation', '')} {i.get('path', '')} {i['text']}"} for i in items]


def inspector_rule(message: str) -> str:
    """graphql-inspector's text output has no rule names, so name the shape of the sentence."""
    if re.search(r"^Description |\bdescription\b", message[:200]):
        return "description"
    return re.sub(r"\S*[A-Z@`']\S*", "_", message)[:60].strip()


def inspector_findings(pair: dict, cache: Path, index: match.Index) -> list[dict]:
    with tempfile.TemporaryDirectory() as tmp:
        paths = []
        for source, name in zip(sides(pair, cache), ("old", "new")):
            paths.append(str(Path(tmp) / (name + (".json" if source.suffix == ".json" else ".graphql"))))
            Path(paths[-1]).write_bytes(source.read_bytes())
        text = capped(["graphql-inspector", "diff", *paths], (0, 1))
    found = []
    for line in re.sub(r"\x1b\[[0-9;]*m", "", text).splitlines():
        if m := re.search(r"([✖⚠✔])\s+(.*)$", line):
            verdict = {"✖": "breaking", "⚠": "needs-review", "✔": "non-breaking"}[m[1]]
            found.append({"covers": match.inspector(index, m[2]), "verdict": verdict, "rule": inspector_rule(m[2]), "what": m[2]})
    return found


def buf_findings(pair: dict, cache: Path, index: match.Index, category: str) -> list[dict]:
    root = pair.get("proto_root") or ""
    old, new = (cache / pair["id"] / s / root for s in ("old", "new"))
    config = json.dumps({"version": "v1", "breaking": {"use": [category]}})
    text = capped(["buf", "breaking", ".", "--against", str(old.resolve()), "--config", config, "--error-format", "json"], (0, 100), cwd=new)
    found = []
    for item in map(json.loads, text.splitlines()):
        source = (new / item["path"]).read_text(encoding="utf-8") if (new / item["path"]).exists() else (old / item["path"]).read_text(encoding="utf-8")
        package = re.search(r"(?m)^\s*package\s+([\w.]+)\s*;", source)
        maps = {}
        for name, message in compare.Proto((old / item["path"]).read_text(encoding="utf-8"), item["path"]).parse()["messages"].items():
            for number, f in message["fields"].items():
                if f["type"].startswith("map<"):
                    entry = "".join(w[:1].upper() + w[1:] for w in f["name"].split("_")) + "Entry"
                    maps[f"{name}.{entry}".split(".", len(package[1].split(".")) if package else 0)[-1]] = number
        found.append({"covers": match.buf(index, item, package[1] if package else "", maps), "verdict": "breaking", "rule": item["type"],
                      "what": f"{item['type']}: {item['message']}"})
    return found


# ------------------------------------------------------------------- labels

def load_labels(pair: dict) -> dict:
    path = labels_path(pair)
    if not path.exists():
        raise Problem(f"{pair['id']} has no labels file")
    data = load_json(path)
    rules = load_json(DATA / "labels" / "rules.json")["rules"]
    seen = set()
    for e in data["entries"]:
        where = f"{pair['id']}: {e.get('coordinate')}"
        if e.get("label") not in LABELS:
            raise Problem(f"{where} has no valid label")
        if e["coordinate"] in seen:
            raise Problem(f"{where} is labelled twice")
        seen.add(e["coordinate"])
        if "rule" in e and (e["rule"] not in rules or rules[e["rule"]]["label"] != e["label"]):
            raise Problem(f"{where} doesn't agree with rule {e['rule']}")
        if "rule" not in e and not e.get("reason"):
            raise Problem(f"{where} has neither a rule nor a reason")
    for change_id, bound in data.get("ids", {}).items():
        for c in bound.get("covers", []):
            if c not in seen:
                raise Problem(f"{pair['id']}: {change_id} is bound to {c}, which has no label")
        if not bound.get("covers") and bound.get("label") not in LABELS:
            raise Problem(f"{pair['id']}: {change_id} has neither a coordinate nor a label")
    return data


def check_coordinates(pair: dict, data: dict, rows: list[dict]) -> None:
    """Every raw change has a label and every label has a raw change."""
    want, have = {r["coordinate"] for r in rows}, {e["coordinate"] for e in data["entries"]}
    if want != have:
        raise Problem(f"{pair['id']}: {len(want - have)} unlabelled changes {sorted(want - have)[:3]}, "
                      f"{len(have - want)} orphaned labels {sorted(have - want)[:3]}")


def check_ids(pair: dict, data: dict, changes: list[dict]) -> None:
    want, have = {c["id"] for c in changes}, set(data.get("ids", {}))
    if want != have:
        example = next(({"kind": c["native_kind"], "native": c["native"]} for c in changes if c["id"] not in have), None)
        raise Problem(f"{pair['id']}: {len(want - have)} change IDs without a label (first: {json.dumps(example)[:300]}), "
                      f"{len(have - want)} labelled IDs that are no longer reported {sorted(have - want)[:2]}. "
                      "If the change is deliberate, run `bind` and label what it lists.")


def record_label(index: match.Index, bound: dict) -> str:
    """The label of one record: its own, or the strictest of the changes it covers."""
    if "label" in bound:
        return bound["label"]
    top = index.strictest(bound["covers"])
    return index.label(top[0]) if top else "out-of-scope"


def derived(index: match.Index, change: dict, covers: list[str]) -> dict | None:
    """Labels for records that restate a labelled edit from another side. See RUBRIC.md."""
    kind, native = change["kind"], change["native"]
    if native["format"] == "openapi" and change["native_kind"] == "surface_changed":
        fixed = {"type_added": ("non-breaking", "D1"), "type_removed": ("needs-review", "D2"),
                 "service_added": ("non-breaking", "D3"), "service_removed": ("needs-review", "D4")}.get(kind)
        if fixed:
            return {"covers": covers, "label": fixed[0], "derived": fixed[1]}
        if not covers and "structural" in (change.get("details") or {}):
            return {"covers": [], "label": "needs-review", "derived": "D5"}
    if change["native_kind"] == "DEPRECATION_REASON_CHANGED":
        return {"covers": [], "label": "non-breaking", "derived": "D6"}
    if native["format"] == "protobuf" and kind.endswith("_added") and any(c.endswith("#package") for c in covers):
        return {"covers": [], "label": "non-breaking", "derived": "D7"}
    return None


def bind(pairs: list[dict], cache: Path, binary: str) -> int:
    """Bind change IDs to labels. Prints what it can't place, without any severity."""
    left = 0
    for pair in pairs:
        data = load_labels({**pair})
        index, changes = match.Index(data["entries"]), vimanam_changes(pair, cache, binary)
        context, before, ids = match.context(changes), data.get("ids", {}), {}
        for change in sorted(changes, key=lambda c: c["id"]):
            covers = match.vimanam(index, pair["format"], change, context)
            if special := derived(index, change, covers):
                ids[change["id"]] = special
            elif covers:
                ids[change["id"]] = {"covers": covers}
            elif "label" in before.get(change["id"], {}):
                ids[change["id"]] = before[change["id"]]
            else:
                left += 1
                print(f"{pair['id']} {change['id']} {change['native_kind']} {json.dumps(change['native'])[:260]} {json.dumps(change.get('details'))[:260]}")
        data["ids"] = ids
        write_json(labels_path(pair), data)
    print(f"{left} change IDs need a label")
    return 1 if left else 0


# ------------------------------------------------------------------ scoring

def verdicts(findings: list[dict]) -> dict[str, str]:
    """One verdict per change: the strictest a tool gave in any record about it."""
    out: dict[str, str] = {}
    for f in findings:
        for c in f["covers"]:
            if c not in out or match.RANK[f["verdict"]] > match.RANK[out[c]]:
                out[c] = f["verdict"]
    return out


def truth(entry: dict, view: str) -> str:
    if view == "documents_only":
        return entry.get("face_value", entry["label"])
    if view == "wire":
        return "breaking" if "wire" in entry.get("impacts", []) else "non-breaking" if entry["label"] != "needs-review" else "needs-review"
    return entry["label"]


def tool_rows(data: dict, findings: list[dict], view: str = "labels") -> list[tuple]:
    """(label, verdict, coordinate) for every labelled change, then for findings about none."""
    said = verdicts(findings)
    rows = [(truth(e, view), said.get(e["coordinate"]), e["coordinate"]) for e in data["entries"] if e["label"] != "out-of-scope"]
    return rows


def vimanam_findings(index: match.Index, data: dict, changes: list[dict], impact: str | None = None) -> list[dict]:
    out = []
    for c in changes:
        bound, verdict = data["ids"][c["id"]], VERDICT[c["severity"]]
        if impact and verdict == "breaking" and impact not in (c.get("impacts") or []):
            verdict = "non-breaking"
        schema = (c.get("details") or {}).get("schema_change") or {}
        where = (c.get("details") or {}).get("direction") or ("response" if c["native"].get("status") else "request" if c["native"].get("parameter_in") else "")
        tail = re.sub(r"/(properties|required|enum|anyOf|oneOf|allOf)/[^/]+$", r"/\1/*", schema.get("pointer", ""))
        rule = " ".join(x for x in (c["native_kind"], where, "/".join(tail.split("/")[-2:]) if tail.endswith("/*") else tail.split("/")[-1],
                                    schema.get("operation", "")) if x)
        covers = bound["covers"]
        if "label" not in bound:
            covers = index.strictest(covers) if c["native_kind"] == "surface_changed" else covers
        elif "derived" in bound:
            covers = []
        out.append({"id": c["id"], "covers": covers, "verdict": verdict, "rule": rule, "label": record_label(index, bound),
                    "restates": "derived" in bound or bool(c.get("same_edit_as")), "impacts": c.get("impacts") or []})
    return out


def records_precision(rows: list[tuple]) -> dict:
    """Of the records that count towards the exit code, how many are about a real break?

    There is no recall here: a second record about a break that another record
    already calls breaking misses nothing.
    """
    called = Counter(label for label, verdict, _ in rows if verdict == "breaking")
    right, wrong, review = called["breaking"], called["non-breaking"], called["needs-review"]
    return {"records": len(rows), "called_breaking": sum(called.values()), "needs_review_called_breaking": review,
            "precision": match.ratio(right, right + wrong), "precision_strict": match.ratio(right, right + wrong + review)}


def tool_versions() -> dict:
    first = lambda *cmd: (subprocess.run(cmd, capture_output=True, text=True).stdout.strip().splitlines() or [""])[0]
    # graphql-inspector doesn't print its version, so read it from the package.
    path = Path(shutil.which("graphql-inspector") or "/").resolve()
    packages = [load_json(p / "package.json") for p in path.parents if (p / "package.json").exists()]
    inspector = next((p["version"] for p in packages if "version" in p), "")
    return {"oasdiff": first("oasdiff", "--version"), "buf": first("buf", "--version"), "graphql-inspector": inspector, "yq": first("yq", "--version")}


def group(pair: dict) -> str:
    """Swagger 2.0 on its own: `oasdiff` is documented for OpenAPI 3."""
    return "" if pair["format"] != "openapi" else "swagger_2" if "2.0" in pair["spec"] else "openapi_3"


def fails(findings: list[dict]) -> bool:
    return any(f["verdict"] == "breaking" for f in findings)


def summarise(per_pair: dict[str, tuple], pairs: list[dict]) -> dict:
    """`per_pair` holds each pair's rows and whether the tool would fail its build."""
    out = {}
    for fmt in ("openapi", "openapi_3", "swagger_2", "protobuf", "graphql", "all"):
        ids = [p["id"] for p in pairs if fmt in (p["format"], group(p), "all") and p["id"] in per_pair]
        if not ids:
            continue
        each = {i: match.score([(a, b) for a, b, _ in per_pair[i][0]]) for i in ids}
        total = match.score([(a, b) for i in ids for a, b, _ in per_pair[i][0]])
        total["average_over_pairs"] = {k: match.average([s[k]["percent"] for s in each.values()]) for k in ("precision", "recall", "surfaced")}
        gates = [{"should": s["labels"]["breaking"] > 0, "did": per_pair[i][1], "named": s["true_positives"] > 0} for i, s in each.items()]
        total["gate"] = match.gate(gates)
        out[fmt] = total
    return out


def evaluate(pairs: list[dict], cache: Path, binary: str, baselines: bool) -> dict:
    per_pair, records, rules = [], defaultdict(list), defaultdict(Counter)
    views: dict[str, dict[str, list]] = defaultdict(dict)
    tool_only = []
    for pair in pairs:
        data = load_labels(pair)
        index = match.Index(data["entries"])
        if shutil.which("yq") or not any(p.suffix in (".yaml", ".yml") for p in sides(pair, cache)):
            check_coordinates(pair, data, structural(pair, cache))
        changes = vimanam_changes(pair, cache, binary)
        check_ids(pair, data, changes)
        found = vimanam_findings(index, data, changes)
        said_here = verdicts(found)
        for f in found:
            records[pair["format"]].append((f["label"], f["verdict"], f["restates"]))
            tally = rules[(pair["format"], f["rule"])]
            tally[(f["label"], f["verdict"])] += 1
            tally["missed"] += any(index.label(c) == "breaking" and said_here[c] != "breaking" for c in f["covers"])
        tools = {"vimanam": found}
        views["vimanam"][pair["id"]] = (tool_rows(data, found), fails(found))
        views["vimanam_documents_only"][pair["id"]] = (tool_rows(data, found, "documents_only"), fails(found))
        if pair["format"] == "protobuf":
            wire = vimanam_findings(index, data, changes, "wire")
            views["vimanam_wire"][pair["id"]] = (tool_rows(data, wire, "wire"), fails(wire))
        if baselines:
            named = {"openapi": lambda: {"oasdiff": oasdiff_findings(pair, cache, index)},
                     "graphql": lambda: {"graphql_inspector": inspector_findings(pair, cache, index)},
                     "protobuf": lambda: {"buf_file": buf_findings(pair, cache, index, "FILE"), "buf_wire": buf_findings(pair, cache, index, "WIRE")}}
            tools.update(named[pair["format"]]())
            for name, findings in tools.items():
                if name == "vimanam":
                    continue
                view = "wire" if name == "buf_wire" else "labels"
                views[name][pair["id"]] = (tool_rows(data, findings, view), fails(findings))
                if view == "labels":
                    views[name + "_documents_only"][pair["id"]] = (tool_rows(data, findings, "documents_only"), fails(findings))
                tool_only += [{"pair": pair["id"], "tool": name, "rule": f["rule"], "verdict": f["verdict"], "what": f["what"][:300]}
                              for f in findings if not f["covers"]]
        said = {name: verdicts(f) for name, f in tools.items()}
        entries = []
        for e in data["entries"]:
            mine = said["vimanam"].get(e["coordinate"])
            if e["label"] == "breaking" or mine == "breaking" or any(s.get(e["coordinate"]) == "breaking" for s in said.values()):
                entries.append({"coordinate": e["coordinate"], "label": e["label"], **({"face_value": e["face_value"]} if "face_value" in e else {}),
                                **({"tags": e["tags"]} if "tags" in e else {}), "verdicts": {n: s.get(e["coordinate"]) for n, s in sorted(said.items())}})
        should = any(e["label"] == "breaking" for e in data["entries"])
        per_pair.append({"pair": pair["id"], "format": pair["format"], "kind": pair["kind"],
                         "labels": dict(sorted(Counter(e["label"] for e in data["entries"]).items())),
                         "build_should_fail": should, "vimanam_records": len(found),
                         "build_fails": {name: fails(fs) for name, fs in sorted(tools.items())},
                         "vimanam": match.score([(a, b) for a, b, _ in views["vimanam"][pair["id"]][0]]), "breaking_changes": entries})
    result = {"tools": {n: summarise(v, pairs) for n, v in sorted(views.items())}, "vimanam_records": {}, "vimanam_rules": {}, "pairs": per_pair}
    for fmt, rows in sorted(records.items()):
        result["vimanam_records"][fmt] = {name: records_precision(part) for name, part in
                                          (("all", rows), ("without_restatements", [r for r in rows if not r[2]]))}
    for (fmt, rule), n in sorted(rules.items()):
        called = {label: n[(label, "breaking")] for label in LABELS if n[(label, "breaking")]}
        if called or n["missed"]:
            result["vimanam_rules"].setdefault(fmt, {})[rule] = {
                "called_breaking": {label: called.get(label, 0) for label in LABELS[:3]},
                "precision": match.ratio(called.get("breaking", 0), called.get("breaking", 0) + called.get("non-breaking", 0)),
                "records_about_missed_breaks": n["missed"]}
    if baselines:
        summary = Counter((t["tool"], t["rule"], t["verdict"]) for t in tool_only)
        result["findings_about_no_labelled_change"] = [{"tool": t, "rule": r, "verdict": v, "count": n} for (t, r, v), n in sorted(summary.items())]
        result["_tool_only"] = tool_only
    return result


def label_statistics(pairs: list[dict]) -> dict:
    out = {}
    for pair in pairs:
        s = out.setdefault(pair["format"], Counter())
        data = load_labels(pair)
        s["pairs"] += 1
        for e in data["entries"]:
            s[e["label"]] += 1
            s["by_stated_rule" if "rule" in e else "one_by_one"] += 1
            s["by_stated_rule_and_checked"] += bool(e.get("checked"))
            s["decided_with_a_source_link"] += "link" in e
            s["evidence_overrides_documents"] += "face_value" in e
        s["change_ids"] += len(data.get("ids", {}))
    return {k: dict(sorted(v.items())) for k, v in sorted(out.items())}


def headline(result: dict) -> None:
    for tool, formats in result["tools"].items():
        for fmt, s in formats.items():
            if fmt == "all" and tool != "vimanam":
                continue
            p, r, u, g = s["precision"], s["recall"], s["surfaced"], s["gate"]
            print(f"{tool:36} {fmt:9} precision {p['hits']}/{p['of']} {p['percent']}  recall {r['hits']}/{r['of']} {r['percent']}  "
                  f"surfaced {u['percent']}  review called breaking {s['needs_review_called_breaking']}  gate right {g['right']['hits']}/{g['pairs']}")


def check_gate(result: dict, committed: dict) -> list[str]:
    """What got worse than the committed results."""
    problems = []
    now = {p["pair"]: p for p in result["pairs"]}
    for pair in committed["pairs"]:
        if pair["pair"] not in now:
            continue
        said = {e["coordinate"]: e["verdicts"].get("vimanam") for e in now[pair["pair"]]["breaking_changes"]}
        for e in pair["breaking_changes"]:
            if e["label"] == "breaking" and e["verdicts"].get("vimanam") == "breaking" and said.get(e["coordinate"]) != "breaking":
                problems.append(f"{pair['pair']}: {e['coordinate']} is a real break and is no longer reported as breaking (now {said.get(e['coordinate'])})")
    if {p["pair"] for p in committed["pairs"]} == set(now):
        for fmt, was in committed["tools"]["vimanam"].items():
            a, b = result["tools"]["vimanam"][fmt]["precision"], was["precision"]
            if a["percent"] is not None and b["percent"] is not None and a["hits"] * b["of"] < b["hits"] * a["of"]:
                problems.append(f"{fmt}: precision fell from {b['percent']}% ({b['hits']}/{b['of']}) to {a['percent']}% ({a['hits']}/{a['of']})")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("fetch", "run", "gate", "bind", "worksheet"))
    parser.add_argument("--binary", default="vimanam", help="the vimanam binary to measure")
    parser.add_argument("--cache", type=Path, default=Path(tempfile.gettempdir()) / "vimanam-labelled-accuracy", help="where inputs are kept")
    parser.add_argument("--pair", action="append", help="only this pair (repeatable)")
    parser.add_argument("--output", type=Path, help="results file for run")
    parser.add_argument("--evidence", type=Path, help="write the baseline findings that match no label to this file")
    parser.add_argument("--baseline", type=Path, default=RESULTS, help="committed results that gate compares with")
    args = parser.parse_args(argv)
    pairs = corpus(args.pair)
    fetch(pairs, args.cache)
    if args.command == "fetch":
        print(f"{len(pairs)} pairs ready in {args.cache}")
    elif args.command == "worksheet":
        for pair in pairs:
            for row in structural(pair, args.cache):
                print(json.dumps({"pair": pair["id"], **row}, ensure_ascii=False))
    elif args.command == "bind":
        return bind(pairs, args.cache, args.binary)
    elif args.command == "gate":
        problems = check_gate(evaluate(pairs, args.cache, args.binary, baselines=False), load_json(args.baseline))
        for p in problems:
            print(f"FAIL {p}")
        print(f"{len(problems)} problems in {len(pairs)} pairs")
        return 1 if problems else 0
    else:
        version = subprocess.run([args.binary, "--version"], capture_output=True, text=True, check=True).stdout.strip()
        result = evaluate(pairs, args.cache, args.binary, baselines=True)
        leftovers = result.pop("_tool_only")
        if args.evidence:
            write_json(args.evidence, leftovers)
        head = {"schema_version": 1, "labels_made_by": "AI agents, no human review", "vimanam": version, "baselines": tool_versions(),
                "label_counts": label_statistics(pairs)}
        if args.output:
            write_json(args.output, {**head, **result})
        headline(result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
