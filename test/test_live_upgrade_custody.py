import copy
import hashlib
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

LOCALNET = Path(__file__).resolve().parents[1] / "substrate" / "localnet"
sys.path.insert(0, str(LOCALNET))
from sdk_upgrade_custody import capture, compare_pair, encoded_hash, free_accounts, storage_size, submitted_code
from sdk_custody import storage_pages


class UpgradeCustodyTests(unittest.TestCase):
    def test_count_independent_positions_across_the_layout_change(self):
        old, new = "SiltDelegation.Members", "SiltDelegation.MemberSharesV2"
        stake = [["SOAK", "validator", "alice", "1"], ["SOAK", "validator", "bob", "2"],
                 ["SOAK", "validator", "validator", "1"], ["SOAK", "validator", "exited", "0"]]
        header = {"parentHash": "parent", "stateRoot": "root"}
        chain = Mock()
        for version, old_count in ((24, 4), (25, 4), (25, 1), (25, 0)):
            records = {old: stake[:old_count], "Silt.TerminalPow": ["mined"]}
            if version == 25:
                records[new] = stake[old_count:]
            prefixes = {store: "0x" + bytes([i]).hex() for i, store in enumerate(records)}
            chain.call.side_effect = [{"specName": "silt-sdk", "specVersion": version},
                                      {"number": "0x1"}, "mined", "0x00"]
            def pages(endpoint, block, store, prefix):
                return [[(prefix + bytes([i]).hex(), "0x00") for i in range(len(records[store]))]]
            with self.subTest(version=version, old_count=old_count), \
                 patch("sdk_upgrade_custody.finalized_ancestor", return_value=(5, "block", header)), \
                 patch("sdk_upgrade_custody.storage_pages", side_effect=pages), \
                 patch("sdk_upgrade_custody.local", side_effect=lambda d, op, store, data: records[store]), \
                 patch("sdk_upgrade_custody.reconcile", return_value={"subnets": {}}), \
                 patch("sdk_upgrade_custody.elected_exposures", return_value={}):
                self.assertEqual(capture(chain, "decoder", prefixes, 5)["independentAlphaPositions"], 2)

    def test_missing_position_prefix_fails_before_storage_scan(self):
        stores = ("SiltDelegation.Members", "SiltDelegation.MemberSharesV2")
        chain = Mock()
        chain.call.return_value = {"specName": "silt-sdk", "specVersion": 25}
        for present, missing in (stores, stores[::-1]):
            with self.subTest(missing=missing), \
                 patch("sdk_upgrade_custody.finalized_ancestor", return_value=(5, "block", {})), \
                 patch("sdk_upgrade_custody.storage_pages") as scan, \
                 self.assertRaisesRegex(ValueError, "required position prefix " + missing):
                capture(chain, "decoder", {present: "0xab"}, 5)
            scan.assert_not_called()

    def test_submitted_code_binds_the_exact_bare_envelope(self):
        # Six SCALE bytes of payload: bare v5, SiltTransactions, enact, two code bytes.
        self.assertEqual(bytes(submitted_code("0x18050203080061")), bytes.fromhex("0061"))
        for malformed in ("0x18050201080061", "0x18050203040061", "0x180502030800", "0x1c050203080061"):
            with self.subTest(malformed=malformed), self.assertRaises(ValueError):
                submitted_code(malformed)

    def test_keyed_digest_binds_owners_and_value_lengths(self):
        first = [("0x00", "0x0102"), ("0x03", "0x04")]
        self.assertEqual(storage_size(first), {"records": 2, "keyBytes": 2, "valueBytes": 3})
        self.assertEqual(storage_size([]), {"records": 0, "keyBytes": 0, "valueBytes": 0})
        self.assertNotEqual(encoded_hash(first), encoded_hash([("0x0001", "0x02"), first[1]]))
        self.assertNotEqual(encoded_hash(first), encoded_hash([("0x00", "0x04"), ("0x03", "0x0102")]))

    def test_storage_page_ordering_matches_canonical_keys_and_binds_the_requested_block(self):
        keys = ["0x12aa", "0x12bb"]
        changes = [[keys[1], "0x02"], [keys[0], "0x01"]]
        for block, rows in (("expected", changes), ("other", changes), ("expected", changes[:1])):
            with self.subTest(block=block, rows=rows), patch("sdk_custody.rpc", side_effect=[
                keys, [{"block": block, "changes": rows}], []]):
                pages = storage_pages("local", "expected", "Silt.Free", "0x12")
                if block == "expected" and len(rows) == 2:
                    self.assertEqual(list(pages), [sorted(changes)])
                else:
                    with self.assertRaises(ValueError):
                        list(pages)

    def test_native_account_key_is_authenticated_by_the_concat_hasher(self):
        prefix, owner = "0xfeed", bytes(32)
        hashed = hashlib.blake2b(owner, digest_size=16).digest().hex()
        amount = "0x" + (103).to_bytes(8, "little").hex()
        self.assertEqual(free_accounts(prefix, [(prefix + hashed + owner.hex(), amount)]), {owner.hex(): 103})
        with self.assertRaisesRegex(ValueError, "invalid native balance key"):
            free_accounts(prefix, [(prefix + "01" * 16 + owner.hex(), amount)])

    def setUp(self):
        self.before = {"height": 120, "block": "parent", "parent": "grandparent", "free": {"alice": 110, "bob": 2},
                       "orders": {"AREA": {"Buy": 40, "Sell": 50}}, "elected": {"alice": {"alice": 4, "bob": 2}},
                       "digests": {"Silt.Free": "a", "SiltMarket.OrderPages": "c", "Silt.Bonds": "d",
                                   "Silt.Nominees": "e", "SiltDelegation.Members": "f", "SiltSubnets.Holdings": "g"},
                       "custody": {"subnets": {"AREA": {"staked": 2}}, "existing": 200, "pos_issued": 50,
                                   "custody": {"liquid": 112}}}
        self.after = copy.deepcopy(self.before)
        self.after.update(height=121, block="child", parent="parent", free={"alice": 116, "bob": 5})
        self.after["custody"].update(existing=209, pos_issued=59, custody={"liquid": 121})
        self.credits = {"alice": 6, "bob": 3}

    def test_legitimate_reward_credited_to_each_owner(self):
        compare_pair(self.before, self.after, self.credits)

    def test_same_totals_do_not_hide_owner_price_or_position_changes(self):
        for store in ("SiltMarket.OrderPages", "Silt.Bonds", "Silt.Nominees", "SiltDelegation.Members", "SiltSubnets.Holdings"):
            with self.subTest(store=store), self.assertRaisesRegex(ValueError, "owned records changed"):
                modified = copy.deepcopy(self.after)
                modified["digests"][store] = "changed"
                compare_pair(self.before, modified, self.credits)
        self.after["free"].update(alice=115, bob=6)
        with self.assertRaisesRegex(ValueError, "outside the certified staking reward"):
            compare_pair(self.before, self.after, self.credits)

    def test_parent_and_issuance_checks_reject_disconnected_or_double_paid_blocks(self):
        modified = copy.deepcopy(self.after)
        modified["parent"] = "another history"
        with self.assertRaisesRegex(ValueError, "discontinuous"):
            compare_pair(self.before, modified, self.credits)
        self.after["custody"]["pos_issued"] += 1
        with self.assertRaisesRegex(ValueError, "issuance"):
            compare_pair(self.before, self.after, self.credits)


if __name__ == "__main__":
    unittest.main()
