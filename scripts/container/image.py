#!/usr/bin/env python3
"""Assemble the multi-platform image, choose its tags, and write release notes.

No command here talks to a registry or to GitHub.
"""

import argparse
import hashlib
import io
import json
import re
import sys
import tarfile
from pathlib import Path

IMAGE = "ghcr.io/noemaforge/vimanam"
WORKFLOW = "noemaforge/vimanam/.github/workflows/container-image.yml"
PLATFORMS = ["linux/amd64", "linux/arm64"]
INDEX = "application/vnd.oci.image.index.v1+json"
PREDICATE = "in-toto.io/predicate-type"
SPDX = "https://spdx.dev/Document"
SLSA = "https://slsa.dev/provenance/"
# One from each scan: the Debian packages and the Rust crates.
SBOM_PACKAGES = {"git", "ca-certificates", "vimanam", "serde_json"}
VERSION = re.compile(r"(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.-]+)?")
BEGIN = "<!-- container-image:begin -->"
END = "<!-- container-image:end -->"


def encode(document):
    return json.dumps(document, separators=(",", ":")).encode()


def descriptor(data, media_type):
    digest = "sha256:" + hashlib.sha256(data).hexdigest()
    return {"mediaType": media_type, "digest": digest, "size": len(data)}


class Archive:
    """An OCI image layout in a tar file. Every blob read is checked."""

    def __init__(self, path):
        self.tar = tarfile.open(fileobj=io.BytesIO(path.read_bytes()))

    def blob(self, item):
        algorithm, _, digest = item["digest"].partition(":")
        if algorithm != "sha256" or not re.fullmatch("[0-9a-f]{64}", digest):
            raise ValueError(f"Unexpected digest {item['digest']}")
        data = self.tar.extractfile(f"blobs/sha256/{digest}").read()
        if hashlib.sha256(data).hexdigest() != digest or len(data) != item["size"]:
            raise ValueError(f"Blob {digest} does not match its descriptor")
        return data

    def json(self, item):
        return json.loads(self.blob(item))

    def index(self):
        """The image index the layout holds."""
        (root,) = json.load(self.tar.extractfile("index.json"))["manifests"]
        if root["mediaType"] != INDEX:
            raise ValueError(f"Expected an image index, got {root['mediaType']}")
        return self.json(root)

    def image(self):
        """The one platform image: (descriptor, config)."""
        (item,) = [m for m in self.index()["manifests"] if not is_attestation(m)]
        return item, self.json(self.json(item)["config"])


def is_attestation(item):
    kind = item.get("annotations", {}).get("vnd.docker.reference.type")
    return kind == "attestation-manifest"


def check_attestations(archive, item, image_digest):
    """Require BuildKit provenance and a complete SBOM for the image."""
    if item["annotations"].get("vnd.docker.reference.digest") != image_digest:
        raise ValueError("The attestations describe another image")
    kinds, packages = set(), set()
    for layer in archive.json(item)["layers"]:
        kind = layer.get("annotations", {}).get(PREDICATE, "")
        kinds.add(SLSA if kind.startswith(SLSA) else kind)
        if kind == SPDX:
            predicate = archive.json(layer)["predicate"]
            packages |= {package["name"] for package in predicate["packages"]}
    if not {SPDX, SLSA} <= kinds:
        raise ValueError(f"Missing SBOM or provenance, found {sorted(kinds)}")
    if not SBOM_PACKAGES <= packages:
        raise ValueError(f"SBOM lacks {sorted(SBOM_PACKAGES - packages)}")


