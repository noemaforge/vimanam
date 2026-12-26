#!/usr/bin/env python3
"""Precision and recall of `vimanam diff` breaking verdicts on labelled version pairs.

The corpus, the labelling rubric and the labels are in `scripts/labelled-accuracy/`.
The labels were made by AI agents and no person checked them. They were committed
before this program first ran, but verdicts for the pairs that `corpus.json` marks
with `verdicts_published_before` were already public, and the labeller had read them.

    # Download the pinned inputs and check their SHA-256.
    python3 scripts/benchmark-labelled-accuracy.py fetch

    # Score Vimanam and the baselines, and write the results.
    python3 scripts/benchmark-labelled-accuracy.py run --binary target/release/vimanam \\
        --output scripts/benchmark-labelled-accuracy-v29-results.json

    # What CI runs: Vimanam only, against the verdicts in labelled-accuracy/expected.json.
    python3 scripts/benchmark-labelled-accuracy.py gate --binary target/release/vimanam

    # After a deliberate change of a verdict or a label: show the differences and accept them.
    python3 scripts/benchmark-labelled-accuracy.py update-expected --binary target/release/vimanam

    # After a change in Vimanam's change IDs: bind the new IDs to the labels.
    python3 scripts/benchmark-labelled-accuracy.py bind --binary target/release/vimanam

    # Every change with both sides and no tool verdict, for labelling a sample again.
    python3 scripts/benchmark-labelled-accuracy.py worksheet --pair gitea-1.23.8-1.24.0

Standard library only. YAML inputs need `yq`. `run` also needs `oasdiff`, `buf` and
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

RESULTS = HERE / "benchmark-labelled-accuracy-v29-results.json"  # published, for one release
EXPECTED = DATA / "expected.json"  # what the gate holds the current code to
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


def write_compact(path: Path, value, width: int = 200) -> None:
    """JSON with every value on one line that fits."""
    def text(v, depth: int) -> str:
        flat = json.dumps(v, ensure_ascii=False)
        if not v or not isinstance(v, (dict, list)) or len(flat) + depth <= width and not any(isinstance(x, (dict, list)) and x for x in (v.values() if isinstance(v, dict) else v)):
            return flat
        pad = " " * (depth + 1)
        inner = [f"{json.dumps(k, ensure_ascii=False)}: {text(x, depth + 1)}" for k, x in v.items()] if isinstance(v, dict) else [text(x, depth + 1) for x in v]
        mark = "{}" if isinstance(v, dict) else "[]"
        return f"{mark[0]}\n" + ",\n".join(pad + x for x in inner) + f"\n{' ' * depth}{mark[1]}"
    path.write_text(text(value, 0) + "\n", encoding="utf-8")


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
                if dest.exists() and hashlib.sha256(dest.read_bytes()).hexdigest() == f["sha256"]:
                    continue
                # Missing, or cut short by an earlier run. A second mismatch is a real one.
                data = download(pair["repo"], pair[side]["commit"], f["path"])
                if (got := hashlib.sha256(data).hexdigest()) != f["sha256"]:
                    raise Problem(f"{pair['id']} {side} {f['path']}: SHA-256 is {got}, corpus.json has {f['sha256']}")
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)


def document(path: Path):
    """An OpenAPI document as JSON. YAML goes through yq, which doesn't execute anything."""
    if path.suffix in (".yaml", ".yml"):
        if not shutil.which("yq"):
            raise Problem(f"{path.name} is YAML, and `yq` (github.com/mikefarah/yq) isn't installed. Without it the raw comparison can't be checked.")
        out = subprocess.run(["yq", "-p=yaml", "-o=json", "-I=0", ".", str(path)], capture_output=True, check=True).stdout
        return json.loads(out)
    return json.loads(path.read_text(encoding="utf-8"))


def sides(pair: dict, cache: Path):
    return [cache / pair["id"] / s / pair[s]["files"][0]["path"] for s in ("old", "new")]


def proto_texts(pair: dict, cache: Path) -> list[dict[str, str]]:
    """The `.proto` files of each side, by import path."""
    root = pair.get("proto_root") or ""
    return [{str(Path(f["path"]).relative_to(root)): (cache / pair["id"] / s / f["path"]).read_text(encoding="utf-8")
             for f in pair[s]["files"]} for s in ("old", "new")]


