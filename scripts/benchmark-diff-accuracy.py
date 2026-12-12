#!/usr/bin/env python3
"""Mechanical accuracy check of `vimanam diff` against `oasdiff` on real release pairs.

Speed says nothing about whether a verdict is right. This script compares the
breaking-change findings of `vimanam diff --contract 1` and `oasdiff` against a
ground truth computed from the specs themselves, and narrows what a person has
to judge to the operations where the two tools disagree.

For each consecutive pair of Stripe `openapi/spec3.json` releases:

1. Ground truth. A structural JSON diff of the two documents gives every
   changed JSON pointer. An operation counts as changed when its own subtree,
   its path-level parameters, or any component in its transitive `$ref`
   closure (old or new side) changed, or when it was added or removed.
2. Grounding (false-positive screen). Every finding from either tool must name
   a changed operation. A `vimanam` finding inside a shared component must also
   point at or under a changed location of that component.
3. Coverage (miss screen). Every changed operation should get at least one
   finding from each tool (`vimanam` at any severity, `oasdiff changelog` at any
   level). An uncovered operation is a candidate miss; some are legitimate,
   such as description-only edits that neither tool reports by design.
4. Agreement. Operations each tool rates breaking (`vimanam` severity
   `breaking`; `oasdiff breaking` at level ERR) are bucketed into both,
   vimanam-only and oasdiff-only. The findings behind each disagreement are
   written out for manual review.

Step 5, deciding which tool is right where they disagree, is left to a person.
The script writes the evidence for it under `--evidence-dir`.

Standard library only. Needs Git and `oasdiff` on PATH. Runs serially:

    python3 scripts/benchmark-diff-accuracy.py \\
        --binary target/release/vimanam \\
        --corpus /tmp/vimanam-eval-corpus \\
        --output scripts/benchmark-diff-accuracy-v23-results.json \\
        --evidence-dir /tmp/vimanam-accuracy-evidence
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

STRIPE_RELEASES = [
    "a402765", "0aaf9a6", "da3eadb", "cfe95bf", "a54c388", "d771243", "6a1ea0a", "fbd0091",
    "f4ac6d9", "7061322", "d5d11f6", "af5309c", "30d3391", "c8faccb", "2bab976", "bcfd59f",
]
METHODS = {"get", "put", "post", "delete", "options", "head", "patch", "trace"}
OASDIFF_ERR = 3


def esc(token: str) -> str:
    return token.replace("~", "~0").replace("/", "~1")


def changed_pointers(old, new, ptr: str = "") -> list[str]:
    """Every pointer where the two JSON values differ, at the deepest level."""
    if type(old) is not type(new):
        return [ptr]
    if isinstance(old, dict):
        out: list[str] = []
        for key in old.keys() | new.keys():
            child = f"{ptr}/{esc(key)}"
            if key not in old or key not in new:
                out.append(child)
            else:
                out.extend(changed_pointers(old[key], new[key], child))
        return out
    if isinstance(old, list):
        if len(old) != len(new):
            return [ptr]
        out = []
        for i, (a, b) in enumerate(zip(old, new)):
            out.extend(changed_pointers(a, b, f"{ptr}/{i}"))
        return out
    return [] if old == new else [ptr]


def refs_in(value, found: set[str]) -> None:
    if isinstance(value, dict):
        ref = value.get("$ref")
        if isinstance(ref, str) and ref.startswith("#/components/"):
            found.add(ref[1:])
        for v in value.values():
            refs_in(v, found)
    elif isinstance(value, list):
        for v in value:
            refs_in(v, found)


def get_pointer(doc, ptr: str):
    cur = doc
    for raw in ptr.lstrip("/").split("/"):
        token = raw.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, dict) and token in cur:
            cur = cur[token]
        else:
            return None
    return cur


def component_of(ptr: str) -> str | None:
    """`/components/<kind>/<name>` for a pointer inside a component, else None."""
    parts = ptr.split("/")
    if len(parts) >= 4 and parts[1] == "components":
        return "/".join(parts[:4])
    return None


def closure(doc, start: set[str], component_edges: dict[str, set[str]]) -> set[str]:
    seen: set[str] = set()
    todo = list(start)
    while todo:
        comp = todo.pop()
        if comp in seen:
            continue
        seen.add(comp)
        if comp not in component_edges:
            refs: set[str] = set()
            refs_in(get_pointer(doc, comp), refs)
            component_edges[comp] = {component_of(r) or r for r in refs}
        todo.extend(component_edges[comp])
    return seen


def operations(doc) -> dict[tuple[str, str], dict]:
    ops = {}
    for path, item in (doc.get("paths") or {}).items():
        if not isinstance(item, dict):
            continue
        for method, op in item.items():
            if method in METHODS and isinstance(op, dict):
                ops[(method.upper(), path)] = {"op": op, "path_params": item.get("parameters")}
    return ops


def ground_truth(old, new) -> dict:
    changed = changed_pointers(old, new)
    changed_components = {c for c in map(component_of, changed) if c}
    old_ops, new_ops = operations(old), operations(new)
    old_edges: dict[str, set[str]] = {}
    new_edges: dict[str, set[str]] = {}
    changed_ops: dict[tuple[str, str], str] = {}
    for key in old_ops.keys() | new_ops.keys():
        method, path = key
        if key not in old_ops:
            changed_ops[key] = "added"
            continue
        if key not in new_ops:
            changed_ops[key] = "removed"
            continue
        own = f"/paths/{esc(path)}/{method.lower()}"
        shared = f"/paths/{esc(path)}/parameters"
        if any(p == own or p.startswith(own + "/") or p == shared or p.startswith(shared + "/") for p in changed):
            changed_ops[key] = "own"
            continue
        reach: set[str] = set()
        for side in (old_ops[key], new_ops[key]):
            refs: set[str] = set()
            refs_in(side, refs)
            reach |= {component_of(r) or r for r in refs}
        reach = closure(old, reach, old_edges) | closure(new, reach, new_edges)
        if reach & changed_components:
            changed_ops[key] = "component"
    return {"changed_pointers": changed, "changed_components": changed_components, "changed_ops": changed_ops}


def run(cmd: list[str]) -> tuple[int, str, str]:
    p = subprocess.run(cmd, capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


def ve2_id(kind: str, coordinate: str) -> str:
    payload = json.dumps(
        {"coordinate": coordinate, "format": "openapi", "kind": kind, "v": 2},
        separators=(",", ":"),
        sort_keys=True,
    ).encode("utf-8")
    return "ve2_" + hashlib.sha256(payload).hexdigest()


def vc2_id(change: dict) -> str:
    payload = json.dumps(
        {"details": change["details"], "kind": change["kind"], "subject": change["subject"], "v": 2},
        separators=(",", ":"),
        sort_keys=True,
    ).encode("utf-8")
    return "vc2_" + hashlib.sha256(payload).hexdigest()


def index_ve2_entities(doc: dict) -> tuple[dict[str, tuple[str, str]], set[str]]:
    """Independently compute all OpenAPI root/use ve2_ IDs from raw spec JSON."""
    op_of: dict[str, tuple[str, str]] = {}
    known: set[str] = {ve2_id("service", "/services/API")}
    for tag in doc.get("tags") or []:
        if isinstance(tag, dict) and "name" in tag:
            known.add(ve2_id("service", f"/services/{esc(tag['name'])}"))
    comp_params = (doc.get("components") or {}).get("parameters") or {}
    comp_bodies = (doc.get("components") or {}).get("requestBodies") or {}
    for path, item in (doc.get("paths") or {}).items():
        if not isinstance(item, dict):
            continue
        path_params = item.get("parameters") or []
        for method in METHODS:
            op = item.get(method)
            if not isinstance(op, dict):
                continue
            for tag in op.get("tags") or []:
                known.add(ve2_id("service", f"/services/{esc(tag)}"))
            key = (method.upper(), path)
            root = f"/paths/{esc(path)}/{method}"
            oid = ve2_id("operation", root)
            op_of[oid] = key
            known.add(oid)
            for p in [*path_params, *(op.get("parameters") or [])]:
                if isinstance(p, dict) and isinstance(p.get("$ref"), str) and p["$ref"].startswith("#/components/parameters/"):
                    pname = p["$ref"].split("/")[-1].replace("~1", "/").replace("~0", "~")
                    p = comp_params.get(pname, p)
                if isinstance(p, dict) and "in" in p and "name" in p:
                    aid = ve2_id("argument", f"{root}/arguments/{esc(p['in'])}/{esc(p['name'])}")
                    op_of[aid] = key
                    known.add(aid)
            rb = op.get("requestBody")
            if isinstance(rb, dict) and isinstance(rb.get("$ref"), str) and rb["$ref"].startswith("#/components/requestBodies/"):
                rname = rb["$ref"].split("/")[-1].replace("~1", "/").replace("~0", "~")
                rb = comp_bodies.get(rname, rb)
            if isinstance(rb, dict):
                media_types = list((rb.get("content") or {}).keys())
                if len(media_types) == 1:
                    aid = ve2_id("argument", f"{root}/arguments/body/requestBody")
                    op_of[aid] = key
                    known.add(aid)
                elif len(media_types) > 1:
                    for mt in media_types:
                        aid = ve2_id("argument", f"{root}/arguments/body/{esc(f'requestBody ({mt})')}")
                        op_of[aid] = key
                        known.add(aid)
            for status in (op.get("responses") or {}):
                rid = ve2_id("result", f"{root}/results/{esc(str(status))}")
                op_of[rid] = key
                known.add(rid)
    for name in ((doc.get("components") or {}).get("schemas") or {}):
        known.add(ve2_id("type", f"/types/{esc(name)}"))
    return op_of, known


def vimanam_findings(binary: str, old_p: Path, new_p: Path) -> list[dict]:
    rc, out, err = run([binary, "diff", str(old_p), str(new_p), "--format", "json", "--contract", "1"])
    if rc not in (0, 3):
        raise RuntimeError(f"vimanam diff failed ({rc}): {err[:500]}")
    return json.loads(out).get("changes", [])


def vimanam_v2_diff(binary: str, old_p: Path, new_p: Path) -> tuple[int, dict]:
    rc, out, err = run([binary, "diff", str(old_p), str(new_p), "--format", "json", "--omit-surfaces", "--fail-on-breaking"])
    if rc not in (0, 3):
        raise RuntimeError(f"vimanam v2 diff failed ({rc}): {err[:500]}")
    doc = json.loads(out)
    has_breaking = doc["summary"]["breaking"] > 0
    if (rc == 3) != has_breaking:
        raise RuntimeError(f"vimanam v2 exit {rc} disagreed with summary.breaking={doc['summary']['breaking']}")
    return rc, doc


def openapi_changes_report(old_p: Path, new_p: Path) -> dict:
    rc, out, err = run(["openapi-changes", "report", "--no-logo", "--reproducible", str(old_p), str(new_p)])
    if rc != 0:
        raise RuntimeError(f"openapi-changes report failed ({rc}): {err[:500]}")
    return json.loads(out) if out.strip().startswith("{") else {}


def oasdiff_findings(kind: str, old_p: Path, new_p: Path) -> list[dict]:
    rc, out, err = run(["oasdiff", kind, str(old_p), str(new_p), "--format", "json"])
    if rc != 0:
        raise RuntimeError(f"oasdiff {kind} failed ({rc}): {err[:500]}")
    data = json.loads(out or "[]")
    return data if isinstance(data, list) else []


def op_key(method: str | None, path: str | None) -> tuple[str, str] | None:
    if not method or not path:
        return None
    return (method.upper(), path)


def pointer_matches_changed(base: str, rel_ptr: str, changed_ptrs: list[str]) -> bool:
    # Set members (/enum/<val>, /required/<name>) correspond to array indices in raw JSON diffs.
    candidates = [base + rel_ptr]
    for kw in ("/enum/", "/required/"):
        idx = rel_ptr.find(kw)
        if idx != -1:
            candidates.append(base + rel_ptr[: idx + len(kw) - 1])
    return any(
        p == t or p.startswith(t + "/") or t.startswith(p + "/")
        for t in candidates
        for p in changed_ptrs
    )


def grounded_component_pointer(change: dict, gt: dict) -> bool | None:
    """True or False for a component finding, None when not a component finding."""
    details = change.get("details") or {}
    comp = details.get("component")
    if not comp:
        return None
    base = f"/components/schemas/{esc(comp)}"
    sc_ptr = (details.get("schema_change") or {}).get("pointer") or details.get("pointer") or ""
    if sc_ptr == "/$ref" and details.get("old_component"):
        return base in gt["changed_components"] or f"/components/schemas/{esc(details['old_component'])}" in gt["changed_components"]
    return pointer_matches_changed(base, sc_ptr, gt["changed_pointers"])


def check_v2(
    v2_rc: int,
    v2_doc: dict,
    old: dict,
    new: dict,
    gt: dict,
    v1_breaking_ops: set[tuple[str, str]],
    oas_breaking_ops: set[tuple[str, str]],
) -> tuple[dict, dict]:
    changed_ops = gt["changed_ops"]
    op1, k1 = index_ve2_entities(old)
    op2, k2 = index_ve2_entities(new)
    op_map = {**op1, **op2}
    known_ids = k1 | k2

    changes = v2_doc.get("changes") or []
    summary = v2_doc["summary"]
    assert summary["breaking"] + summary["non_breaking"] + summary["review"] == len(changes)

    unresolved_subjects = [c["id"] for c in changes if c["subject"] not in known_ids]
    unresolved_uses = [u for c in changes for u in c.get("uses") or [] if u not in op_map]
    invalid_vc2 = [c["id"] for c in changes if vc2_id(c) != c["id"]]

    v2_ops: set[tuple[str, str]] = set()
    v2_breaking_ops: set[tuple[str, str]] = set()
    ungrounded_ops = 0
    ungrounded_comp_ptrs = 0
    ungrounded_types = 0
    type_facts = 0
    type_severities: Counter[str] = Counter()
    pagination_facts = 0
    moved_ops = 0

    # Index directional component severities by (component, pointer) for #204 consistency check.
    SEV_RANK = {"non_breaking": 0, "review": 1, "breaking": 2}
    comp_dir_sevs: dict[tuple[str, str], list[str]] = {}
    for c in changes:
        if c.get("native_kind") == "component_schema_changed":
            det = c.get("details") or {}
            comp = det.get("component")
            old_comp = det.get("old_component")
            ptr = (det.get("schema_change") or {}).get("pointer")
            if comp and not old_comp and ptr and ptr != "/$ref":
                comp_dir_sevs.setdefault((comp, ptr), []).append(c["severity"])

    type_verdict_mismatches = 0
    for c in changes:
        sev = c["severity"]
        kind = c["kind"]
        nk = c.get("native_kind", "")
        nat = c.get("native") or {}
        det = c.get("details") or {}
        if kind == "pagination_changed":
            pagination_facts += 1
        if kind == "operation_moved":
            moved_ops += 1

        # 1. Operation-scoped facts
        k = op_key(nat.get("method"), nat.get("path"))
        if k is not None:
            v2_ops.add(k)
            if k not in changed_ops:
                ungrounded_ops += 1
            if sev == "breaking":
                v2_breaking_ops.add(k)
            if kind == "operation_moved":
                ok_old = op_key(det.get("old_method"), det.get("old_path"))
                if ok_old is not None:
                    v2_ops.add(ok_old)
                    if sev == "breaking":
                        v2_breaking_ops.add(ok_old)

        # 2. Shared-component use facts
        uses = c.get("uses") or []
        if uses:
            for u in uses:
                uk = op_map.get(u)
                if uk is not None:
                    v2_ops.add(uk)
                    if uk not in changed_ops:
                        ungrounded_ops += 1
                    if sev == "breaking":
                        v2_breaking_ops.add(uk)
            if grounded_component_pointer(c, gt) is False:
                ungrounded_comp_ptrs += 1

        # 3. Independent named-type facts (#204)
        ptr = nat.get("pointer") or ""
        if nk == "surface_changed" and k is None and ptr.startswith("/types/"):
            type_facts += 1
            type_severities[sev] += 1
            rest = ptr[len("/types/"):]
            esc_name = rest.split("/", 1)[0]
            comp_path = f"/components/schemas/{esc_name}"
            rel_ptr = det.get("pointer") if isinstance(det.get("pointer"), str) else ""
            if comp_path not in gt["changed_components"] or (rel_ptr and not pointer_matches_changed(comp_path, rel_ptr, gt["changed_pointers"])):
                ungrounded_types += 1
            # If classified as breaking or non_breaking (#204), matching directional edits must exist
            # and their strictest verdict cannot be less severe unless an unmatched/negated review use intervened.
            type_name = esc_name.replace("~1", "/").replace("~0", "~")
            if sev != "review" and rel_ptr:
                dir_sevs = comp_dir_sevs.get((type_name, rel_ptr), [])
                if not dir_sevs or max(dir_sevs, key=lambda s: SEV_RANK[s]) != sev:
                    type_verdict_mismatches += 1

    both = v2_breaking_ops & oas_breaking_ops
    v2_only = v2_breaking_ops - oas_breaking_ops
    oas_only = oas_breaking_ops - v2_breaking_ops
    fmt = lambda keys: sorted(f"{m} {p}" for m, p in keys)

    v2_stats = {
        "exit_code": v2_rc,
        "findings": len(changes),
        "summary": summary,
        "by_severity": dict(Counter(c["severity"] for c in changes)),
        "unresolved_subject_ids": len(unresolved_subjects),
        "unresolved_use_ids": len(unresolved_uses),
        "invalid_vc2_ids": len(invalid_vc2),
        "findings_on_unchanged_operations": ungrounded_ops,
        "component_findings_at_unchanged_pointers": ungrounded_comp_ptrs,
        "ungrounded_type_facts": ungrounded_types,
        "independent_type_facts": type_facts,
        "independent_type_facts_by_severity": dict(type_severities),
        "type_verdict_mismatches": type_verdict_mismatches,
        "pagination_changed_facts": pagination_facts,
        "moved_operations": moved_ops,
        "breaking_operations": len(v2_breaking_ops),
        "breaking_operations_match_v1": (v2_breaking_ops == v1_breaking_ops),
        "changed_operations_not_reported": len(set(changed_ops) - v2_ops),
    }
    v2_agreement = {
        "breaking_in_both": len(both),
        "breaking_vimanam_v2_only": fmt(v2_only),
        "breaking_oasdiff_only": fmt(oas_only),
    }
    return v2_stats, v2_agreement


def check_pair(binary: str, repo: Path, old_rev: str, new_rev: str, tmp: Path, evidence: Path | None) -> dict:
    old_p, new_p = tmp / f"{old_rev}.json", tmp / f"{new_rev}.json"
    for rev, dest in ((old_rev, old_p), (new_rev, new_p)):
        dest.write_bytes(subprocess.check_output(["git", "-C", str(repo), "show", f"{rev}:openapi/spec3.json"]))
    old, new = json.loads(old_p.read_text()), json.loads(new_p.read_text())
    gt = ground_truth(old, new)
    changed_ops = gt["changed_ops"]

    vim = vimanam_findings(binary, old_p, new_p)
    v2_rc, v2_doc = vimanam_v2_diff(binary, old_p, new_p)
    oas_breaking = oasdiff_findings("breaking", old_p, new_p)
    oas_log = oasdiff_findings("changelog", old_p, new_p)
    oc_rep = openapi_changes_report(old_p, new_p)
    oc_changes = oc_rep.get("changes") or []
    oc_breaking = [c for c in oc_changes if c.get("breaking")]

    vim_ops = {op_key(c["endpoint"]["method"], c["endpoint"]["path"]) for c in vim}
    vim_breaking_ops = {op_key(c["endpoint"]["method"], c["endpoint"]["path"]) for c in vim if c.get("severity") == "breaking"} - {None}
    oas_ops = {op_key(x.get("operation"), x.get("path")) for x in oas_log} - {None}
    oas_breaking_ops = {op_key(x.get("operation"), x.get("path")) for x in oas_breaking if x.get("level", 0) >= OASDIFF_ERR} - {None}

    v2_stats, v2_agreement = check_v2(v2_rc, v2_doc, old, new, gt, vim_breaking_ops, oas_breaking_ops)

    component_checks = [grounded_component_pointer(c, gt) for c in vim]
    ungrounded_vim_ptrs = [c for c, ok in zip(vim, component_checks) if ok is False]

    both = vim_breaking_ops & oas_breaking_ops
    vim_only = vim_breaking_ops - oas_breaking_ops
    oas_only = oas_breaking_ops - vim_breaking_ops

    if evidence is not None:
        pair_dir = evidence / f"{old_rev}..{new_rev}"
        pair_dir.mkdir(parents=True, exist_ok=True)
        (pair_dir / "vimanam-only.json").write_text(json.dumps({
            f"{m} {p}": [c for c in vim if c.get("severity") == "breaking" and op_key(c["endpoint"]["method"], c["endpoint"]["path"]) == (m, p)]
            for m, p in sorted(vim_only)}, indent=1))
        (pair_dir / "oasdiff-only.json").write_text(json.dumps({
            f"{m} {p}": [x for x in oas_breaking if x.get("level", 0) >= OASDIFF_ERR and op_key(x.get("operation"), x.get("path")) == (m, p)]
            for m, p in sorted(oas_only)}, indent=1))
        (pair_dir / "ungrounded-vimanam.json").write_text(json.dumps(ungrounded_vim_ptrs, indent=1))
        (pair_dir / "changed-pointers.txt").write_text("\n".join(sorted(gt["changed_pointers"])) + "\n")

    def fmt(keys):
        return sorted(f"{m} {p}" for m, p in keys)

    return {
        "pair": f"{old_rev}..{new_rev}",
        "ground_truth": {
            "changed_pointers": len(gt["changed_pointers"]),
            "changed_components": len(gt["changed_components"]),
            "changed_operations": len(changed_ops),
            "changed_operations_by_reason": dict(Counter(changed_ops.values())),
        },
        "vimanam": {
            "findings": len(vim),
            "by_severity": dict(Counter(c.get("severity") for c in vim)),
            "breaking_operations": len(vim_breaking_ops),
            "findings_on_unchanged_operations": len([c for c in vim if op_key(c["endpoint"]["method"], c["endpoint"]["path"]) not in changed_ops]),
            "component_findings_at_unchanged_pointers": len(ungrounded_vim_ptrs),
            "changed_operations_not_reported": len(set(changed_ops) - vim_ops),
        },
        "vimanam_v2": v2_stats,
        "oasdiff": {
            "breaking_findings": len(oas_breaking),
            "changelog_findings": len(oas_log),
            "by_level": dict(Counter(x.get("level") for x in oas_log)),
            "breaking_operations": len(oas_breaking_ops),
            "findings_on_unchanged_operations": len([x for x in oas_log if op_key(x.get("operation"), x.get("path")) not in changed_ops]),
            "changed_operations_not_reported": len(set(changed_ops) - oas_ops),
        },
        "openapi_changes": {
            "total_changes": len(oc_changes),
            "breaking_changes": len(oc_breaking),
            "release_has_breaking": len(oc_breaking) > 0,
            "report_summary": oc_rep.get("reportSummary") or {},
        },
        "agreement": {
            "breaking_in_both": len(both),
            "breaking_vimanam_only": fmt(vim_only),
            "breaking_oasdiff_only": fmt(oas_only),
        },
        "agreement_v2": v2_agreement,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--binary", required=True, help="vimanam binary to check")
    ap.add_argument("--corpus", required=True, help="directory holding the stripe-openapi clone")
    ap.add_argument("--output", required=True, help="JSON results file")
    ap.add_argument("--evidence-dir", help="write per-pair disagreement evidence here")
    ap.add_argument("--pairs", type=int, default=len(STRIPE_RELEASES) - 1, help="check only the first N pairs")
    args = ap.parse_args()

    binary = str(Path(args.binary).resolve())
    repo = Path(args.corpus).resolve() / "stripe-openapi"
    evidence = Path(args.evidence_dir).resolve() if args.evidence_dir else None
    pairs = list(zip(STRIPE_RELEASES, STRIPE_RELEASES[1:]))[: args.pairs]
    results = {
        "environment": {
            "vimanam": subprocess.check_output([binary, "--version"], text=True).strip(),
            "oasdiff": subprocess.check_output(["oasdiff", "--version"], text=True).strip(),
            "oasdiff_breaking_level": "ERR (level 3)",
            "openapi_changes": subprocess.check_output(["openapi-changes", "version"], text=True).strip(),
        },
        "pairs": [],
    }
    with tempfile.TemporaryDirectory(prefix="vimanam-accuracy-") as td:
        for old_rev, new_rev in pairs:
            row = check_pair(binary, repo, old_rev, new_rev, Path(td), evidence)
            results["pairs"].append(row)
            a, v, v2, o, oc = row["agreement"], row["vimanam"], row["vimanam_v2"], row["oasdiff"], row["openapi_changes"]
            print(
                f"{row['pair']}: ops={row['ground_truth']['changed_operations']} "
                f"brk_ops(v1={v['breaking_operations']},v2={v2['breaking_operations']},oas={o['breaking_operations']}) "
                f"v2_facts={v2['findings']}(brk={v2['summary']['breaking']},type_mis={v2['type_verdict_mismatches']},id_err={v2['unresolved_subject_ids']+v2['unresolved_use_ids']+v2['invalid_vc2_ids']}) "
                f"oc_brk={oc['breaking_changes']} "
                f"ungrounded(v1={v['findings_on_unchanged_operations']}+{v['component_findings_at_unchanged_pointers']},"
                f"v2={v2['findings_on_unchanged_operations']}+{v2['component_findings_at_unchanged_pointers']}+{v2['ungrounded_type_facts']},"
                f"oas={o['findings_on_unchanged_operations']}) "
                f"unreported(v1={v['changed_operations_not_reported']},v2={v2['changed_operations_not_reported']},oas={o['changed_operations_not_reported']})",
                flush=True,
            )
    Path(args.output).write_text(json.dumps(results, indent=1) + "\n")
    print(f"Wrote {args.output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
