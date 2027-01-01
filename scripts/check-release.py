#!/usr/bin/env python3
"""Run in the full-history release checkout before dist can create a release."""

import json
import os
import subprocess


def check_release(event, ref, sha):
    if event != "push":
        raise ValueError("Releases require a tag push")
    metadata = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]
        )
    )
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "vimanam")
    if ref != f"refs/tags/v{version}":
        raise ValueError(f"Release requires tag v{version}, got {ref!r}")
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if head != sha:
        raise ValueError("Checkout differs from the checked release commit")
    subprocess.run(
        ["git", "merge-base", "--is-ancestor", head, "refs/remotes/origin/main"],
        check=True,
    )


if __name__ == "__main__":
    try:
        check_release(
            os.environ["GITHUB_EVENT_NAME"],
            os.environ["GITHUB_REF"],
            os.environ["GITHUB_SHA"],
        )
    except (ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Release blocked: {error}") from error