def renamed_package(pair: dict, cache: Path) -> match.Rename | None:
    if pair["format"] != "protobuf":
        return None
    rename = match.Rename(*({path: compare.Proto(text, path).parse() for path, text in side.items()} for side in proto_texts(pair, cache)))
    return rename if rename.packages else None


def structural(pair: dict, cache: Path) -> list[dict]:
    if pair["format"] == "protobuf":
        return compare.protobuf(*proto_texts(pair, cache))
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
    rename, found = renamed_package(pair, cache), []
    package = lambda side, path: (m := re.search(r"(?m)^\s*package\s+([\w.]+)\s*;", (side / path).read_text(encoding="utf-8"))) and m[1] or ""
    for item in map(json.loads, text.splitlines()):
        was = package(old, item["path"]) if (old / item["path"]).exists() else ""
        now = package(new, item["path"]) if (new / item["path"]).exists() else was
        maps = {}
        for name, message in compare.Proto((old / item["path"]).read_text(encoding="utf-8"), item["path"]).parse()["messages"].items():
            for number, f in message["fields"].items():
                if f["type"].startswith("map<"):
                    maps[f"{name}.{match.entry_type(f['name'])}".removeprefix(was + ".")] = number
        found.append({"covers": match.buf(index, item, now, maps, rename, was), "verdict": "breaking", "rule": item["type"],
                      "what": f"{item['type']}: {item['message']}"})
    return found


# ------------------------------------------------------------------- labels

def load_labels(pair: dict, ids_too: bool = True) -> dict:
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
    for change_id, bound in data.setdefault("ids", {}).items():
        bound.setdefault("covers", [])
        if not ids_too:
            continue
        for c in bound["covers"]:
            if c not in seen:
                raise Problem(f"{pair['id']}: {change_id} is bound to {c}, which has no label. Run `bind`.")
        if not bound["covers"] and bound.get("label") not in LABELS:
            raise Problem(f"{pair['id']}: {change_id} has neither a coordinate nor a label")
        if "label" in bound and "derived" not in bound and not bound.get("reason"):
            raise Problem(f"{pair['id']}: {change_id} was labelled by hand and has no reason")
    return data


def check_coordinates(pair: dict, data: dict, rows: list[dict]) -> list[str]:
    """Every raw change has a label and every label has a raw change."""
    want, have = {r["coordinate"] for r in rows}, {e["coordinate"] for e in data["entries"]}
    if want != have:
        return [f"{pair['id']}: {len(want - have)} unlabelled changes {sorted(want - have)[:3]}, "
                f"{len(have - want)} orphaned labels {sorted(have - want)[:3]}"]
    return []


def check_ids(pair: dict, data: dict, changes: list[dict]) -> list[str]:
    want, have = {c["id"] for c in changes}, set(data.get("ids", {}))
    if want != have:
        example = next(({"kind": c["native_kind"], "native": c["native"]} for c in changes if c["id"] not in have), None)
        return [f"{pair['id']}: {len(want - have)} change IDs without a label (first: {json.dumps(example)[:300]}), "
                f"{len(have - want)} labelled IDs that are no longer reported {sorted(have - want)[:2]}. "
                "If the change is deliberate, run `bind` and label what it lists."]
    return []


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
        data = load_labels(pair, ids_too=False)
        index, changes = match.Index(data["entries"]), vimanam_changes(pair, cache, binary)
        context, before, ids = match.context(changes, renamed_package(pair, cache)), data["ids"], {}
        for change in sorted(changes, key=lambda c: c["id"]):
            covers = match.vimanam(index, pair["format"], change, context)
            if special := derived(index, change, covers):
                ids[change["id"]] = special
            elif covers:
                ids[change["id"]] = {"covers": covers}
            elif "label" in (kept := before.get(change["id"], {})) and "derived" not in kept:
                ids[change["id"]] = before[change["id"]]
            else:
                left += 1
                print(f"{pair['id']} {change['id']} {change['native_kind']} {json.dumps(change['native'])[:260]} {json.dumps(change.get('details'))[:260]}")
        data["ids"] = ids
        write_json(labels_path(pair), data)
    print(f"{left} change IDs need a label")
    if left:
        print('Add each to `ids` in its labels file: "vc2_...": {"covers": [], "label": "...", "reason": "..."}')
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


