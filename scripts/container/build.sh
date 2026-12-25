#!/usr/bin/env bash
# Build the image for this machine's architecture into an OCI archive, with an
# SBOM and BuildKit provenance. Nothing is pushed.
#
# usage: build.sh VERSION REVISION amd64|arm64 OUTPUT.tar
set -euo pipefail

version=$1 revision=$2 arch=$3 output=$4
root=$(cd "$(dirname "$0")/../.." && pwd)

# Build tools are pinned in a Dockerfile so that Dependabot updates them.
tool() { awk -v name="$1" '$1 == "FROM" && $4 == name { print $2 }' "$root/docker/Dockerfile.tools"; }

context=$(mktemp -d)
builder=vimanam-image-$$
cleanup() {
  docker buildx rm "$builder" > /dev/null 2>&1 || true
  rm -rf "$context"
}
trap cleanup EXIT

"$root/scripts/container/fetch-release.sh" "$version" "$revision" "$arch" "$context"
created=$(gh api "repos/noemaforge/vimanam/commits/$revision" --jq .commit.committer.date)

# The scanner reads installed packages only; Cargo.lock needs its own cataloger.
catalogers=image,+rust-cargo-lock-cataloger

docker buildx create --name "$builder" --driver docker-container \
  --driver-opt "image=$(tool buildkit)" > /dev/null
docker buildx build --builder "$builder" --progress plain \
  --platform "linux/$arch" \
  --file "$root/docker/Dockerfile" \
  --build-arg "VERSION=$version" \
  --build-arg "REVISION=$revision" \
  --build-arg "CREATED=$created" \
  --attest "type=sbom,generator=$(tool sbom-scanner),\"SELECT_CATALOGERS=$catalogers\"" \
  --attest type=provenance,mode=max \
  --output "type=oci,dest=$output" \
  "$context"
