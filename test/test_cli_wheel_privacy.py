"""Release packaging rejects machine-local information before exposing the wheel."""
from pathlib import Path
import os
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packages/silt-cli"))
from build_macos_wheel import NATIVE, PROJECT, platform_floor, publish_checked_wheel


class CliWheelPrivacy(unittest.TestCase):
    def test_release_rejects_foreign_home_paths_and_preserves_existing_file(self):
        for home in (b"/Users/other-builder/", b"/home/other-builder/", br"C:\Users\other-builder\src"):
            for helper in NATIVE:
                with self.subTest(home=home, helper=helper), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    staged = root / "stage"
                    staged.mkdir()
                    archive = staged / "checked.whl"
                    with ZipFile(archive, "w") as wheel:
                        for name in NATIVE:
                            wheel.writestr(f"{PROJECT}/bin/{name}", (home if name == helper else b"/silt/source/") + b"lib.rs")
                    published = root / archive.name
                    published.write_bytes(b"previously verified")
                    with self.assertRaisesRegex(ValueError, "home-directory path"):
                        publish_checked_wheel(archive, root)
                    self.assertEqual(published.read_bytes(), b"previously verified")

    def test_native_helper_rejects_debug_records_from_another_build_volume(self):
        sources = ["arm64", "MH_MAGIC_64 ARM64 EXECUTE", "cmd LC_BUILD_VERSION\ncmdsize 32\nplatform 1\nminos 11.0",
                   "helper:\n\t/usr/lib/libSystem.B.dylib"]
        for symbols, accepted in ((b"0000 - 00 0001 OSO /Volumes/build-volume/target/wallet.o", False),
                                  (b"0000 T _main", True)):
            with patch("build_macos_wheel.subprocess.check_output", side_effect=[*sources, symbols]):
                if accepted:
                    self.assertEqual(platform_floor(Path("helper")), 11)
                else:
                    with self.assertRaisesRegex(ValueError, "debug-map path"):
                        platform_floor(Path("helper"))

    def test_release_checks_other_wheel_members_and_publishes_clean_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            staged = root / "stage"
            staged.mkdir()
            archive = staged / "checked.whl"
            with patch.dict(os.environ, {"SILT_PRIVACY_TERMS": "private-build-label"}):
                for metadata, accepted in ((b"private-build-label", False), (b"package metadata", True)):
                    with ZipFile(archive, "w") as wheel:
                        for name in NATIVE:
                            wheel.writestr(f"{PROJECT}/bin/{name}", b"/silt/source/lib.rs")
                        wheel.writestr("metadata.txt", metadata)
                    if accepted:
                        expected = archive.read_bytes()
                        self.assertEqual(publish_checked_wheel(archive, root).read_bytes(), expected)
                    else:
                        with self.assertRaisesRegex(ValueError, "privacy check failed"):
                            publish_checked_wheel(archive, root)
                        self.assertFalse((root / archive.name).exists())




class LinuxWheelCheckTests(unittest.TestCase):
    def test_linux_helpers_must_match_the_named_machine(self):
        import tempfile
        from build_macos_wheel import linux_check
        def elf(machine):
            return b"\x7fELF" + bytes([2, 1, 1]) + bytes(9) + (3).to_bytes(2, "little") + machine.to_bytes(2, "little")
        with tempfile.TemporaryDirectory() as tmp:
            helper = Path(tmp) / "silt-wallet"
            helper.write_bytes(elf(62) + bytes(64))
            linux_check(helper, "linux-amd64")
            with self.assertRaisesRegex(ValueError, "not a linux-arm64 executable"):
                linux_check(helper, "linux-arm64")
            helper.write_bytes(b"\xcf\xfa\xed\xfe" + bytes(64))  # Mach-O
            with self.assertRaisesRegex(ValueError, "not a 64-bit little-endian ELF"):
                linux_check(helper, "linux-amd64")


if __name__ == "__main__":
    unittest.main()
