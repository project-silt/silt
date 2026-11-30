"""Regression tests for named wallet custody and the operator CLI transaction boundaries."""
import argparse
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

CLIENTS = Path(__file__).resolve().parents[1] / "substrate/clients"
sys.path.insert(0, str(CLIENTS))
loader = SourceFileLoader("siltcli", str(CLIENTS / "siltcli"))
cli = module_from_spec(spec_from_loader(loader.name, loader))
loader.exec_module(cli)


class CliTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.args = argparse.Namespace(home=Path(temp.name), account="operator", wallet_bin="silt-wallet",
                                      node_bin="silt-sdk-node", chain=Path(temp.name) / "spec.json",
                                      base_path=Path(temp.name) / "db", election_anchor=None,
                                      node_args=[], command="mine", as_validator=False, timeout=1,
                                      rpc="http://127.0.0.1:9944", genesis=None, amount=150_000_000,
                                      submit_only=False, mined=True)
        self.args.chain.touch()
        self.identity = {"address": "public-ss58", "account": "ab" * 32}

    def wallet(self, _binary, command, value):
        if command == "keygen":
            Path(value).write_bytes(b"x" * 32)
        return self.identity.copy()

    def test_create_preserves_existing_key_and_never_exposes_key_in_public_wallet(self):
        with patch.object(cli, "local", side_effect=self.wallet):
            public = cli.create_wallet(self.args)
            key = cli.wallet_dir(self.args) / "wallet.key"
            key.write_bytes(b"y" * 32)
            with self.assertRaisesRegex(ValueError, "already exists"):
                cli.create_wallet(self.args)
            self.assertEqual(key.read_bytes(), b"y" * 32)
            key.unlink()
            self.assertEqual(cli.public_wallet(self.args), public)
            with patch.object(cli.os, "execvp") as start:
                cli.start_node(self.args, public)
                args = start.call_args.args[1]
                self.assertEqual(args[args.index("--mine-to") + 1], public["address"])
                self.assertNotIn("--validator-key", args)
            self.args.as_validator = True
            with self.assertRaisesRegex(ValueError, "signing key unavailable"):
                cli.start_node(self.args, public)

    def test_duplicate_or_replaced_wallet_aborts_signing_and_node_flags_cannot_replace_wallet(self):
        with patch.object(cli, "local", side_effect=self.wallet):
            public = cli.create_wallet(self.args)
        with patch.object(cli, "local", return_value={"account": "00" * 32}):
            with self.assertRaisesRegex(ValueError, "does not match"):
                cli.signing_key(self.args, public)
        self.args.node_args = ["--", "--mine-to=somebody"]
        with self.assertRaisesRegex(ValueError, "payout"):
            cli.start_node(self.args, public)

    def test_amounts_are_precise_and_account_names_cannot_escape(self):
        self.assertEqual(cli.amount_grains("0.000000001"), 1)
        self.assertEqual(cli.amount_grains("0.15"), 150_000_000)
        for value in ["0", "-0.15", "0.0000000001", "1e2", "999999999999"]:
            with self.assertRaises(argparse.ArgumentTypeError):
                cli.amount_grains(value)
        with self.assertRaises(argparse.ArgumentTypeError):
            cli.account_name("../wallet")

    def test_election_anchor_names_the_same_genesis_and_canonical_block(self):
        chain = Mock()
        chain.genesis = "0x" + "12" * 32
        block = "0x" + "34" * 32
        manifest = {"genesis": chain.genesis, "hash": block, "height": 20, "committee": []}
        chain.call.side_effect = [None, manifest, block, manifest, "0x" + "56" * 32]
        self.assertIsNone(cli.election(chain)["anchor"])
        self.assertEqual(cli.election(chain)["anchor"], f"20:{block}")
        with self.assertRaisesRegex(ValueError, "disagrees"):
            cli.election(chain)

    def test_bond_checks_genesis_then_fee_and_total_self_bond_before_submission(self):
        with patch.object(cli, "rpc") as rpc:
            with self.assertRaisesRegex(ValueError, "agreed genesis"):
                cli.chain_for(self.args, signing=True)
            rpc.assert_not_called()
        chain = Mock()
        preview = {"block": "test", "account": [0xab] * 32}
        chain.prepare.return_value = preview
        funds = {"free": 150_999_999, "stake": {"bonded": 0}}
        chain.query.side_effect = lambda query, _hash: {"fee": 1_000_000} if query == "Supply" else funds
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "signing_key"), \
                patch.object(cli, "launch_params", return_value={"minimumBondGrains": 150_000_000}):
            with self.assertRaisesRegex(ValueError, "spendable|available"):
                cli.bond(self.args, self.identity)
            self.args.amount = 1
            with self.assertRaisesRegex(ValueError, "minimum|at least"):
                cli.bond(self.args, self.identity)
            chain.send_prepared.assert_not_called()

    def test_submit_only_cannot_look_like_a_receipt(self):
        chain = Mock()
        chain.prepare.return_value = {"block": "test", "account": [0xab] * 32}
        chain.query.side_effect = [{"free": 250_000_000, "stake": {"bonded": 0}}, {"fee": 1_000_000}]
        chain.send_prepared.return_value = {"state": "submitted", "preflight": {}, "tx_id": "a", "extrinsic_hash": "b"}
        self.args.submit_only = True
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "signing_key"), \
                patch.object(cli, "launch_params", return_value={"minimumBondGrains": 150_000_000}):
            answer = cli.bond(self.args, self.identity)
            self.assertEqual(answer["state"], "submitted")
            self.assertNotIn("receipt", answer)
            self.assertNotIn("height", answer)
            self.assertFalse(chain.send_prepared.call_args.kwargs["wait_for_receipt"])

    def nominator_chain(self):
        self.args.targets = ["first"]
        self.args.replace_targets = False
        self.args.amount = 50_000_000
        first = [1] * 32
        chain = Mock()
        owner = [0xab] * 32
        state = {"free": 51_000_000, "stake": {"nomination": None, "bonded": 0,
                                                "unlocking": [], "active_exposure": 0}}
        candidate = {"stake": {"bonded": 150_000_000, "suspended_until_generation": None}}
        chain.account.side_effect = lambda target: [2] * 32 if target == "second" else first
        chain.head.return_value = (50, "final")
        chain.prepare.return_value = {"account": owner, "block": "final", "height": 50}
        chain.query.side_effect = lambda q, h: ({"fee": 1_000_000} if q == "Supply" else
                                                state if q["Account"]["account"] == owner else candidate)
        chain.send_prepared.return_value = {"preflight": {}, "height": 52, "block": "included",
                                            "finalized": True, "receipt": {"fee": 1_000_000, "nonce": 1,
                                                                           "account": owner}}
        for context in (patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "signing_key"),
                        patch.object(cli, "consensus", return_value={"pos": True})):
            context.start()
            self.addCleanup(context.stop)
        return chain, state, candidate

    def test_nominate_preflights_fee_target_and_signer_before_signing(self):
        chain, funds, candidate = self.nominator_chain()
        funds["free"] -= 1
        with self.assertRaisesRegex(ValueError, "including the fee"):
            cli.nominate(self.args, self.identity)
        funds["free"] += 1
        candidate["stake"]["bonded"] = 0
        with self.assertRaisesRegex(ValueError, "no validator self-bond"):
            cli.nominate(self.args, self.identity)
        self.args.targets += ["alias-for-first"]
        with self.assertRaisesRegex(ValueError, "distinct"):
            cli.nominate(self.args, self.identity)
        self.args.targets = ["first"]
        chain.prepare.return_value["account"] = [2] * 32
        with self.assertRaisesRegex(ValueError, "signer differs"):
            cli.nominate(self.args, self.identity)
        chain.send_prepared.assert_not_called()

    def test_top_up_changing_targets_explicitly_reassigns_all_previous_principal(self):
        chain, funds, _ = self.nominator_chain()
        funds["stake"]["nomination"] = [100_000_000, [[2] * 32]]
        with self.assertRaisesRegex(ValueError, "entire nominated balance"):
            cli.nominate(self.args, self.identity)
        chain.send_prepared.assert_not_called()
        self.args.replace_targets = True
        result = cli.nominate(self.args, self.identity)
        self.assertEqual(result["amount_grains"], self.args.amount)
        self.assertEqual(chain.send_prepared.call_args.args[1],
                         {"Nominate": {"amount": self.args.amount, "targets": [[1] * 32]}})
        self.assertEqual((result["state"], result["fee_grains"]), ("finalized", 1_000_000))

    def test_unbond_uses_only_nominated_principal_and_never_self_bond(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "unbond"
        funds["stake"].update(bonded=200_000_000, nomination=[49_999_999, [[1] * 32]])
        with self.assertRaisesRegex(ValueError, "exceeds your nominated"):
            cli.exit_stake(self.args, self.identity)
        chain.send_prepared.assert_not_called()
        funds["stake"]["nomination"][0] += 1
        cli.exit_stake(self.args, self.identity)
        self.assertEqual(chain.send_prepared.call_args.args[1],
                         {"Paid": {"fee": "Native", "call": {"Stake": {"UnbondNomination": {"amount": 50_000_000}}}}})

    def test_withdraw_preflight_respects_next_block_maturity_and_active_backing(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "withdraw"
        stake = funds["stake"]
        stake["unlocking"] = [[52, 50_000_000]]
        with self.assertRaisesRegex(ValueError, "nothing withdrawable"):
            cli.exit_stake(self.args, self.identity)
        stake.update(unlocking=[[51, 50_000_000]], active_exposure=50_000_000)
        with self.assertRaisesRegex(ValueError, "nothing withdrawable"):
            cli.exit_stake(self.args, self.identity)
        chain.send_prepared.assert_not_called()
        stake["active_exposure"] = 0
        chain.call.return_value = None  # A confirmed receipt survives an unavailable parent.
        result = cli.exit_stake(self.args, self.identity)
        self.assertEqual(chain.send_prepared.call_args.args[1], {"Paid": {"fee": "Native", "call": {"Stake": "Withdraw"}}})
        self.assertEqual(result["state"], "finalized")
        self.assertIsNone(result["withdrawn_grains"])

    def test_receipt_amount_excludes_rewards_and_declines_to_guess_for_shared_blocks(self):
        chain = Mock()
        chain.call.return_value = {"parentHash": "parent"}
        before = {"nonce": 1, "free": 90_000, "stake": {"unlocking": [[10, 8], [20, 15]]}}
        after = {"nonce": 2, "free": 87_000, "stake": {"unlocking": [[20, 15]]}}
        chain.query.side_effect = lambda _, h: before if h == "parent" else after
        result = {"block": "included", "receipt": {"account": [2] * 32, "nonce": 1}}
        self.assertEqual(cli.withdrawn_principal(chain, result), 8)
        after["nonce"] = 3
        self.assertIsNone(cli.withdrawn_principal(chain, result))

    def test_reward_history_arguments_leave_recent_window_as_default(self):
        for args, first in [([], None), (["--all"], 0), (["--from-block", "42"], 42)]:
            with patch.object(sys, "argv", ["siltcli", "rewards", *args, "--to-block", "90"]):
                parsed = cli.parse_args()
                self.assertEqual((parsed.from_block, parsed.to_block), (first, 90))


if __name__ == "__main__":
    unittest.main()
