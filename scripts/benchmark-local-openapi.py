#!/usr/bin/env python3
"""Time full renders of the repository's ignored local specs with two binaries.

Specs that are not present are skipped, so this needs at least one of
`swagger.json`, `openapi.json` and `openapiv2.swagger.json` at the repository
root. Needs Hyperfine 2, whose JSON export differs from Hyperfine 1's.
"""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import shlex
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent.parent
SPECS = ["swagger.json", "openapi.json", "openapiv2.swagger.json"]
ARGUMENTS = ["--detail", "full", "--include-schemas", "--schema-depth", "2", "--no-report"]


def text(*command):
    return subprocess.check_output(command, text=True).strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--warmup", type=int, default=2)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    binaries = {"baseline": args.baseline.resolve(strict=True), "candidate": args.candidate.resolve(strict=True)}
    specs = [ROOT / name for name in SPECS if (ROOT / name).exists()]
    if not specs:
        parser.error("none of the local specs exist")

    environment = {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "rustc": text("rustc", "--version"),
        "hyperfine": text("hyperfine", "--version"),
        "runs": args.runs,
        "warmup": args.warmup,
        "arguments": [*ARGUMENTS, "-o", "/dev/null"],
    }
    for name, path in binaries.items():
        environment[f"{name}_version"] = text(str(path), "--version")
        environment[f"{name}_sha256"] = hashlib.sha256(path.read_bytes()).hexdigest()
        environment[f"{name}_binary_bytes"] = path.stat().st_size

    results = []
    with tempfile.TemporaryDirectory(prefix="vimanam-local-bench-") as temp:
        for spec in specs:
            export = Path(temp) / "hyperfine.json"
            commands = [shlex.join([str(path), *ARGUMENTS, str(spec), "-o", "/dev/null"]) for path in binaries.values()]
            subprocess.run(["hyperfine", "--shell=none", "--style=none", "--warmup", str(args.warmup),
                            "--runs", str(args.runs), "--export-json", str(export), *commands], check=True)
            entry = {
                "name": spec.name,
                "size_bytes": spec.stat().st_size,
                "sha256": hashlib.sha256(spec.read_bytes()).hexdigest(),
            }
            timings = json.loads(export.read_text())["results"]
            for (name, path), timing in zip(binaries.items(), timings):
                wall = timing["summary"]["time_wall_clock"]
                output = subprocess.check_output([str(path), *ARGUMENTS, str(spec)], stderr=subprocess.DEVNULL)
                entry[name] = {
                    "instructions_median": timing["summary"].get("instructions", {}).get("median"),
                    "median_seconds": wall["median"],
                    "mean_seconds": wall["mean"],
                    "stddev_seconds": wall["stddev"],
                    "times_seconds": [run["time_wall_clock"]["value"] for run in timing["measurements"]],
                    "output_bytes": len(output),
                    "output_sha256": hashlib.sha256(output).hexdigest(),
                }
            entry["outputs_byte_identical"] = entry["baseline"]["output_sha256"] == entry["candidate"]["output_sha256"]
            results.append(entry)
            print(f"{spec.name}: {entry['baseline']['median_seconds'] * 1000:.2f} ms -> "
                  f"{entry['candidate']['median_seconds'] * 1000:.2f} ms, "
                  f"identical output: {entry['outputs_byte_identical']}", flush=True)
    args.output.write_text(json.dumps({"environment": environment, "specs": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()
