#!/usr/bin/env bash
# Fill a build context with the released Linux binary for one architecture,
# after checking its checksum and its build provenance.
#
# usage: fetch-release.sh VERSION REVISION amd64|arm64 CONTEXT_DIR
set -euo pipefail

version=$1 revision=$2 arch=$3 context=$4
repo=noemaforge/vimanam

case $arch in
  amd64) target=x86_64-unknown-linux-gnu ;;
  arm64) target=aarch64-unknown-linux-gnu ;;
  *) echo "Unknown architecture: $arch" >&2; exit 2 ;;
esac
archive=vimanam-$target.tar.xz

mkdir -p "$context"
download=$(mktemp -d)
trap 'rm -rf "$download"' EXIT

gh release download "v$version" --repo "$repo" --dir "$download" \
  --pattern "$archive" --pattern "$archive.sha256"
# The checksum file names the archive, so check that it covers this one.
(cd "$download" && grep -F "$archive" "$archive.sha256" | sha256sum --check --strict -)
# Built by the release workflow, from this tag and commit, on a GitHub runner.
gh attestation verify "$download/$archive" --repo "$repo" \
  --signer-workflow "$repo/.github/workflows/release.yml" \
  --source-ref "refs/tags/v$version" --source-digest "$revision" \
  --deny-self-hosted-runners

tar -xJf "$download/$archive" -C "$context" --strip-components=1 --no-same-owner \
  "vimanam-$target/vimanam" "vimanam-$target/LICENSE"
gh api "repos/$repo/contents/Cargo.lock?ref=$revision" \
  -H 'Accept: application/vnd.github.raw' > "$context/Cargo.lock"