def describe(change: dict) -> str:
    """A record in one line that stays the same when its ID changes."""
    n, d = change["native"], change.get("details") or {}
    if n["format"] == "openapi":
        where = " ".join(str(x) for x in (n.get("method"), n.get("path"), n.get("parameter_in"), n.get("status"), n.get("pointer") or (d.get("schema_change") or {}).get("pointer")) if x)
    else:
        where = n.get("coordinate") or n.get("full_name") or ""
    return f"{change['native_kind']} {change['kind']} {where}".strip()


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
                    "restates": "derived" in bound or bool(c.get("same_edit_as")), "impacts": c.get("impacts") or [],
                    "by": "label" not in bound and "changes" or bound.get("derived", "hand"), "what": describe(c)})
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


def fails(findings: list[dict]) -> bool:
    return any(f["verdict"] == "breaking" for f in findings)


VIEWS = {  # name in the results: whose verdict, and against which reading of the labels
    "vimanam": ("vimanam", "labels"), "vimanam_documents_only": ("vimanam", "documents_only"), "vimanam_wire": ("vimanam_wire", "wire"),
    "oasdiff": ("oasdiff", "labels"), "oasdiff_documents_only": ("oasdiff", "documents_only"),
    "buf_file": ("buf_file", "labels"), "buf_file_documents_only": ("buf_file", "documents_only"), "buf_wire": ("buf_wire", "wire"),
    "graphql_inspector": ("graphql_inspector", "labels"), "graphql_inspector_documents_only": ("graphql_inspector", "documents_only"),
}
GROUPS = {
    "openapi": lambda p: p["format"] == "openapi",
    "openapi_3": lambda p: p["format"] == "openapi" and p["spec"] != "2.0",
    "swagger_2": lambda p: p["spec"] == "2.0",
    "protobuf": lambda p: p["format"] == "protobuf",
    "protobuf_same_package": lambda p: p["format"] == "protobuf" and not p["package_renamed"],
    "graphql": lambda p: p["format"] == "graphql",
    "graphql_without_scalar_names": lambda p: p["format"] == "graphql",
    "all": lambda p: True,
}
EXPOSURE = {"verdicts_published_before": True, "verdicts_new": False}


def collect(pairs: list[dict], cache: Path, binary: str, baselines: bool) -> tuple[list[dict], list[str], list[dict]]:
    """Every tool's verdict on every labelled change, by pair. Problems are listed, not raised."""
    tables, problems, tool_only = [], [], []
    for pair in pairs:
        try:
            data = load_labels(pair)
            problems += check_coordinates(pair, data, structural(pair, cache))
            changes = vimanam_changes(pair, cache, binary)
            problems += check_ids(pair, data, changes)
            index, rename = match.Index(data["entries"]), renamed_package(pair, cache)
            known = [c for c in changes if c["id"] in data["ids"]]
            tools = {"vimanam": vimanam_findings(index, data, known)}
            build = {"vimanam": any(c["severity"] == "breaking" for c in changes)}
            if pair["format"] == "protobuf":
                tools["vimanam_wire"] = vimanam_findings(index, data, known, "wire")
                build["vimanam_wire"] = any(c["severity"] == "breaking" and "wire" in (c.get("impacts") or []) for c in changes)
            if baselines:
                if pair["format"] == "openapi":
                    tools["oasdiff"] = oasdiff_findings(pair, cache, index)
                elif pair["format"] == "graphql":
                    tools["graphql_inspector"] = inspector_findings(pair, cache, index)
                else:
                    tools["buf_file"], tools["buf_wire"] = (buf_findings(pair, cache, index, c) for c in ("FILE", "WIRE"))
        except Problem as problem:
            problems.append(str(problem).removeprefix("error: "))
            continue
        for name, findings in tools.items():
            build.setdefault(name, fails(findings))
            if not name.startswith("vimanam"):
                tool_only += [{"pair": pair["id"], "tool": name, "rule": f["rule"], "verdict": f["verdict"], "what": f["what"][:300]}
                              for f in findings if not f["covers"]]
        said = {name: verdicts(f) for name, f in sorted(tools.items())}
        tables.append({
            "pair": pair["id"], "format": pair["format"], "spec": pair["spec"], "kind": pair["kind"],
            "verdicts_published_before": pair["verdicts_published_before"], "package_renamed": bool(rename),
            "build_should_fail": any(e["label"] == "breaking" for e in data["entries"]), "build_fails": dict(sorted(build.items())),
            "changes": [{**{k: e[k] for k in ("coordinate", "op", "label", "face_value", "tags", "impacts") if k in e},
                         "verdicts": {n: v[e["coordinate"]] for n, v in said.items() if e["coordinate"] in v}} for e in data["entries"]],
            "_records": tools["vimanam"]})
    return tables, problems, tool_only


