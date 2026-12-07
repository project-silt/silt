import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet"))
import sdk_staking_capacity as capacity


class StakingCapacityTests(unittest.TestCase):
    def report(self, *, candidates=16, nominators=1008, active=1024, outgoing=None, pos=True):
        pinned, parent = "0x" + "ab"*32, "0x" + "cd"*32
        genesis = "0x" + "01"*32
        # An outgoing snapshot for rotation 41 remains in finalized block 42.
        suffix = "10"*8 + (41).to_bytes(4, "little").hex()
        preceding = "0x" + "11"*32
        def call(method, *args):
            if method == "state_getRuntimeVersion" and args == (pinned,):
                return {"specName": "silt-sdk", "specVersion": 19}
            if method == "state_getKeysPaged":
                prefix, limit, after, at = args
                self.assertEqual((limit, after, at), (3, None, pinned))
                return [prefix + suffix] if outgoing is not None else []
            if method == "chain_getHeader" and args == (parent,):
                return {"parentHash": preceding}
            if method == "chain_getBlockHash" and args == (40,):
                return preceding
            if method == "state_getStorage" and args[1] == pinned:
                value = active if args[0] == capacity.REWARD_ACCOUNTS else outgoing
                return "0x" + value.to_bytes(8, "little").hex()
            self.fail((method, args))
        def funded(endpoint, block, decoder, name, prefix, version):
            self.assertEqual(block, pinned)
            return [1] * (candidates if name.endswith(".Bonds") else nominators)
        def exposures(chain, at):
            self.assertIn(at, (pinned, preceding))
            unique = active if at == pinned else outgoing
            # Two elected validators can share the same backers.
            return {"a": dict.fromkeys(range(unique), 1), "b": {0: 1}} if unique else {}
        with patch.object(capacity, "Chain", return_value=Mock(call=call, genesis=genesis)), \
                patch.object(capacity, "finalized_ancestor", return_value=(42, pinned, {"parentHash": parent, "stateRoot": pinned})), \
                patch.object(capacity, "local", return_value={"Silt.Bonds": "b", "Silt.Nominees": "n"}), \
                patch.object(capacity, "rows", side_effect=funded), \
                patch.object(capacity, "launch_params", return_value={"seats": 16}), \
                patch.object(capacity, "consensus", return_value={"pos": pos, "minSigners": 11}), \
                patch.object(capacity, "elected_exposures", side_effect=exposures):
            return capacity.preflight("test", genesis, "decoder", 42)

    def test_pinned_populations_check_funding_current_and_outgoing_separately(self):
        self.assertTrue(self.report(outgoing=1024)["withinV20PopulationBounds"])
        self.assertFalse(self.report(outgoing=1030)["withinV20PopulationBounds"])
        self.assertFalse(self.report(active=1025)["withinV20PopulationBounds"])
        self.assertFalse(self.report(nominators=1009)["withinV20PopulationBounds"])

    def test_old_pow_chain_with_too_few_remaining_signer_slots(self):
        report = self.report(candidates=3, nominators=1021, active=0, pos=False)
        self.assertFalse(report["withinV20PopulationBounds"])
        self.assertEqual(report["slotsNeededForMinimumFoundingSigners"], 8)


if __name__ == "__main__":
    unittest.main()
