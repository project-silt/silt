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


if __name__ == "__main__":
    unittest.main()
