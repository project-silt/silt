"""Exercise the same Docker image export verifier used by the SDK release packager."""
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packages" / "silt-testnet"))
from package_sdk_release import verify_image_origins


def write_image(path, predicate, labels=None):
    files = {}

    def blob(value, media_type):
        data = json.dumps(value).encode()
        digest = hashlib.sha256(data).hexdigest()
        files["blobs/sha256/" + digest] = data
        return {"mediaType": media_type, "digest": "sha256:" + digest, "size": len(data)}

    config = blob({"config": {"Labels": labels or {}}}, "application/vnd.oci.image.config.v1+json")
    provenance = blob({"predicate": predicate}, "application/vnd.in-toto+json")
    manifest = blob({"schemaVersion": 2, "config": config, "layers": [provenance]},
                    "application/vnd.oci.image.manifest.v1+json")
    files["manifest.json"] = json.dumps([{"Config": "blobs/" + config["digest"].replace(":", "/")}]).encode()
    files["index.json"] = json.dumps({"schemaVersion": 2, "manifests": [manifest]}).encode()
    with tarfile.open(path, "w") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))


class ExportedImageOrigins(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.image = Path(directory.name) / "image.tar"

    def test_buildkit_source_fields_reject_checkout_paths_independently(self):
        checkout = "/sample/build/checkout"
        for predicate in (
            {"buildDefinition": {"externalParameters": {"request": {"root": {"request": {
                "args": {"vcs:source": checkout}}}}}}},
            {"runDetails": {"metadata": {"buildkit_metadata": {"vcs": {"source": checkout}}}}},
        ):
            with self.subTest(field=next(iter(predicate))):
                write_image(self.image, predicate)
                with self.assertRaisesRegex(ValueError, "unsafe Git origin") as failed:
                    verify_image_origins(self.image)
                self.assertNotIn(checkout, str(failed.exception))

    def test_accept_clean_metadata_and_public_remotes(self):
        for labels in ({}, {"org.opencontainers.image.source": "https://example.org/project/silt.git"},
                       {"org.opencontainers.image.source": "git@example.org:project/silt.git"}):
            with self.subTest(labels=labels):
                write_image(self.image, {}, labels)
                verify_image_origins(self.image)

    def test_reject_private_or_credential_bearing_origins(self):
        for origin in ("file:///sample/checkout", "../checkout", r"C:\sample\checkout",
                       "https://example-user:example-password@example.org/project.git",
                       "https://example-user@example.org/project.git", "https://example.org/project.git?ref=sample"):
            with self.subTest(origin=origin):
                write_image(self.image, {}, {"org.opencontainers.image.source": origin})
                with self.assertRaisesRegex(ValueError, "unsafe Git origin") as failed:
                    verify_image_origins(self.image)
                self.assertNotIn(origin, str(failed.exception))


if __name__ == "__main__":
    unittest.main()
