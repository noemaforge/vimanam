#!/usr/bin/env bash
# Check what container-image.yml has signed for an image in the registry.
#
# usage: signatures.sh status IMAGE@DIGEST REF BUILT_DIGEST
#          Print signed= and attested=, true or false, for $GITHUB_OUTPUT. Fail
#          if this run did not build the image and nothing shows that the
#          workflow published it: that image must not be signed.
#        signatures.sh verify IMAGE@DIGEST REF
#          Fail unless the image has its signature and its provenance.
set -euo pipefail

command=$1 image=$2 ref=$3
repo=noemaforge/vimanam
workflow=$repo/.github/workflows/container-image.yml

# cosign accepts any statement that this identity signed for the digest, and the
# provenance is one, so look for the type that only `cosign sign` writes.
signature() {
  cosign verify "$image" \
    --certificate-identity "https://github.com/$workflow@$ref" \
    --certificate-oidc-issuer https://token.actions.githubusercontent.com |
    jq --exit-status 'any(.[]; .critical.type == "https://sigstore.dev/cosign/sign/v1")' > /dev/null
}

# GitHub holds one copy. The registry holds the one that mirrors take along.
provenance() {
  gh attestation verify "oci://$image" --repo "$repo" \
    --signer-workflow "$workflow" --source-ref "$ref" "$@" >&2
}

holds() { if "$@"; then echo true; else echo false; fi; }
require() {
  local what=$1
  shift
  "$@" || { echo "::error::$image has no valid $what" >&2; exit 1; }
}

case $command in
  status)
    built=$4
    signed=$(holds signature)
    github=$(holds provenance)
    registry=$(holds provenance --bundle-from-oci)
    if [ "${image#*@}" != "$built" ] && [[ $signed$github$registry != *true* ]]; then
      echo "::error::$image was not built by this run, and nothing shows that $workflow published it" >&2
      exit 1
    fi
    echo "signed=$signed"
    if [ "$github$registry" = truetrue ]; then echo attested=true; else echo attested=false; fi
    ;;
  verify)
    require "cosign signature in the registry" signature
    require "provenance on GitHub" provenance
    require "provenance in the registry" provenance --bundle-from-oci
    ;;
  *)
    echo "Unknown command: $command" >&2
    exit 2
    ;;
esac