def metrics(tables: list[dict]) -> dict:
    """Every figure per tool and per kind of edit. Uses only what the results file stores."""
    tools: dict = {}
    for view, (tool, reading) in VIEWS.items():
        for name, wanted in GROUPS.items():
            for exposure in (None, *EXPOSURE):
                if exposure and name.startswith(("protobuf_", "graphql_")):
                    continue
                chosen = [p for p in tables if wanted(p) and tool in p["build_fails"] and (exposure is None or p["verdicts_published_before"] == EXPOSURE[exposure])]
                if not chosen or name == "all" and tool != "vimanam":
                    continue
                skip = "scalar-name" if name == "graphql_without_scalar_names" else None
                rows = {p["pair"]: [(truth(c, reading), c["verdicts"].get(tool)) for c in p["changes"]
                                    if c["label"] != "out-of-scope" and skip not in c.get("tags", [])] for p in chosen}
                each = {i: match.score(r) for i, r in rows.items()}
                total = match.score([x for r in rows.values() for x in r])
                total["average_over_pairs"] = {k: match.average([s[k]["percent"] for s in each.values()]) for k in ("precision", "recall", "surfaced")}
                total["gate"] = match.gate([{"should": s["labels"]["breaking"] > 0, "did": p["build_fails"][tool], "named": s["true_positives"] > 0}
                                            for p, s in zip(chosen, each.values())])
                tools.setdefault(view, {})[name + (f"_{exposure}" if exposure else "")] = total
    edits: dict = {}
    for p in tables:
        for c in p["changes"]:
            kind = match.edit_kind(p["format"], c["coordinate"], c["op"])
            edits.setdefault(p["format"], defaultdict(list))[kind].append((c["label"], c["verdicts"].get("vimanam")))
    return {"tools": tools, "vimanam_by_kind_of_edit": {fmt: {kind: by_edit(rows) for kind, rows in sorted(kinds.items())
                                                             if any(x[0] == "breaking" or x[1] == "breaking" for x in rows)} for fmt, kinds in sorted(edits.items())}}


def by_edit(rows: list[tuple]) -> dict:
    s = match.score(rows)
    return {"labels": s["labels"], "precision": s["precision"], "recall": s["recall"], "surfaced": s["surfaced"],
            "needs_review_called_breaking": s["needs_review_called_breaking"]}