def merge(paths, output, version):
    """Combine one-platform archives into one archive; return its digest."""
    blobs, found = {}, {}

    def keep(archive, item):
        blobs[item["digest"]] = data = archive.blob(item)
        return data

    for path in paths:
        archive = Archive(path)
        item, config = archive.image()
        platform = f"{config['os']}/{config['architecture']}"
        labels = config["config"]["Labels"]
        if labels["org.opencontainers.image.version"] != version:
            raise ValueError(f"{path} is not version {version}")
        (attestation,) = [m for m in archive.index()["manifests"] if is_attestation(m)]
        check_attestations(archive, attestation, item["digest"])
        for entry in (item, attestation):
            contents = json.loads(keep(archive, entry))
            for blob in [contents["config"], *contents["layers"]]:
                keep(archive, blob)
        if platform in found:
            raise ValueError(f"Two images for {platform}")
        found[platform] = ([item, attestation], labels)
    if sorted(found) != PLATFORMS:
        raise ValueError(f"Expected {PLATFORMS}, got {sorted(found)}")
    if found[PLATFORMS[0]][1] != found[PLATFORMS[1]][1]:
        raise ValueError("The platforms have different labels")

    index = encode(
        {
            "schemaVersion": 2,
            "mediaType": INDEX,
            "manifests": [item for p in PLATFORMS for item in found[p][0]],
            # GitHub shows the package description from the index.
            "annotations": found[PLATFORMS[0]][1],
        }
    )
    root = descriptor(index, INDEX)
    blobs[root["digest"]] = index
    files = {
        "oci-layout": encode({"imageLayoutVersion": "1.0.0"}),
        "index.json": encode({"schemaVersion": 2, "manifests": [root]}),
    }
    for digest, data in sorted(blobs.items()):
        files["blobs/sha256/" + digest.removeprefix("sha256:")] = data
    with tarfile.open(output, "w") as tar:
        # skopeo gives directories it has to create itself to root, and fails.
        for name in ("blobs", "blobs/sha256"):
            info = tarfile.TarInfo(name)
            info.type, info.mode = tarfile.DIRTYPE, 0o755
            tar.addfile(info)
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return root["digest"]


def tags(version, released):
    """Tags to move to `version`, given every released version."""
    match = VERSION.fullmatch(version)
    if not match:
        raise ValueError(f"Not a version that can be an image tag: {version}")
    if match[4]:
        return [version]
    this = tuple(int(part) for part in match.group(1, 2, 3))
    stable = [VERSION.fullmatch(name.removeprefix("v")) for name in released]
    stable = [tuple(map(int, m.group(1, 2, 3))) for m in stable if m and not m[4]]
    result = [version]
    if all(other <= this for other in stable if other[:2] == this[:2]):
        result.append(f"{this[0]}.{this[1]}")
    if all(other <= this for other in stable):
        result.append("latest")
    return result


def section(version, digest):
    return f"""{BEGIN}
## Container image

`{IMAGE}:{version}` for `linux/amd64` and `linux/arm64`. To pin exactly this image, use its digest:

```sh
docker pull {IMAGE}@{digest}
```

Verify its signature with [cosign](https://docs.sigstore.dev/cosign/system_config/installation/) 3 or later, and its build provenance with the [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify):

```sh
cosign verify {IMAGE}@{digest} \\
  --certificate-identity https://github.com/{WORKFLOW}@refs/tags/v{version} \\
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

gh attestation verify oci://{IMAGE}@{digest} \\
  --repo noemaforge/vimanam \\
  --signer-workflow {WORKFLOW} \\
  --source-ref refs/tags/v{version}
```

See the [container image guide](https://docs.vimanam.dev/installation/#container-image).
{END}"""


def notes(body, version, digest):
    """Release notes with the image section added, or replaced in place."""
    text = section(version, digest)
    begin, end = body.find(BEGIN), body.find(END)
    if (begin < 0) != (end < 0) or end < begin:
        raise ValueError("The release notes have an incomplete image section")
    if begin >= 0:
        return body[:begin] + text + body[end + len(END) :]
    return body.rstrip() + "\n\n" + text + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("layers", help="print an archive's layer diff IDs")
    command.add_argument("archive", type=Path)
    command = commands.add_parser("merge", help="combine archives, print the digest")
    command.add_argument("--version", required=True)
    command.add_argument("--output", type=Path, required=True)
    command.add_argument("archives", type=Path, nargs="+")
    command = commands.add_parser(
        "tags", help="print the tags to move; release names on standard input"
    )
    command.add_argument("version")
    command = commands.add_parser(
        "notes", help="add the image to the release notes on standard input"
    )
    command.add_argument("version")
    command.add_argument("digest")
    args = parser.parse_args()
    try:
        if args.command == "layers":
            print(json.dumps(Archive(args.archive).image()[1]["rootfs"]["diff_ids"]))
        elif args.command == "merge":
            print(merge(args.archives, args.output, args.version))
        elif args.command == "tags":
            print("\n".join(tags(args.version, sys.stdin.read().split())))
        else:
            sys.stdout.write(notes(sys.stdin.read(), args.version, args.digest))
    except (ValueError, KeyError, OSError, tarfile.TarError) as error:
        parser.exit(1, f"{type(error).__name__}: {error}\n")


if __name__ == "__main__":
    main()
