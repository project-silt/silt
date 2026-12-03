"""Independent wire checks used by the live storage migration verifier."""

import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet"))
from sdk_stake_migration import NEW, OLD, compact_u128, members
from silt_cli_status import Scale


class StakeLayoutTests(unittest.TestCase):
    def test_compact_boundaries_and_canonical_encoding(self):
        for wire, expected in [
            ("0xfc", 63),
            ("0x0101", 64),
            ("0xfdff", 16_383),
            ("0x02000100", 16_384),
            ("0x0300000040", 1 << 30),
            ("0x33" + "ff" * 16, 2**128 - 1),
        ]:
            reader = Scale(wire)
            self.assertEqual(compact_u128(reader), expected)
            reader.finish()
        for wire in ("0x0100", "0x16000000", "0x0300010000", "0x070000004000", "0x37", "0x0301"):
            with self.subTest(wire=wire), self.assertRaises(ValueError):
                compact_u128(Scale(wire))

    def test_live_legacy_and_compact_key_overlap_is_rejected(self):
        prefixes = {OLD: "0x12", NEW: "0x13"}

        def pages(endpoint, block, store, prefix):
            value = "0x" + ("00" * 48 if store == OLD else "000000")
            return [[(prefix + "ab", value)]]

        with patch("sdk_stake_migration.storage_pages", side_effect=pages):
            with self.assertRaisesRegex(ValueError, "two physical keys"):
                members(SimpleNamespace(endpoint=None), prefixes, None)


if __name__ == "__main__":
    unittest.main()