def record_metrics(tables: list[dict]) -> dict:
    records, rules, other = defaultdict(list), defaultdict(Counter), defaultdict(Counter)
    for p in tables:
        labels = {c["coordinate"]: c for c in p["changes"]}
        for f in p["_records"]:
            records[p["format"]].append((f["label"], f["verdict"], f["restates"]))
            tally = rules[(p["format"], f["rule"])]
            tally[(f["label"], f["verdict"])] += 1
            tally["missed"] += any(labels[c]["label"] == "breaking" and labels[c]["verdicts"]["vimanam"] != "breaking" for c in f["covers"])
            if f["by"] != "changes":
                other[(p["format"], "labelled by hand" if f["by"] == "hand" else f["by"])][f"{f['label']}, reported as {f['verdict']}"] += 1
    out: dict = {"vimanam_records": {}, "vimanam_rules": {}, "vimanam_records_about_no_labelled_change": {}}
    for fmt, rows in sorted(records.items()):
        out["vimanam_records"][fmt] = {name: records_precision(part) for name, part in
                                       (("all", rows), ("without_restatements", [r for r in rows if not r[2]]))}
        out["vimanam_records_about_no_labelled_change"][fmt] = {"labelled by hand": {}}
    for (fmt, rule), n in sorted(rules.items()):
        called = {label: n[(label, "breaking")] for label in LABELS if n[(label, "breaking")]}
        if called or n["missed"]:
            out["vimanam_rules"].setdefault(fmt, {})[rule] = {
                "called_breaking": {label: called.get(label, 0) for label in LABELS[:3]},
                "precision": match.ratio(called.get("breaking", 0), called.get("breaking", 0) + called.get("non-breaking", 0)),
                "records_about_missed_breaks": n["missed"]}
    for (fmt, by), n in sorted(other.items()):
        out["vimanam_records_about_no_labelled_change"][fmt][by] = dict(sorted(n.items()))
    return out


def evaluate(pairs: list[dict], cache: Path, binary: str) -> dict:
    """The whole results file, except for the versions of the tools."""
    tables, problems, tool_only = collect(pairs, cache, binary, baselines=True)
    if problems:
        raise Problem("\n  ".join(["the corpus and the labels don't agree", *problems]))
    summary = Counter((t["tool"], t["rule"], t["verdict"]) for t in tool_only)
    result = {"label_counts": label_statistics(pairs), **metrics(tables), **record_metrics(tables),
              "findings_about_no_labelled_change": [{"tool": t, "rule": r, "verdict": v, "count": n} for (t, r, v), n in sorted(summary.items())],
              "pairs": tables, "_tool_only": tool_only}
    for p in tables:
        p["vimanam_records"] = len(p.pop("_records"))
    return result


def check_results(results: dict) -> list[str]:
    """Do published results agree with the labels, and with the verdicts that they store?"""
    problems, again = [], json.loads(json.dumps(metrics(results["pairs"])))
    problems += [f"{key} doesn't follow from the stored verdicts" for key in again if again[key] != results[key]]
    pairs = {p["id"]: p for p in corpus()}
    if [p["pair"] for p in results["pairs"]] != list(pairs):
        return [*problems, "the results and corpus.json have different pairs"]
    for p in results["pairs"]:
        want = [{k: e[k] for k in ("coordinate", "op", "label", "face_value", "tags", "impacts") if k in e} for e in load_labels(pairs[p["pair"]])["entries"]]
        if want != [{k: v for k, v in c.items() if k != "verdicts"} for c in p["changes"]]:
            problems.append(f"{p['pair']}: the results were made with other labels")
        if p["build_should_fail"] != any(e["label"] == "breaking" for e in want):
            problems.append(f"{p['pair']}: build_should_fail doesn't follow from the labels")
    if results["label_counts"] != json.loads(json.dumps(label_statistics(list(pairs.values())))):
        problems.append("label_counts doesn't follow from the labels")
    for fmt, r in results["vimanam_records"].items():
        called = Counter()
        for rule in results["vimanam_rules"][fmt].values():
            called.update(rule["called_breaking"])
        whole = r["all"]
        if whole["precision"] != match.ratio(called["breaking"], called["breaking"] + called["non-breaking"]) or whole["called_breaking"] != sum(called.values()) \
                or whole["precision_strict"] != match.ratio(called["breaking"], sum(called.values())):
            problems.append(f"vimanam_records of {fmt} doesn't follow from vimanam_rules")
    return problems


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
            s["breaking_by_stated_rule"] += "rule" in e and e["label"] == "breaking"
            s["breaking_by_stated_rule_and_checked"] += "rule" in e and e["label"] == "breaking" and bool(e.get("checked"))
        s["change_ids"] += len(data.get("ids", {}))
    return {k: dict(sorted(v.items())) for k, v in sorted(out.items())}


