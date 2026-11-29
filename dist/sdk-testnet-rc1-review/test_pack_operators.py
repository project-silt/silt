"""The portable operator kit contains the release inventory and its quick-start."""
import hashlib
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
import unittest

from pack_operators import package


class OperatorKit(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.bundle = root / "release"
        self.bundle.mkdir()
        self.output = root / "kit.tar.gz"
        self.payload = self.bundle / "release.json"
        self.payload.write_bytes(b"public release\n")
        self.digest = hashlib.sha256(self.payload.read_bytes()).hexdigest()
        self.manifest = self.bundle / "SHA256SUMS"
        self.manifest.write_text(f"{self.digest}  release.json\n")

    def test_only_listed_payloads_travel_with_the_guide_and_manifest(self):
        (self.bundle / ".DS_Store").write_bytes(b"local metadata")
        package(self.bundle, self.output)
        with tarfile.open(self.output) as archive:
            self.assertEqual(archive.getnames(), [
                "silt-sdk-testnet-rc1/SHA256SUMS", "silt-sdk-testnet-rc1/START.md",
                "silt-sdk-testnet-rc1/release.json",
            ])
            self.assertEqual(archive.extractfile(archive.getmembers()[-1]).read(),
                             self.payload.read_bytes())

    def test_missing_or_changed_payload_leaves_no_finished_kit(self):
        self.payload.write_bytes(b"edited release\n")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            package(self.bundle, self.output)
        self.assertFalse(self.output.exists())
        self.payload.unlink()
        with self.assertRaisesRegex(ValueError, "missing"):
            package(self.bundle, self.output)
        self.assertFalse(self.output.exists())

    def test_ambiguous_inventory_and_existing_destination_are_rejected(self):
        line = self.manifest.read_text()
        for inventory in ("", line * 2, f"{self.digest}  START.md\n", f"{self.digest}  ../guide\n"):
            with self.subTest(inventory=inventory):
                self.manifest.write_text(inventory)
                with self.assertRaises(ValueError):
                    package(self.bundle, self.output)
                self.assertFalse(self.output.exists())
        self.manifest.write_text(line)
        self.output.write_bytes(b"earlier kit")
        with self.assertRaises(FileExistsError):
            package(self.bundle, self.output)
        self.assertEqual(self.output.read_bytes(), b"earlier kit")
