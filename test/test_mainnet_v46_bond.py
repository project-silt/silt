"""siltcli on mainnet silt-pq 46 and 47: they carry the silt-scp-lab v45 rules under the mainnet name."""
import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_wallet import (is_scp_runtime, scp_wallet_state, supports_bonded_payment, supports_bonded_reads,
                        supports_runtime)

MAINNET_V46 = {"specName": "silt-pq", "specVersion": 46, "transactionVersion": 1}
MAINNET_V33 = {"specName": "silt-pq", "specVersion": 33, "transactionVersion": 1}
BOND = {"Paid": {"fee": "Native", "call": "BondScpParticipation"}}


class MainnetV46Tests(unittest.TestCase):
    def test_v46_is_the_scp_family(self):
        self.assertTrue(is_scp_runtime(MAINNET_V46))
        self.assertTrue(supports_bonded_reads(MAINNET_V46))
        self.assertTrue(is_scp_runtime({"specName": "silt-scp-lab", "specVersion": 45}))

    def test_v47_is_v46_without_the_bridge_subsidy(self):
        v47 = {**MAINNET_V46, "specVersion": 47}
        self.assertTrue(is_scp_runtime(v47))
        self.assertTrue(supports_bonded_reads(v47))
        self.assertTrue(supports_bonded_payment(v47, BOND))

    def test_mined_mainnet_and_unknown_versions_are_not(self):
        self.assertFalse(is_scp_runtime(MAINNET_V33))
        self.assertTrue(supports_runtime(MAINNET_V33))
        # A later mainnet runtime must be checked and listed before siltcli signs for it.
        self.assertFalse(is_scp_runtime({"specName": "silt-pq", "specVersion": 48}))
        self.assertFalse(supports_bonded_reads({**MAINNET_V46, "transactionVersion": 2}))

    def test_bond_and_transfer_can_be_signed_on_v46(self):
        self.assertTrue(supports_bonded_payment(MAINNET_V46, BOND))
        self.assertTrue(supports_bonded_payment(MAINNET_V46, {"Transfer": {"to": [0] * 32, "amount": 1}}))
        self.assertFalse(supports_bonded_payment(MAINNET_V46, {"Bond": {"amount": 1}}))
        self.assertFalse(supports_bonded_payment(MAINNET_V33, BOND))
        self.assertFalse(supports_bonded_payment(MAINNET_V46, {"Paid": {"fee": "Alpha", "call": "BondScpParticipation"}}))

    def test_wallet_state_reads_the_runtime_api_on_v46(self):
        chain = MagicMock()
        chain.call.return_value = "0x" + "01" + "01" + "00" + "00"  # active, migrated, no bond, no plan
        state = scp_wallet_state(chain, MAINNET_V46, "0xblock", bytes(32))
        self.assertEqual(state, dict(active=True, migrated=True, bonded_at=None, attendance_plan=False))
        chain.call.assert_called_once()
        self.assertEqual(chain.call.call_args.args[1], "SiltScpApi_wallet_state")

    def test_wallet_state_is_inactive_before_the_bridge(self):
        chain = MagicMock()
        self.assertFalse(scp_wallet_state(chain, MAINNET_V33, "0xblock", bytes(32))["active"])
        chain.call.assert_not_called()


if __name__ == "__main__":
    unittest.main()
