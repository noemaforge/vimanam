#!/usr/bin/env python3
"""Time `vimanam history --refs tags` in a repository with many tags (#271).

Generates a repository with one tagged commit per release, puts only the last
few in the compared range, and runs both binaries over it. Git processes are
counted in a separate run, outside the timers. Standard library and Git only.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tempfile
import time


def spec(version):
    """A small API that gains one operation per release."""
    ok = {"responses": {"200": {"description": "ok"}}}
    return json.dumps({
        "openapi": "3.0.3",
        "info": {"title": "Scratch API", "version": str(version)},
        "paths": {f"/items/{n}": {"get": ok} for n in range(version % 50 + 1)},
    }).encode()


def make_repo(repo, tags):
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    stream = bytearray()
    for number in range(1, tags + 1):
        body = spec(number)
        stream += b"commit refs/heads/main\nmark :%d\n" % number
        stream += b"committer Scratch <scratch@example.invalid> %d +0000\n" % (1700000000 + number)
        stream += b"data 7\nscratch\n"
        if number > 1:
            stream += b"from :%d\n" % (number - 1)
        stream += b"M 100644 inline api.json\ndata %d\n%s\n" % (len(body), body)
        stream += b"reset refs/tags/v%d\nfrom :%d\n\n" % (number, number)
    subprocess.run(["git", "-C", str(repo), "fast-import", "--quiet"], input=bytes(stream), check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--tags", type=int, nargs="+", default=[100, 2500], help="tags in each repository")
    parser.add_argument("--in-range", type=int, default=12, help="tags inside the compared range")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.runs < 1 or args.in_range < 2 or min(args.tags) < args.in_range:
        parser.error("needs at least one run, two tags in range, and that many tags")
    binaries = {"baseline": args.baseline.resolve(strict=True), "candidate": args.candidate.resolve(strict=True)}
    real_git = shutil.which("git")

    result = {
        "platform": platform.platform(),
        "git": subprocess.check_output(["git", "--version"], text=True).strip(),
        "runs": args.runs,
        "tags_in_range": args.in_range,
        "binaries": {
            name: {
                "version": subprocess.check_output([str(path), "--version"], text=True).strip(),
                "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            }
            for name, path in binaries.items()
        },
        "measurement": "CLI wall time after one warmup; Git processes counted in a separate untimed run",
        "scenarios": [],
    }
    with tempfile.TemporaryDirectory(prefix="vimanam-history-bench-") as temp:
        root = Path(temp)
        wrapper = root / "bin" / "git"
        wrapper.parent.mkdir()
        wrapper.write_text(f'#!/bin/sh\nprintf x >> "{root}/count"\nexec "{real_git}" "$@"\n')
        wrapper.chmod(0o755)
        for tags in args.tags:
            repo = root / f"tags-{tags}"
            make_repo(repo, tags)
            command = ["history", "--spec", "api.json", "--from-ref", f"v{tags - args.in_range + 1}", "--to-ref", f"v{tags}"]
            scenario = {"tags": tags}
            documents = {}
            for name, binary in binaries.items():
                samples = []
                for run in range(args.runs + 1):
                    started = time.perf_counter()
                    output = subprocess.run([str(binary), *command], cwd=repo, capture_output=True, check=True).stdout
                    if run:
                        samples.append(time.perf_counter() - started)
                document = json.loads(output)
                document.pop("generator", None)
                documents[name] = document
                (root / "count").write_bytes(b"")
                env = {**os.environ, "PATH": f"{wrapper.parent}{os.pathsep}{os.environ['PATH']}"}
                subprocess.run([str(binary), *command], cwd=repo, capture_output=True, check=True, env=env)
                scenario[name] = {
                    "median_seconds": statistics.median(samples),
                    "min_seconds": min(samples),
                    "max_seconds": max(samples),
                    "git_processes": (root / "count").stat().st_size,
                    "samples_seconds": samples,
                }
            if documents["baseline"] != documents["candidate"]:
                raise SystemExit(f"The two binaries disagree on the {tags}-tag repository")
            scenario["outputs_identical_except_generator"] = True
            result["scenarios"].append(scenario)
            old, new = scenario["baseline"], scenario["candidate"]
            print(f"{tags} tags: {old['median_seconds']:.3f}s -> {new['median_seconds']:.3f}s, "
                  f"Git processes {old['git_processes']} -> {new['git_processes']}", flush=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