def headline(tools: dict) -> None:
    for tool, groups in tools.items():
        for name, s in groups.items():
            p, r, u, g = s["precision"], s["recall"], s["surfaced"], s["gate"]
            print(f"{tool:33} {name:38} precision {p['hits']}/{p['of']} {p['percent']}  recall {r['hits']}/{r['of']} {r['percent']}  "
                  f"surfaced {u['percent']}  review called breaking {s['needs_review_called_breaking']}  build right {g['right']['hits']}/{g['pairs']}")


# --------------------------------------------------------------------- gate

def expectations(tables: list[dict]) -> dict:
    """What expected.json holds for each pair: the build decision, and [label, verdict] for each change."""
    out = {}
    for p in tables:
        other: dict[str, list] = {}
        for f in sorted((f for f in p["_records"] if f["by"] != "changes"), key=lambda f: (f["what"], f["label"], f["verdict"])):
            n, name = 1, f["what"]
            while name in other:
                n += 1
                name = f"{f['what']} ({n})"
            other[name] = [f["label"], f["verdict"]]
        out[p["pair"]] = {"build": "fails" if p["build_fails"]["vimanam"] else "passes",
                          "changes": {c["coordinate"]: [c["label"], c["verdicts"].get("vimanam", "not reported")] for c in p["changes"]},
                          "records_about_no_labelled_change": other}
    return out


def judge(label: str, was: str, now: str) -> tuple[str, str]:
    """Is the verdict `now` better or worse than `was`, for a change with this label?"""
    if label == "breaking":
        if now == "breaking":
            return "better", "a real break that was missed is now reported as breaking"
        if was == "breaking":
            return "worse", "a real break is no longer reported as breaking"
        if "needs-review" in (was, now):
            return ("better", "a missed real break is now at least sent to review") if now == "needs-review" else ("worse", "a real break is no longer sent to review")
    if label == "non-breaking":
        if now == "breaking":
            return "worse", "a new false alarm"
        if was == "breaking":
            return "better", "a false alarm is gone"
        if "needs-review" in (was, now):
            return ("worse", "a harmless change now needs review") if now == "needs-review" else ("better", "a harmless change no longer needs review")
    return "judgement call", "the label doesn't settle it"


def differences(expected: dict, now: dict) -> list[dict]:
    """Every difference between two sets of expectations, the worst first."""
    found = []

    def add(pair, what, verdict, why, lost=False):
        found.append({"pair": pair, "what": what, "judged": verdict, "why": why, "lost": lost})

    for pair in [*expected, *(p for p in now if p not in expected)]:
        if pair not in now:
            add(pair, "the pair", "judgement call", "has expected verdicts and is no longer in the corpus",
                any(v == ["breaking", "breaking"] for v in expected[pair]["changes"].values()))
            continue
        if pair not in expected:
            add(pair, "the pair", "judgement call", "is new and has no expected verdicts")
            continue
        a, b = expected[pair], now[pair]
        if a["build"] != b["build"]:
            right = "fails" if any(label == "breaking" for label, _ in b["changes"].values()) else "passes"
            add(pair, "the build decision", "better" if b["build"] == right else "worse",
                f"with --fail-on-breaking the build now {b['build']}. Before: {a['build']}. By the labels it should be: {right}")
        for part in ("changes", "records_about_no_labelled_change"):
            for what in [*a[part], *(w for w in b[part] if w not in a[part])]:
                x, y = a[part].get(what), b[part].get(what)
                if x == y:
                    continue
                lost = part == "changes" and x == ["breaking", "breaking"] and (y is None or y[1] != "breaking")
                if x is None:
                    judged, why = "judgement call", f"new. Label {y[0]}, verdict {y[1]}"
                elif y is None:
                    judged, why = "judgement call", f"gone. It had label {x[0]}, verdict {x[1]}"
                elif x[0] != y[0]:
                    judged, why = "judgement call", f"the label was {x[0]} and is now {y[0]}. Verdict: was {x[1]}, now {y[1]}"
                else:
                    judged, why = judge(x[0], x[1], y[1])
                    why = f"{why}. Label {x[0]}, verdict was {x[1]}, now {y[1]}"
                add(pair, what, judged, why, lost)
    order = ("worse", "judgement call", "better")
    return sorted(found, key=lambda d: (not d["lost"], order.index(d["judged"])))


