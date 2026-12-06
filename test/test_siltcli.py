"""Regression tests for named wallet custody and the operator CLI transaction boundaries."""
import argparse
from io import StringIO
import json
import os
import subprocess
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
                                      submit_only=False, mined=True, self_bond=False, unencrypted=True)
        self.args.chain.write_text('{"genesis":{"raw":{"top":{}}}}')
        self.identity = {"address": "public-ss58", "account": "ab" * 32}

    def wallet(self, _binary, command, value):
        if command == "keygen":
            Path(value).write_bytes(b"x" * 32)
        return self.identity.copy()

    def test_scp_operator_is_directed_to_the_quorum_before_accessing_wallet_keys(self):
        self.args.command = "validate"
        self.args.chain.write_text(json.dumps({"genesis": {"raw": {"top": {cli.SCP_ROSTER_STORAGE: "0x01"}}}}))
        with self.assertRaisesRegex(ValueError, "quorum-authorized SCP signer"):
            cli.start_node(self.args, self.identity)

    def test_damaged_public_record_identifies_file_and_preserves_spending_key(self):
        directory = cli.wallet_dir(self.args)
        directory.mkdir(parents=True)
        record = directory / "account.json"
        key = directory / "wallet.key"
        key.write_bytes(b"disposable test fixture")
        native = dict(self.identity, name=self.args.account, scheme=cli.SCHEME)
        malformed = (b"{", b"\xff", b"[]", b"null", json.dumps({**native, "address": 1}).encode(),
                     json.dumps({**native, "scheme": cli.BITTENSOR_SCHEME}).encode())
        with patch.object(cli, "local") as wallet:
            for data in (None, *malformed):
                with self.subTest(data=data):
                    if data is not None:
                        record.write_bytes(data)
                    with self.assertRaisesRegex(ValueError, "Restore .*account.json from this account's backup"):
                        cli.public_wallet(self.args)
                    wallet.assert_not_called()
                    self.assertEqual(key.read_bytes(), b"disposable test fixture")
            record.write_text(json.dumps(native))
            wallet.return_value = {**self.identity, "account": "cd" * 32}
            with self.assertRaisesRegex(ValueError, "does not match.*Restore"):
                cli.public_wallet(self.args)
            wallet.side_effect = ValueError("invalid checksum")
            with self.assertRaisesRegex(ValueError, "account.json.*invalid checksum.*restore"):
                cli.public_wallet(self.args)

    def test_known_classical_recipient_cannot_be_funded_under_an_alias(self):
        cold = {"scheme": "sr25519", "address": "old-silt", "account": "bb" * 32,
                "public_key": "aa" * 32, "bittensor_address": "old-bittensor"}
        directory = cli.wallet_dir(self.args, "old")
        directory.mkdir(parents=True)
        (directory / "account.json").write_text(json.dumps({"name": "old", **cold}))
        ids = {"old-silt": cold["account"], "old-bittensor": cold["public_key"],
               cold["account"]: cold["account"], "new": "cc" * 32}
        def decode(binary, command, value):
            if value == "bittensor:old-bittensor":
                return cold
            return {"address": value, "account": ids[value]}
        with patch.object(cli, "local", side_effect=decode):
            self.args.to_account = None
            for value in ("old-silt", "old-bittensor", cold["account"], "silt:old-silt", "silt:old-bittensor"):
                self.args.to = value
                with self.subTest(value=value), self.assertRaisesRegex(ValueError, "classical key"):
                    cli.transfer_recipient(self.args)
            self.args.to = "new"
            self.assertEqual(cli.transfer_recipient(self.args)["account"], ids["new"])
            self.args.to_account = "old"
            with self.assertRaisesRegex(ValueError, "classical key"):
                cli.transfer_recipient(self.args)
            self.args.to_account, self.args.to = None, "bittensor:old-bittensor"
            with self.assertRaisesRegex(ValueError, "agreed genesis"):
                cli.transfer_recipient(self.args)

    def test_legacy_enrollment_fails_before_reading_recovery_material_on_pq_chain(self):
        chain = Mock()
        chain.require_classical_network.side_effect = ValueError("use an ML-DSA-65 Silt account here")
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "local") as codec:
            for mode in ("import_bittensor", "link_bittensor"):
                with self.assertRaisesRegex(ValueError, "ML-DSA-65"):
                    cli.create_wallet(self.args, **{mode: True})
            self.assertFalse(cli.wallet_dir(self.args).parent.exists())
            codec.assert_not_called()

    def test_active_key_resolution_and_session_file_permissions(self):
        directory = cli.wallet_dir(self.args)
        keys = directory / "sessions"
        keys.mkdir(parents=True)
        owner = self.identity["account"]
        active = "09" * 32
        rotated = keys / (active + ".key")
        old = directory / "validator-session.key"
        for name in (old, rotated):
            name.write_bytes(b"x"*32)
            name.chmod(0o600)
        self.args.genesis = "01"*32
        chain = Mock()
        chain.head.return_value=(40, "02"*32)
        chain.query.return_value = {"stake":{"bonded":15,"signing_key":list(bytes.fromhex(active))}}
        def address(_bin,_cmd,key):
            return {"account": active if key == rotated else owner}
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "consensus", return_value={"pos":True}), patch.object(cli,"local",side_effect=address):
            self.assertEqual(cli.active_session_file(self.args,self.identity),rotated)
            self.args.session_key = old
            with self.assertRaisesRegex(ValueError,"differs from active"):
                cli.active_session_file(self.args,self.identity)
            self.args.session_key = rotated
            rotated.chmod(0o644)
            with self.assertRaisesRegex(ValueError,"owner-only"):
                cli.active_session_file(self.args,self.identity)
            with self.assertRaisesRegex(ValueError,"owner-only"):
                cli.session_proof(self.args,chain,self.identity,old,rotated,0)
            rotated.chmod(0o600)
            self.assertEqual(cli.active_session_file(self.args,self.identity),rotated)
        with patch.object(cli, "chain_for", side_effect=OSError):
            self.args.session_key=None
            with self.assertRaisesRegex(ValueError,"multiple validator key generations"):
                cli.active_session_file(self.args,self.identity)

    def test_default_create_requires_password_and_never_falls_back_to_raw(self):
        self.args.unencrypted = False
        with patch("sdk_wallet.wallet_password", return_value="fixture") as password, patch.object(cli, "local") as wallet:
            wallet.side_effect = ValueError("old wallet binary")
            with self.assertRaisesRegex(ValueError, "old wallet binary"):
                cli.create_wallet(self.args)
            password.assert_called_once_with(confirm=True)
            self.assertEqual([call.args[1] for call in wallet.call_args_list], ["keygen-encrypted"])
            self.assertFalse(cli.wallet_dir(self.args).exists())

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

    def test_bittensor_import_checks_address_and_never_publishes_or_passes_secrets_in_argv(self):
        from io import StringIO
        ident = dict(self.identity, scheme="sr25519", public_key="42" * 32, bittensor_address="source-ss58")
        self.args.expect_address = "wrong-ss58"
        import sdk_wallet
        def wallet(_binary, operation, value, **kwargs):
            if operation == "import-sr25519":
                self.assertEqual(kwargs["data"], {"uri": "example mnemonic", "password": "example encryption password"})
                Path(value).write_bytes(b"example encrypted file")
            else:
                self.assertEqual((operation, value), ("decode-address", "bittensor:source-ss58"))
            return ident.copy()
        with patch.object(cli, "chain_for", return_value=Mock()), patch.object(cli, "local", side_effect=wallet), patch.object(sdk_wallet, "wallet_password", return_value="example encryption password"):
            with patch.object(cli.sys, "stdin", StringIO("example mnemonic\n")), self.assertRaisesRegex(ValueError, "expected Bittensor address"):
                cli.create_wallet(self.args, import_bittensor=True)
            self.assertFalse(cli.wallet_dir(self.args).exists())
            self.args.expect_address = "source-ss58"
            with patch.object(cli.sys, "stdin", StringIO("example mnemonic\n")):
                created = cli.create_wallet(self.args, import_bittensor=True)
            self.assertEqual(cli.public_wallet(self.args), created)
            self.assertNotIn("example", (cli.wallet_dir(self.args) / "account.json").read_text())
            self.args.as_validator = True
            with self.assertRaisesRegex(ValueError, "ML-DSA"):
                cli.start_node(self.args, created)
            with self.assertRaisesRegex(ValueError, "ML-DSA"):
                cli.bond(self.args, created)

    def test_linked_hotkey_signs_exact_bytes_and_checks_the_keystore_at_unlock(self):
        import silt_bittensor_wallet as linked
        adapter = linked.BittensorSigner("31" * 32, lambda: pair)
        pair = Mock(crypto_type=1, public_key=b"1" * 32)
        pair.sign.return_value = b"s" * 64
        request = {"genesis": "11" * 32, "nonce": 3, "action": {"Transfer": {"amount": 10, "to": [1] * 32}}}
        with patch.object(linked, "local", side_effect=[{"payload": "0x0012ff"}, {"extrinsic": "0x01"}]) as wallet:
            result = adapter.wallet_command("silt-wallet", "sign", request)
            self.assertEqual(result, {"extrinsic": "0x01"})
            pair.sign.assert_called_once_with(b"\x00\x12\xff")
            wallet.assert_called_with("silt-wallet", "assemble-sr25519", data={
                **request, "public_key": "31" * 32, "signature": (b"s" * 64).hex()})
        pair.public_key = b"2" * 32
        with patch.object(linked, "local", return_value={"payload": "0x12"}), self.assertRaisesRegex(ValueError, "key has changed"):
            adapter.wallet_command("silt-wallet", "sign", request)
        self.assertEqual(pair.sign.call_count, 1)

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
        chain.prepare.return_value = {"account": owner, "block": "final", "height": 50, "spec_version": 28}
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

    def test_reward_destination_is_part_of_the_nomination_and_gated_before_signing(self):
        chain, _, _ = self.nominator_chain()
        self.args.reward_destination = "staked"
        chain.call.return_value = {"specName": "silt-pq", "specVersion": 33}
        with self.assertRaisesRegex(ValueError, "does not support choosing"):
            cli.nominate(self.args, self.identity)
        chain.send_prepared.assert_not_called()
        chain.call.return_value["specVersion"] = 34
        cli.nominate(self.args, self.identity)
        self.assertEqual(chain.send_prepared.call_args.args[1], {"Paid": {"fee": "Native", "call":
            {"Stake": {"NominateWithPayee": {"amount": self.args.amount, "targets": [[1] * 32], "destination": "Staked"}}}}})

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

    def test_unstake_requires_active_instant_exits_and_never_creates_a_legacy_queue(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "unstake"
        funds["stake"]["nomination"] = [self.args.amount, [[1]*32]]
        for version in (28, 29):
            chain.prepare.return_value["spec_version"] = version
            chain.call.return_value = "0x00"
            with self.assertRaisesRegex(ValueError, "instant SILT unstaking is not active"):
                cli.exit_stake(self.args, self.identity)
        chain.send_prepared.assert_not_called()
        chain.call.return_value = "0x01"
        funds["stake"]["unlocking"] = [[i, 1] for i in range(64)]
        self.assertTrue(cli.exit_stake(self.args, self.identity)["immediate"])
        self.assertEqual(chain.send_prepared.call_args.args[1]["Paid"]["call"]["Stake"],
                         {"UnbondNomination": {"amount": self.args.amount}})

    def test_full_self_bond_exit_is_explicit_and_partial_exit_leaves_minimum(self):
        chain, funds, _ = self.nominator_chain()
        chain.prepare.return_value["spec_version"] = 29
        chain.call.return_value = "0x01"
        self.args.command, self.args.self_bond = "unstake", True
        funds["stake"]["bonded"] = self.args.amount + 1
        with patch.object(cli, "launch_params", return_value={"minimumBondGrains": 150_000_000}):
            with self.assertRaisesRegex(ValueError, "minimum validator self-bond"):
                cli.exit_stake(self.args, self.identity)
            chain.send_prepared.assert_not_called()
            funds["stake"]["bonded"] = self.args.amount
            result = cli.exit_stake(self.args, self.identity)
        self.assertTrue(result["immediate"] and result["self_bond"])
        self.assertEqual(chain.send_prepared.call_args.args[1]["Paid"]["call"]["Stake"],
                         {"UnbondSelf": {"amount": self.args.amount}})

    def test_unbond_receipt_uses_activation_in_execution_parent(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "unbond"
        funds["stake"]["nomination"] = [self.args.amount, [[1]*32]]
        # Preview at 50 under v28. Activated during 51. Included at 52.
        chain.call.side_effect = [{"parentHash": "parent"}, {"specVersion": 29}, "0x01"]
        self.assertTrue(cli.exit_stake(self.args, self.identity)["immediate"])
        self.assertEqual(chain.call.call_args.args, ("state_call", "SiltStakeExitApi_active", "0x", "parent"))

    def test_only_activated_native_unstake_uses_provisional_mining_tip(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "unstake"
        funds["stake"]["nomination"] = [self.args.amount, [[1]*32]]
        with patch.object(cli, "consensus", return_value={"pos": False}):
            with self.assertRaisesRegex(ValueError, "first finalized NPoS block"):
                cli.exit_stake(self.args, self.identity)
            chain.send_prepared.assert_not_called()
            chain.prepare.return_value["spec_version"] = 29
            chain.call.return_value = "0x01"
            chain.send_prepared.return_value["finalized"] = False
            result = cli.exit_stake(self.args, self.identity)
        self.assertEqual(result["state"], "mined")
        self.assertTrue(result["immediate"])
        self.assertFalse(chain.prepare.call_args.kwargs["finalized"])
        self.assertFalse(chain.send_prepared.call_args.args[3])

    def test_activated_withdraw_recovers_legacy_queue_before_its_old_maturity(self):
        chain, funds, _ = self.nominator_chain()
        self.args.command = "withdraw"
        chain.prepare.return_value["spec_version"] = 29
        chain.call.side_effect = ["0x01", None]  # Parent balances may have been pruned.
        funds["stake"].update(unlocking=[[100, 5]], active_exposure=50)
        self.assertEqual(cli.exit_stake(self.args, self.identity)["state"], "finalized")
        self.assertEqual(chain.send_prepared.call_args.args[1]["Paid"]["call"]["Stake"], "Withdraw")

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

    def test_grouped_staking_commands_dispatch_to_the_existing_wallet_operations(self):
        for grouped, original in ((["add", "0.05", "VALIDATOR"], ["nominate", "0.05", "VALIDATOR"]),
                                  (["remove", "0.05"], ["unbond", "0.05"]),
                                  (["remove", "0.05", "--self-bond"], ["unbond", "0.05", "--self-bond"]),
                                  (["rewards", "--to-block", "50"], ["rewards", "--to-block", "50"]),
                                  (["withdraw"], ["withdraw"])):
            with self.subTest(grouped=grouped):
                def parsed(words):
                    with patch.object(sys, "argv", ["siltcli", "--account", "backer", *words, "--json"]):
                        args = vars(cli.parse_args())
                    for field in ("stake_action", "dry_run", "yes"):
                        args.pop(field, None)
                    if args.get("address") is None:
                        args.pop("address", None)
                    return args
                with patch.dict(os.environ, {"SILT_RPC": "http://fixture", "SILT_GENESIS": "fixture"}):
                    self.assertEqual(parsed(["stake", *grouped]), parsed(original))

    def test_stake_list_accepts_public_coldkeys_and_all_local_wallets(self):
        for option in ("--address", "--coldkey"):
            args = cli.parse_args(["stake", "list", option, "PUBLIC"])
            self.assertEqual((args.command, args.stake_action, args.address), ("stake", "list", "PUBLIC"))
            self.assertFalse(args.all_wallets or args.dust)
        args = cli.parse_args(["stake", "list", "-a", "--dust"])
        self.assertTrue(args.all_wallets and args.dust)
        args.address = "PUBLIC"
        with self.assertRaisesRegex(ValueError, "one coldkey or --all"):
            cli.stake_list_wallets(args)

    def test_subnet_unstake_alias_redeems_alpha_without_a_sale(self):
        with patch.object(sys, "argv", ["siltcli", "subnet", "unstake", "STOCK", "VALIDATOR", "all"]):
            args = cli.parse_args()
        self.assertEqual(args.op, "withdraw")
        self.assertIsNone(args.amount)
        self.assertIsNone(args.fee_book)

    def test_transfer_requires_one_destination_and_a_positive_exact_amount(self):
        for options in (["0.1"], ["0.1", "--to", "address", "--to-account", "holder"],
                        ["1", "alice", "--dest", "bob"], ["1", "alice", "--amount", "2"],
                        ["0.0000000001", "--to", "address"], ["0", "--to-account", "holder"],
                        ["0.1", "--to-account", "../holder"]):
            with self.subTest(options=options), patch.object(sys, "stderr"), \
                    patch.object(sys, "argv", ["siltcli", "transfer", *options]):
                with self.assertRaises(SystemExit) as error:
                    cli.parse_args()
                self.assertEqual(error.exception.code, 2)
        for flag in ("--to", "--to-account"):
            with self.subTest(flag=flag), patch.object(sys, "argv", ["siltcli", "transfer", "0.000000001", flag, "holder"]):
                self.assertEqual(cli.parse_args().amount, 1)

    def test_transfer_checks_whole_debit_and_signs_for_the_selected_wallet(self):
        chain, funds, _ = self.nominator_chain()
        self.args.to, self.args.to_account = None, "holder"
        receiver = {"address": "public-holder", "account": "cd" * 32}
        directory = self.args.home / "accounts" / "holder"
        directory.mkdir(parents=True)
        (directory / "account.json").write_text(json.dumps({**receiver, "scheme": cli.SCHEME, "name": "holder"}))
        with patch.object(cli, "local", return_value=receiver):
            funds["free"] = self.args.amount + 999_999
            with self.assertRaises(ValueError):
                cli.transfer(self.args, self.identity)
            chain.send_prepared.assert_not_called()
            funds["free"] += 1
            result = cli.transfer(self.args, self.identity)
        self.assertEqual(chain.send_prepared.call_args.args[1],
                         {"Transfer": {"to": [0xcd] * 32, "amount": self.args.amount}})
        self.assertEqual((result["state"], result["fee_grains"]), ("finalized", 1_000_000))

    def test_wallet_transfer_preview_and_decline_never_open_the_signer(self):
        chain, _, _ = self.nominator_chain()
        chain.genesis = cli.MAINNET_GENESIS
        self.args.to, self.args.to_account = "public-holder", None
        self.args.wallet_action, self.args.dry_run, self.args.yes, self.args.json = "transfer", True, False, False
        recipient = {"address": "public-holder", "account": "cd" * 32}
        with patch.object(cli, "transfer_recipient", return_value=recipient), patch.object(cli, "signing_key") as key:
            quote = cli.transfer(self.args, self.identity)
            self.assertEqual((quote["state"], quote["total_grains"]), ("preview", 51_000_000))
            self.args.dry_run = False
            for answer in ("", "no\n"):
                terminal = StringIO(answer)
                terminal.isatty = lambda: True
                with patch.object(cli.sys, "stdin", terminal), patch.object(cli.sys, "stderr", StringIO()) as screen:
                    self.assertEqual(cli.transfer(self.args, self.identity)["state"], "cancelled")
                    self.assertIn("Send this transfer? [y/N]", screen.getvalue())
            key.assert_not_called()
            chain.send_prepared.assert_not_called()
            terminal = StringIO("yes\n")
            terminal.isatty = lambda: True
            with patch.object(cli.sys, "stdin", terminal), patch.object(cli.sys, "stderr", StringIO()):
                self.assertEqual(cli.transfer(self.args, self.identity)["state"], "finalized")
            key.assert_called_once()
            chain.send_prepared.assert_called_once()

    def test_wallet_transfer_pins_mainnet_by_default_and_preserves_custom_chain_selection(self):
        words = ["wallet", "transfer", "--dest", "holder", "--amount", "1", "-w", "miner"]
        with patch.dict(os.environ, {}, clear=True):
            args = cli.parse_args(words)
            self.assertEqual((args.command, args.account, args.amount), ("transfer", "miner", cli.UNIT))
            self.assertEqual((args.rpc, args.genesis), (cli.MAINNET_RPC, cli.MAINNET_GENESIS))
            args = cli.parse_args([*words, "--rpc", "http://local"])
            self.assertEqual((args.rpc, args.genesis), ("http://local", None))
            self.assertIsNone(cli.parse_args(["transfer", "1", "--to", "holder"]).genesis)
            args = cli.parse_args(words, defaults=dict(home=self.args.home, rpc=None, genesis=None))
            self.assertIsNone(args.rpc)
            self.assertIsNone(args.genesis)
        with patch.dict(os.environ, {"SILT_RPC": cli.MAINNET_RPC, "SILT_GENESIS": cli.MAINNET_GENESIS}):
            args = cli.parse_args([*words, "-n", "local"])
            self.assertEqual((args.rpc, args.genesis), ("http://127.0.0.1:9944", None))

    def test_interactive_transfer_resolves_the_recipient_and_reviews_before_unlock(self):
        chain, funds, _ = self.nominator_chain()
        chain.genesis = cli.MAINNET_GENESIS
        funds["free"] = 2 * cli.UNIT
        address = "5" * 48
        recipient = dict(account="cd" * 32, address=address)
        for name, record in (("operator", self.identity), ("receiver", recipient)):
            directory = cli.wallet_dir(self.args, name)
            directory.mkdir(parents=True)
            (directory / "account.json").write_text(json.dumps(dict(record, name=name, scheme=cli.SCHEME)))
        env = dict(SILTCLI_HOME=str(self.args.home), SILTCLI_CONFIG=str(self.args.home / "config.json"),
                   SILT_RPC="http://localhost", SILT_GENESIS=cli.MAINNET_GENESIS)
        decoder = {address: recipient, self.identity["address"]: self.identity}
        for words, answers in ((["transfer"], ["unknown", "receiver", "0", "1"]),
                               (["transfer", "1"], ["friend"]), (["wallet", "transfer"], [address, "1"]),
                               (["transfer", "1", "friend"], []),
                               (["transfer", "--to-account", "receiver"], ["1"])):
            terminal = StringIO("\n".join([*answers, "", "", ""]))
            terminal.isatty = lambda: True
            with self.subTest(words=words), patch.dict(os.environ, env, clear=True), \
                    patch.object(sys, "argv", ["siltcli", *words]), patch.object(sys, "stdin", terminal), \
                    patch.object(sys, "stderr", StringIO()) as screen, patch.object(sys, "stdout", StringIO()) as output, \
                    patch.object(cli, "local", side_effect=lambda _, op, value: decoder[value]), \
                    patch.object(cli, "read_addresses", return_value={"friend": address}):
                cli.main()
                dialogue = screen.getvalue()
                self.assertIn(address, dialogue)
                self.assertIn("1.001 SILT", dialogue)
                self.assertIn("Available wallets: operator, receiver", dialogue)
                self.assertNotIn("--to", dialogue)
                self.assertEqual(dialogue.count("Amount (SILT)"), answers.count("1") + answers.count("0"))
                if "unknown" in answers:
                    self.assertIn("No wallet or saved address named unknown", dialogue)
                    self.assertIn("greater than zero", dialogue)
                self.assertEqual(output.getvalue().strip(), "Transaction cancelled.")
        cli.signing_key.assert_not_called()
        chain.send_prepared.assert_not_called()


class GuidedArguments(unittest.TestCase):
    def test_bare_command_parser_paths_can_collect_required_inputs(self):
        from silt_cli_guide import ask_argument, collect_arguments

        class Captured(Exception):
            pass

        leaves = []

        def capture(parser, *_args):
            nonlocal root
            root = parser

            def visit(p, path):
                children = next((a.choices for a in p._actions if isinstance(a, argparse._SubParsersAction)), {})
                if children:
                    for name, child in children.items():
                        visit(child, (*path, name))
                else:
                    leaves.append(path)

            visit(parser, ())
            raise Captured

        root = None
        with patch.object(argparse.ArgumentParser, "parse_args", capture), self.assertRaises(Captured):
            cli.parse_args([])
        self.assertGreater(len(leaves), 140)
        fixtures = {"split": "50,50", "scores": "0=1", "file": "folder with spaces/example.json",
                    "destination": "free", "ticker": "TEST", "request": "examples/proposal.json",
                    "family": "TEST 5validator", "value": "1"}

        def fill(action, nargs):
            if action.choices is not None:
                raw = str(next(iter(action.choices)))
            elif action.type in (int, cli.amount_grains) or action.dest in ("amount", "percent", "max_price", "min_price"):
                raw = "1"
            elif action.dest in fixtures:
                raw = fixtures[action.dest]
            elif action.type is Path:
                raw = "folder with spaces/file.json"
            else:
                raw = "example"
            with patch("silt_cli_guide.prompt", side_effect=lambda _label, validate: validate(raw)):
                return ask_argument(action, nargs)

        for path in leaves:
            with self.subTest(path=path), patch("silt_cli_guide.interactive", return_value=True), \
                    patch.object(cli, "interactive", return_value=True), \
                    patch("silt_cli_guide.ask_argument", side_effect=fill), \
                    patch("silt_cli_guide.prompt", side_effect=lambda _label, validate: validate("1")), \
                    patch.object(sys, "stderr", StringIO()):
                words = collect_arguments(root, path, cli.guided_requirements)
                # Transfers resolve names and collect the amount in the wallet flow after parsing.
                parsed = cli.parse_args(words, guide=path == ("transfer",))
                self.assertIsInstance(parsed, argparse.Namespace)

    def test_subnet_guidance_precedes_interactive_inputs(self):
        chain = Mock(genesis=cli.MAINNET_GENESIS)
        chain.head.return_value = (0, cli.MAINNET_GENESIS)
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "ensure_mainnet_tls"), \
                patch("sys.stdin.isatty", return_value=True), patch("silt_cli_guide.prompt") as ask:
            with self.assertRaisesRegex(ValueError, "first finalized staking block"):
                cli.parse_args(["--network", "mainnet", "subnet", "buy-stake"], guide=True, check_availability=True)
            ask.assert_not_called()

    def test_subnet_availability_follows_chain_identity_and_finalized_state(self):
        chain = Mock(genesis="local")
        with patch.object(cli, "chain_for", return_value=chain), patch.object(cli, "consensus") as consensus:
            cli.check_action_network(argparse.Namespace(), "subnet")
            chain.head.assert_not_called()
            chain.genesis = cli.MAINNET_GENESIS
            chain.head.return_value = (400001, "finalized")
            consensus.return_value = {"pos": True}
            cli.check_action_network(argparse.Namespace(), "subnet")
            consensus.assert_called_once_with(chain, "finalized")


    def test_subnet_prompts_accept_the_value_directly_and_keep_explicit_fields(self):
        for words, replies, asset, netuid in (
                (["subnet", "stake"], "0\n7\noperator\n1\n", None, 7),
                (["subnet", "stake"], "vec\noperator\n1\n", list(b"VEC"), None),
                (["subnet", "stake"], "-12345678901\noperator\n1\n", list(b"-12345678901"), None),
                (["subnet", "stake", "--netuid", "7", "operator"], "1\n", None, 7),
                (["subnet", "stake", "--netuid", "7", "operator", "1"], "", None, 7)):
            terminal = StringIO(replies)
            terminal.isatty = lambda: True
            with self.subTest(words=words, replies=replies), patch.object(sys, "stdin", terminal), \
                    patch.object(sys, "stderr", StringIO()) as screen:
                args = cli.parse_args(words, guide=True)
                self.assertEqual((args.netuid, args.ticker, args.validator, args.amount),
                                 (netuid, asset, "operator", cli.UNIT))
                self.assertEqual("Subnet (ID or ticker)" in screen.getvalue(), "--netuid" not in words)
                self.assertNotIn("Choose 1.", screen.getvalue())

    def test_guided_prompt_preserves_spaces_and_separates_native_node_arguments(self):
        from silt_cli_guide import collect_arguments
        parser = argparse.ArgumentParser()
        parser.add_argument("--input", required=True)
        parser.add_argument("native", nargs=argparse.REMAINDER)
        with patch("silt_cli_guide.interactive", return_value=True), \
                patch("silt_cli_guide.prompt", side_effect=lambda _label, validate: validate("folder with spaces")):
            words = collect_arguments(parser, ["--", "--rpc-port", "9947"])
        args = parser.parse_args(words)
        self.assertEqual(args.input, "folder with spaces")
        self.assertEqual(args.native, ["--", "--rpc-port", "9947"])


class CommandNavigation(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.cwd = Path(temp.name)
        self.home = self.cwd / "wallets"
        self.env = {**os.environ, "SILTCLI_HOME": str(self.home), "SILT_ACCOUNT": "learner"}
        self.env.pop("SILT_WALLET_DISPLAY_HOME", None)
        self.entry = CLIENTS.parents[1] / "siltcli"

    def launch(self, *args, **env):
        return subprocess.run([self.entry, *args], cwd=self.cwd, env={**self.env, **env},
                              capture_output=True, text=True, timeout=10)

    def test_config_round_trip_and_precedence_in_an_isolated_directory(self):
        settings = {"SILTCLI_CONFIG": str(self.cwd / "cli" / "config.json")}
        self.assertEqual(json.loads(self.launch("config", "get", "--json", **settings).stdout), {})
        saved = self.launch("config", "set", "wallet", "saved", "--json", **settings)
        self.assertEqual(json.loads(saved.stdout), {"wallet": "saved"})
        self.assertEqual((self.cwd / "cli" / "config.json").stat().st_mode & 0o077, 0)
        saved = self.launch("config", "set", "network", "mainnet", "--json", **settings)
        self.assertEqual(saved.returncode, 0, saved.stderr)
        with patch.dict(os.environ, settings, clear=True):
            args = cli.parse_args(["stake", "list"])
            self.assertEqual((args.account, args.rpc, args.genesis), ("saved", cli.MAINNET_RPC, cli.MAINNET_GENESIS))
            args = cli.parse_args(["wallet", "balance", "--wallet", "explicit", "--network", "local"])
            self.assertEqual((args.account, args.genesis), ("explicit", None))
            with patch.dict(os.environ, {"SILT_ACCOUNT": "env", "SILT_RPC": "http://operator"}):
                args = cli.parse_args(["wallet", "balance"])
                self.assertEqual((args.account, args.rpc, args.genesis), ("env", "http://operator", None))
        self.assertEqual(json.loads(self.launch("config", "unset", "wallet", "--json", **settings).stdout),
                         {"network": "mainnet"})

    def test_missing_guided_payment_flags_explain_how_to_run_without_a_terminal(self):
        result = self.launch("wallet", "transfer", "--json")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn("provide --dest and --amount or run in a terminal", result.stderr)

    def test_wallet_overview_is_read_only_and_machine_readable(self):
        settings = {"SILT_WALLET_BIN": "no-such-helper", "SILT_RPC": "offline"}
        result = self.launch("wallet", **settings)
        self.assertEqual((result.returncode, result.stderr), (0, ""))
        for value in (str(self.home), "learner", "No local wallets.", "siltcli wallet create", "siltcli wallet --help"):
            self.assertIn(value, result.stdout)
        for words in (["wallet", "--json"], ["--json", "wallet", "list"], ["wallet", "--json", "list"]):
            result = self.launch(*words, **settings)
            self.assertEqual((result.returncode, json.loads(result.stdout)), (0, []))
        self.assertFalse(self.home.exists())

    def test_groups_show_help_offline_and_invalid_actions_still_fail(self):
        for group, action in (([], "wallet"), (["market"], "book"), (["subnet"], "metagraph"),
                              (["subnets"], "metagraph"), (["legacy-wallet"], "import-bittensor")):
            with self.subTest(group=group):
                result = self.launch(*group, SILT_RPC="offline")
                self.assertEqual((result.returncode, result.stderr), (0, ""))
                self.assertIn(action, result.stdout)
        for words in (["wallet", "typo"], ["market", "book"], ["transfer", "1"], ["wallet", "create", "--account", "../bad"]):
            with self.subTest(words=words):
                self.assertEqual(self.launch(*words).returncode, 2)
        self.assertFalse(self.home.exists())

    def test_home_lists_every_command_once_with_its_task_group(self):
        home = self.launch()
        self.assertEqual((home.returncode, home.stderr), (0, ""))
        self.assertEqual(home.stdout, self.launch("--help").stdout)
        self.assertNotIn("\033[", home.stdout)
        self.assertNotIn("Other commands", home.stdout)
        for heading, names in (*cli.HomeParser.categories, ("Practice networks", ("localnet", "testnet"))):
            section = home.stdout.split(heading + ":\n", 1)[1].split("\n\n", 1)[0]
            rows = [line.split()[0] for line in section.splitlines() if line.startswith("  ") and line[2] != " "]
            self.assertEqual(tuple(rows), names)
            for name in names:
                self.assertEqual(len([row for row in home.stdout.splitlines() if row.startswith(f"  {name} ")]), 1)
        for item in ("subnet (subnets)", "sudo (hparams)", "--home", "--json", "--wallet-bin"):
            self.assertIn(item, home.stdout)
        with patch.object(sys, "stdout", StringIO()) as standalone, self.assertRaises(SystemExit):
            cli.parse_args([])
        self.assertNotIn("Practice networks", standalone.getvalue())

    def test_global_options_work_across_nested_groups_and_preserve_node_arguments(self):
        parsed = cli.parse_args(["--home", "/first", "stake", "--rpc", "http://node", "rewards",
                                 "--home", "/second", "--account", "reader", "--json"])
        self.assertEqual((parsed.command, parsed.home, parsed.account, parsed.rpc, parsed.json),
                         ("rewards", Path("/second"), "reader", "http://node", True))
        parsed = cli.parse_args(["--json", "subnets", "--account", "miner", "prepare-reveal",
                                 "--scores-file", "scores", "--output", "reveal"])
        self.assertEqual((parsed.command, parsed.op, parsed.account, parsed.json), ("subnet", "prepare-reveal", "miner", True))
        parsed = cli.parse_args(["mine", "--chain", "chain", "--base-path", "node", "--", "--rpc-port", "1234", "--name", "test"])
        self.assertEqual(parsed.node_args, ["--", "--rpc-port", "1234", "--name", "test"])

    def test_checkout_uses_wallet_helper_on_path_before_its_cache(self):
        record = self.home / "accounts" / "learner" / "account.json"
        record.parent.mkdir(parents=True)
        identity = {"account": "ab" * 32, "address": "test-address"}
        record.write_text(json.dumps(dict(identity, scheme=cli.SCHEME, name="learner")))
        helper = self.cwd / "silt-wallet"
        helper.write_text("#!/bin/sh\necho '" + json.dumps(identity) + "'\n")
        helper.chmod(0o700)
        self.env.pop("SILT_WALLET_BIN", None)
        result = self.launch("wallet", PATH=str(self.cwd) + os.pathsep + os.defpath)
        self.assertEqual((result.returncode, result.stderr), (0, ""))
        self.assertIn("learner  test-address", result.stdout)
        self.assertIn("siltcli wallet show", result.stdout)


if __name__ == "__main__":
    unittest.main()
