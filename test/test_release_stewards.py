import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import release_stewards as stewards


class ReleaseStewardClientTest(unittest.TestCase):
    def test_status_pins_all_three_stores_and_identifies_missing_acceptance(self):
        chain = Mock(wallet="wallet", genesis="genesis")
        chain.head.return_value = (43, "finalized")
        chain.call.side_effect = [
            {"specName": "silt-sdk", "specVersion": 26}, "state bytes", "proposal bytes", "mask bytes",
        ]
        def codec(_, command, data=None):
            if command == "steward-storage":
                return {"state": "state", "proposal": "queued", "acceptances": "consent"}
            if command == "steward-decode-state":
                self.assertEqual(data, {"state": "state bytes", "proposal": "proposal bytes", "acceptances": "mask bytes"})
                return {"members": [{"address": "a"}], "accepted_mask": 2, "proposal": {"intent": {
                    "change": {"Rotate": {"members": [[0], [1], [2]]}}}}}
            self.assertEqual((command, data), ("encode-addresses", [[0], [1], [2]]))
            return ["a", "b", "c"]
        with patch.object(stewards, "local", side_effect=codec):
            state = stewards.snapshot(chain)
        self.assertEqual(state["height"], 43)
        self.assertEqual([a.args[-1] for a in chain.call.call_args_list], ["finalized"] * 4)
        self.assertEqual([r["status"] for r in state["proposal"]["members"]],
                         ["retained", "accepted", "awaiting acceptance"])

    def test_cannot_draft_short_notice_or_cancel_an_unrelated_proposal(self):
        chain = Mock()
        state = dict(spec_version=26, generation=5, nonce=44, proposal=None, height=401, notice_blocks=57_600)
        with self.assertRaisesRegex(ValueError, "entire notice"):
            stewards.draft(SimpleNamespace(command="draft-rotation", height=58_001), chain, state)
        state["proposal"] = {"proposal_hash": "expected"}
        with self.assertRaisesRegex(ValueError, "differs"):
            stewards.draft(SimpleNamespace(command="draft-cancel", proposal_hash="different"), chain, state)