def show(found: list[dict]) -> None:
    for d in found:
        print(f"{d['judged'].upper()}: {d['pair']}: {d['what']}: {d['why']}")


def gate(tables: list[dict], problems: list[str], expected: dict, only: list[str] | None = None) -> int:
    now = expectations(tables)
    skipped = {p["id"] for p in corpus()} - set(now)  # these are in `problems`
    found = differences({k: v for k, v in expected.items() if (not only or k in only) and k not in skipped}, now)
    for p in problems:
        print(f"PROBLEM: {p}")
    show(found)
    if problems or found:
        print(f"\n{len(problems)} problems and {len(found)} differences from {EXPECTED.name}. If they are deliberate, see "
              "\"benchmark-labelled-accuracy.py\" in scripts/README.md for how to accept them.")
        return 1
    print(f"{len(now)} pairs, no difference from {EXPECTED.name}")
    return 0


def update_expected(tables: list[dict], problems: list[str], path: Path, only: list[str] | None = None, accept_lost_breaks: bool = False) -> int:
    """Accept the current verdicts and labels, unless that would hide a lost break."""
    if problems:
        for p in problems:
            print(f"PROBLEM: {p}")
        print("\nNothing was written. Fix these first, usually with `bind`.")
        return 1
    expected = load_json(path)["pairs"] if path.exists() else {}
    now = expectations(tables)
    found = differences({k: v for k, v in expected.items() if not only or k in only}, now)
    show(found)
    lost = [d for d in found if d["lost"]]
    if lost and not accept_lost_breaks:
        print(f"\nNothing was written. {len(lost)} labelled real breaks are no longer reported as breaking. "
              "If that is right, say why in the pull request and use --accept-lost-breaks.")
        return 1
    merged = {**expected, **now} if only else now
    order = [p["id"] for p in corpus() if p["id"] in merged]
    write_compact(path, {"about": "Vimanam's verdicts that CI holds the code to, as [label, verdict]. Written by `update-expected`. Don't edit by hand.",
                         "pairs": {p: merged[p] for p in order}})
    print(f"\nAccepted {len(found)} differences in {path.name}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("fetch", "run", "gate", "update-expected", "bind", "worksheet"))
    parser.add_argument("--binary", default="vimanam", help="the vimanam binary to measure")
    parser.add_argument("--cache", type=Path, default=Path(tempfile.gettempdir()) / "vimanam-labelled-accuracy", help="where inputs are kept")
    parser.add_argument("--pair", action="append", help="only this pair (repeatable)")
    parser.add_argument("--output", type=Path, help="results file for run")
    parser.add_argument("--evidence", type=Path, help="write the baseline findings that match no label to this file")
    parser.add_argument("--expected", type=Path, default=EXPECTED, help="expected verdicts for gate and update-expected")
    parser.add_argument("--accept-lost-breaks", action="store_true", help="let update-expected accept a labelled real break that is no longer reported as breaking")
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
    elif args.command in ("gate", "update-expected"):
        tables, problems, _ = collect(pairs, args.cache, args.binary, baselines=False)
        if args.command == "gate":
            return gate(tables, problems, load_json(args.expected)["pairs"], args.pair)
        return update_expected(tables, problems, args.expected, args.pair, args.accept_lost_breaks)
    else:
        version = subprocess.run([args.binary, "--version"], capture_output=True, text=True, check=True).stdout.strip()
        result = evaluate(pairs, args.cache, args.binary)
        leftovers = result.pop("_tool_only")
        if args.evidence:
            write_json(args.evidence, leftovers)
        if args.output:
            write_compact(args.output, {"schema_version": 2, "labels_made_by": "AI agents, no human review", "vimanam": version,
                                        "baselines": tool_versions(), **result})
        headline(result["tools"])
        for fmt, by in result["vimanam_records_about_no_labelled_change"].items():
            print(f"{fmt}: {sum(by['labelled by hand'].values())} records labelled by hand, which count in no figure per change {by['labelled by hand'] or ''}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
