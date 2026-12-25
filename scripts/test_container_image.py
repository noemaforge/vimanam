"""Tests for the container image helper; no registry, Docker or GitHub access."""

import hashlib
import importlib.util
import io
import re
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    "image", ROOT / "scripts/container/image.py"
)
image = importlib.util.module_from_spec(spec)
spec.loader.exec_module(image)
DIGEST = "sha256:" + "a" * 64


def archive(path, architecture, version="2.10.0", packages=None, corrupt=False):
    """Write a one-platform archive the way BuildKit lays it out."""
    blobs = {}

    def add(value, media_type, **extra):
        data = value if isinstance(value, bytes) else image.encode(value)
        item = image.descriptor(data, media_type)
        blobs[item["digest"]] = data
        return item | extra

    labels = {"org.opencontainers.image.version": version}
    config = {
        "os": "linux",
        "architecture": architecture,
        "config": {"Labels": labels},
        "rootfs": {"diff_ids": ["sha256:" + hashlib.sha256(b"layer").hexdigest()]},
    }
    platform = add(
        {
            "config": add(config, "config"),
            "layers": [add(f"layer {architecture}".encode(), "layer")],
        },
        "manifest",
        platform={"os": "linux", "architecture": architecture},
    )
    names = image.SBOM_PACKAGES if packages is None else packages
    sbom = {"predicate": {"packages": [{"name": name} for name in sorted(names)]}}
    kinds = [(sbom, image.SPDX), ({"predicate": {}}, image.SLSA + "v1")]
    attestation = add(
        {
            "config": add({"config": {}}, "config"),
            "layers": [
                add(value, "in-toto", annotations={image.PREDICATE: kind})
                for value, kind in kinds
            ],
        },
        "manifest",
        annotations={
            "vnd.docker.reference.type": "attestation-manifest",
            "vnd.docker.reference.digest": platform["digest"],
        },
    )
    root = add({"manifests": [platform, attestation]}, image.INDEX)
    if corrupt:
        blobs[platform["digest"]] += b" "
    files = {"index.json": image.encode({"manifests": [root]})}
    for digest, data in blobs.items():
        files["blobs/sha256/" + digest.removeprefix("sha256:")] = data
    with tarfile.open(path, "w") as tar:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return path


class MergeTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name)
        self.amd64 = archive(self.path / "amd64.tar", "amd64")
        self.arm64 = archive(self.path / "arm64.tar", "arm64")
        self.output = self.path / "image.tar"

    def merge(self, *paths):
        return image.merge(paths, self.output, "2.10.0")

    def test_combines_both_platforms_with_their_attestations(self):
        digest = self.merge(self.amd64, self.arm64)
        merged = image.Archive(self.output)
        index = merged.index()
        self.assertEqual(digest, image.descriptor(image.encode(index), "")["digest"])
        platforms = [
            m.get("platform", {}).get("architecture") for m in index["manifests"]
        ]
        self.assertEqual(platforms, ["amd64", None, "arm64", None])
        for item in index["manifests"]:
            manifest = merged.json(item)
            for blob in [manifest["config"], *manifest["layers"]]:
                merged.blob(blob)

    def test_order_of_the_archives_does_not_change_the_digest(self):
        first = self.merge(self.amd64, self.arm64)
        self.assertEqual(first, self.merge(self.arm64, self.amd64))

    def test_rejects_a_missing_or_repeated_platform(self):
        for paths in ([self.amd64], [self.amd64, self.amd64]):
            with self.assertRaises(ValueError):
                self.merge(*paths)

    def test_rejects_another_version(self):
        other = archive(self.path / "other.tar", "arm64", version="2.9.0")
        with self.assertRaisesRegex(ValueError, "not version"):
            self.merge(self.amd64, other)

    def test_rejects_an_incomplete_sbom(self):
        other = archive(self.path / "other.tar", "arm64", packages={"git"})
        with self.assertRaisesRegex(ValueError, "SBOM lacks"):
            self.merge(self.amd64, other)

    def test_rejects_a_changed_blob(self):
        other = archive(self.path / "other.tar", "arm64", corrupt=True)
        with self.assertRaisesRegex(ValueError, "does not match"):
            self.merge(self.amd64, other)


class TagTests(unittest.TestCase):
    RELEASED = ("v2.9.0", "v2.9.1", "v2.10.0", "v2.11.0-rc.1", "not-a-version")

    def tags(self, version, *released):
        return image.tags(version, [*self.RELEASED, *released])

    def test_newest_release_moves_every_tag(self):
        self.assertEqual(self.tags("2.10.0"), ["2.10.0", "2.10", "latest"])
        self.assertEqual(self.tags("2.10.1"), ["2.10.1", "2.10", "latest"])

    def test_versions_compare_as_numbers(self):
        self.assertEqual(self.tags("2.9.10"), ["2.9.10", "2.9"])

    def test_patch_of_an_older_line_leaves_latest(self):
        self.assertEqual(self.tags("2.9.2"), ["2.9.2", "2.9"])

    def test_repeating_an_old_release_leaves_newer_tags(self):
        self.assertEqual(self.tags("2.9.0"), ["2.9.0"])

    def test_prerelease_moves_only_its_own_tag(self):
        self.assertEqual(self.tags("2.11.0-rc.1"), ["2.11.0-rc.1"])

    def test_rejects_what_cannot_be_a_tag(self):
        for version in ("2.10", "2.10.0+build", "v2.10.0", "2.10.0 latest"):
            with self.assertRaises(ValueError):
                self.tags(version)


class NotesTests(unittest.TestCase):
    BODY = "## Release Notes\n\nText.\n"

    def test_appends_then_replaces_in_place(self):
        once = image.notes(self.BODY, "2.10.0", DIGEST)
        self.assertTrue(once.startswith(self.BODY))
        self.assertIn(f"{image.IMAGE}@{DIGEST}", once)
        self.assertIn(f"{image.WORKFLOW}@refs/tags/v2.10.0", once)
        edited = once + "\nAdded by a maintainer.\n"
        self.assertEqual(image.notes(edited, "2.10.0", DIGEST), edited)
        other = image.notes(edited, "2.10.0", "sha256:" + "b" * 64)
        self.assertNotIn(DIGEST, other)
        self.assertTrue(other.endswith("Added by a maintainer.\n"))

    def test_rejects_a_damaged_section(self):
        for damaged in (image.BEGIN, image.END, image.END + image.BEGIN):
            with self.assertRaises(ValueError):
                image.notes(damaged, "2.10.0", DIGEST)


class PinTests(unittest.TestCase):
    def test_the_signing_identity_is_the_same_everywhere(self):
        name = image.WORKFLOW.removeprefix("noemaforge/vimanam/")
        workflow = (ROOT / name).read_text()
        self.assertIn(f"SIGNER: {image.WORKFLOW}\n", workflow)
        self.assertIn(f"IMAGE: {image.IMAGE}\n", workflow)
        guide = ROOT / "site/src/content/docs/installation.mdx"
        self.assertIn(f"https://github.com/{image.WORKFLOW}@", guide.read_text())

    def test_every_image_is_pinned_by_digest(self):
        for name in ("Dockerfile", "Dockerfile.tools"):
            lines = (ROOT / "docker" / name).read_text().splitlines()
            sources = [
                line
                for line in lines
                if line.startswith("FROM ") and not line.startswith("FROM scratch ")
            ]
            self.assertTrue(sources)
            for line in sources:
                self.assertRegex(
                    line, re.compile(r"^FROM \S+:\S+@sha256:[0-9a-f]{64}( AS |$)")
                )


if __name__ == "__main__":
    unittest.main()
