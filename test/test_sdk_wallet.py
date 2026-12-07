"""Charged base calls and paid calls both require an actual successful receipt."""

import hashlib
import io
import json
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import sdk_wallet


class WalletInputTests(unittest.TestCase):
    def test_password_pipe_leaves_next_unlock_for_its_consumer(self):
        read_fd, write_fd = os.pipe()
        self.addCleanup(os.close, read_fd)
        with os.fdopen(write_fd, "wb") as pipe:
            pipe.write("first🔑\r\nnext\n".encode("utf-8"))
        with patch.dict(os.environ, SILT_WALLET_PASSWORD_FD=str(read_fd)):
            self.assertEqual(sdk_wallet.wallet_password(confirm=True), "first🔑")
            self.assertEqual(sdk_wallet.wallet_password(), "next")
            with self.assertRaisesRegex(ValueError, "expected a wallet password"):
                sdk_wallet.wallet_password()

    @patch("sdk_wallet.subprocess.run")
    def test_old_helper_reports_missing_encryption_support_without_retrying(self, run):
        run.return_value = Mock(returncode=1, stderr="use keygen FILE, address FILE or sign FILE")
        for operation in ("keygen-encrypted", "protect-legacy", "verify-backup"):
            with self.subTest(operation=operation):
                with self.assertRaisesRegex(ValueError, f"does not support {operation}.*--wallet-bin"):
                    sdk_wallet.local("old-wallet", operation, "fixture", data={"password": "fixture"})
                run.assert_called_once()
                self.assertEqual(run.call_args.args[0], ["old-wallet", operation, "fixture"])
                run.reset_mock()
        run.return_value = Mock(returncode=1, stderr="incorrect wallet password or damaged key file")
        with self.assertRaisesRegex(ValueError, "incorrect wallet password"):
            sdk_wallet.local("wallet", "verify-backup", "fixture")


class RpcResponseTests(unittest.TestCase):
    def test_read_retries_once_but_submissions_are_never_replayed(self):
        reply = io.BytesIO(b'{"jsonrpc":"2.0","id":1,"result":"head"}')
        with patch("sdk_wallet.urlopen", side_effect=[TimeoutError("timeout"), reply]) as connect:
            self.assertEqual(sdk_wallet.rpc("http://localhost", "chain_getFinalizedHead", []), "head")
            self.assertEqual(connect.call_count, 2)
        with patch("sdk_wallet.urlopen", side_effect=ConnectionResetError("closed")) as connect:
            with self.assertRaisesRegex(sdk_wallet.RpcReplyLost, "author_submitExtrinsic"):
                sdk_wallet.rpc("http://localhost", "author_submitExtrinsic", ["0x01"])
            connect.assert_called_once()

    def test_lost_submission_reply_waits_for_the_original_hash(self):
        chain = Mock()
        account = bytes(32)
        signed = dict(account=account.hex(), nonce=9, tx_id="fixture", extrinsic_hash="known-hash")
        preview = dict(account=list(account), nonce=9, height=20, block="parent", action={"Paid": {}})
        chain.submit.side_effect = sdk_wallet.RpcReplyLost("submission status unknown for known-hash")
        chain.wait.return_value = dict(receipt={"error":None, "account":list(account), "nonce":9},
                                       height=21, block="accepted")
        result = sdk_wallet.Chain.submit_prepared(chain, signed, preview)
        self.assertEqual(result["height"], 21)
        chain.submit.assert_called_once_with(signed)
        chain.wait.assert_called_once_with(signed, 20, True, "parent")
        with self.assertRaisesRegex(sdk_wallet.RpcReplyLost, "known-hash"):
            sdk_wallet.Chain.submit_prepared(chain, signed, preview, wait_for_receipt=False)
        self.assertEqual(chain.wait.call_count, 1)

    def test_python39_socket_timeout_is_retried_only_for_reads(self):
        import socket
        for error in (socket.timeout("timed out"), sdk_wallet.URLError(socket.timeout("timed out"))):
            with self.subTest(error=type(error).__name__):
                reply = io.BytesIO(b'{"jsonrpc":"2.0","id":1,"result":"practice"}')
                with patch("sdk_wallet.urlopen", side_effect=[error, reply]) as connect:
                    self.assertEqual(sdk_wallet.rpc("http://localhost", "system_chain", []), "practice")
                    self.assertEqual(connect.call_count, 2)
                with patch("sdk_wallet.urlopen", side_effect=error) as connect:
                    with self.assertRaises(sdk_wallet.RpcReplyLost):
                        sdk_wallet.rpc("http://localhost", "author_submitExtrinsic", ["0x01"])
                    connect.assert_called_once()

    def rpc(self, response):
        with patch("sdk_wallet.urlopen", return_value=io.BytesIO(json.dumps(response).encode())):
            return sdk_wallet.rpc("http://localhost", "read", [])

    def test_valid_null_result_and_server_error(self):
        self.assertIsNone(self.rpc({"jsonrpc": "2.0", "id": 1, "result": None}))
        with self.assertRaisesRegex(ValueError, "read.*unavailable"):
            self.rpc({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "unavailable"}})

    def test_endpoint_requires_http_and_a_host(self):
        with patch("sdk_wallet.urlopen") as connect:
            for endpoint in ("localhost:9944", "ws://localhost:9944", "file:///tmp/node", "https:///rpc"):
                with self.subTest(endpoint=endpoint), self.assertRaisesRegex(ValueError, "https://.*--rpc"):
                    sdk_wallet.rpc(endpoint, "read", [])
            connect.assert_not_called()

    def test_http_and_non_json_responses_identify_the_endpoint_problem(self):
        with patch("sdk_wallet.urlopen", side_effect=sdk_wallet.HTTPError("http://localhost", 403, "Forbidden", {}, None)):
            with self.assertRaisesRegex(OSError, "HTTP 403 for read"):
                sdk_wallet.rpc("http://localhost", "read", [])
        for raw in (b"<html>Explorer</html>", b"", b"\xff"):
            with patch("sdk_wallet.urlopen", return_value=io.BytesIO(raw)):
                with self.assertRaisesRegex(ValueError, "invalid JSON for read"):
                    sdk_wallet.rpc("http://localhost", "read", [])

    def test_public_rpc_requires_tls_and_an_independent_pin(self):
        with patch("sdk_wallet.urlopen") as local, patch.dict(sdk_wallet.os.environ, {}, clear=True):
            for url, reason in (("http://node.example/", "pinned https"), ("https://node.example/", "SILT_RPC_CERT")):
                with self.assertRaisesRegex(ValueError, reason):
                    sdk_wallet.rpc(url, "system_chain", [])
            local.assert_not_called()

    def test_private_tls_preserves_the_selected_port_and_fails_closed(self):
        urls = ("https://127.0.0.1:21945/", "https://observer.silt-private.test:21945/")
        with patch("sdk_wallet.urlopen") as plain, patch("sdk_wallet._public_rpc") as tls:
            for endpoint in urls:
                with self.subTest(endpoint=endpoint):
                    tls.return_value = b'{"jsonrpc":"2.0","id":1,"result":"private"}'
                    self.assertEqual(sdk_wallet.rpc(endpoint, "system_chain", []), "private")
                    self.assertEqual(tls.call_args.args[0], endpoint)
            tls.side_effect = sdk_wallet.RpcReplyLost("invalid certificate")
            with self.assertRaisesRegex(sdk_wallet.RpcReplyLost, "invalid certificate"):
                sdk_wallet.rpc(urls[0], "author_submitExtrinsic", ["0x01"])
            with self.assertRaisesRegex(ValueError, "port 443"):
                sdk_wallet.rpc("https://unrelated.example:21945/", "system_chain", [])
            plain.assert_not_called()

    def test_public_submission_uses_only_the_packaged_transport_once(self):
        env = {"SILT_RPC_CERT": "/release/rpc.pem", "SILT_PQ_RPC_BIN": "/bin/silt-pq-rpc"}
        failed = sdk_wallet.subprocess.CompletedProcess([], 1, b"", b"certificate mismatch")
        with patch.dict(sdk_wallet.os.environ, env), patch("sdk_wallet.urlopen") as local, \
                patch("sdk_wallet.subprocess.run", return_value=failed) as helper:
            with self.assertRaisesRegex(sdk_wallet.RpcReplyLost, "certificate mismatch"):
                sdk_wallet.rpc("https://node.example", "author_submitExtrinsic", ["0x01"])
            self.assertEqual(helper.call_args.args[0], [env["SILT_PQ_RPC_BIN"], "--endpoint", "https://node.example/",
                                                       "--certificate", env["SILT_RPC_CERT"]])
            helper.assert_called_once()
            local.assert_not_called()

    def test_malformed_reply_fails_with_a_client_error(self):
        base = {"jsonrpc": "2.0", "id": 1}
        for reply in ([], base, {**base, "error": {}, "result": None}, {**base, "id": True, "result": 0}):
            with self.subTest(reply=reply), self.assertRaisesRegex(ValueError, "RPC response"):
                self.rpc(reply)


class LegacyStakeDestinationTests(unittest.TestCase):
    def test_current_hotkey_checks_the_ledger_at_the_stable_operator(self):
        chain = Mock()
        asset, operator, hot = list(b"ABC"), [3] * 32, [7] * 32
        chain.query.return_value = [{"uid": 1, "hotkey": hot, "account": operator}]
        chain.call.return_value = None
        with self.assertRaisesRegex(ValueError, "publishing its subnet commission"):
            sdk_wallet.check_legacy_stake_destination(chain, asset, hot, "snapshot")
        method, storage_key, at = chain.call.call_args.args
        self.assertEqual((method, at), ("state_getStorageHash", "snapshot"))
        self.assertTrue(storage_key.endswith(bytes(operator).hex()))
        self.assertIn("0c414243", storage_key)
        chain.call.return_value = "0x" + "11" * 32
        sdk_wallet.check_legacy_stake_destination(chain, asset, operator, "snapshot")
        self.assertEqual(chain.call.call_args.args[1], storage_key)
        chain.query.return_value = []
        chain.call.reset_mock()
        sdk_wallet.check_legacy_stake_destination(chain, asset, hot, "snapshot")
        chain.call.assert_not_called()


class ServiceTests(unittest.TestCase):
    buyer = [1] * 32
    provider = [2] * 32
    invoice_asset = list(b"SCI")
    fee_asset = list(b"VEC")
    fee_grains = 1_000_000
    offer_id = [3] * 32

    def setUp(self):
        self.chain = object.__new__(sdk_wallet.Chain)
        self.chain.wallet = "wallet"
        self.chain.head = Mock(return_value=(9, "snapshot"))
        self.chain.call = Mock(return_value={"specName": "silt-sdk", "specVersion": 20, "transactionVersion": 1})
        self.chain.query = self.query
        self.chain.submit = Mock()
        self.signer = self.buyer
        self.holdings = {b"SCI": 1, b"VEC": self.fee_grains}
        self.free = 0
        self.offer = {"asset": self.invoice_asset, "price": 1, "provider": self.provider,
                      "sponsorship": 2 * self.fee_grains}
        self.buy = {"offer": self.offer_id, "request": [4] * 48, "max_price": 1, "valid_until": 10}
        self.order_id = [5] * 32
        self.purchase = {"provider": self.provider, "buyer": self.buyer, "deadline": 10,
                         "refund_fee": self.fee_grains}
        signer = patch("sdk_wallet.local", side_effect=self.local)
        signer.start()
        self.addCleanup(signer.stop)

    def local(self, wallet, command, *args, **kwargs):
        if command == "address":
            self.assertEqual(args[0], "buyer.key" if self.signer == self.buyer else "provider.key")
            return {"account": bytes(self.signer).hex()}
        if command == "hash-call":
            self.assertEqual(kwargs["data"], {"Service": {"Buy": self.buy}})
            return "ab" * 32
        self.fail(f"unexpected local wallet command {command}")

    def query(self, query, block):
        self.assertEqual(block, "snapshot")
        if query == "Supply":
            return {"fee": self.fee_grains}
        name, args = next(iter(query.items()))
        if name == "Account":
            self.assertEqual(args["account"], self.signer)
            return {"free": self.free, "nonce": 7}
        if name == "Offer":
            self.assertEqual(args["id"], self.offer_id)
            return self.offer
        if name == "Purchase":
            self.assertEqual(args["id"], self.order_id)
            return self.purchase
        if name == "Holding":
            self.assertEqual(args["account"], self.buyer)
            return {"balance": self.holdings[bytes(args["asset"])]}
        if name == "FeeQuote":
            self.assertEqual(args["payer"], self.buyer)
            return {"tokens_sold": self.fee_grains, "native_change": 0}
        if name == "Grant":
            self.assertEqual(args, {"sponsor": self.provider, "worker": self.buyer, "nonce": 7})
            return [[171] * 32, 10]
        self.fail(f"unexpected holder query {name}")

    def book(self, asset):
        return {"Book": {"asset": asset, "min_price": 1, "max_tokens": self.fee_grains,
                         "max_change": 0, "valid_until": 10}}

    def action(self, fee):
        return {"Paid": {"fee": fee, "call": {"Service": {"Buy": self.buy}}}}

    def assert_rejected(self, action, reason):
        key = "buyer.key" if self.signer == self.buyer else "provider.key"
        with self.assertRaisesRegex(ValueError, reason):
            self.chain.send(key, action)
        self.chain.submit.assert_not_called()

    def test_invoice_and_book_fee_share_the_last_grain(self):
        action = self.action(self.book(self.invoice_asset))
        self.holdings[b"SCI"] = self.fee_grains
        self.assert_rejected(action, "insufficient subnet grains")
        self.holdings[b"SCI"] += 1
        quote = self.chain.prepare("buyer.key", action, finalized=False)
        self.chain.head.assert_called_with(False)
        self.assertEqual(quote["invoice"]["grains"], 1)
        self.assertEqual(quote["fee_quote"]["tokens_sold"], self.fee_grains)

    def test_other_fee_sources_leave_exact_invoice_balance_spendable(self):
        for fee in (self.book(self.fee_asset), "Native", {"Grant": {"sponsor": self.provider}}, "Service"):
            with self.subTest(fee=fee):
                self.free = self.fee_grains if fee == "Native" else 0
                action = self.action(fee)
                self.holdings[b"SCI"] = 0
                self.assert_rejected(action, "insufficient subnet grains")
                self.holdings[b"SCI"] = 1
                self.assertEqual(self.chain.prepare("buyer.key", action)["invoice"]["grains"], 1)

    def test_provider_and_offer_limits_are_checked_before_signing(self):
        action = self.action("Service")
        self.offer["provider"] = self.buyer
        self.assert_rejected(action, "buyer must differ")
        self.offer["provider"] = self.provider
        self.offer["sponsorship"] -= 1
        self.assert_rejected(action, "insufficient service sponsorship")
        self.offer["sponsorship"] += 1
        self.buy["valid_until"] = 9
        self.assert_rejected(action, "expired or repriced offer")

    def test_delivery_checks_provider_and_last_eligible_block(self):
        action = {"Paid": {"fee": "Native", "call": {"Service": {"Deliver": {
            "order": self.order_id, "result": [4] * 48, "buyer_acceptance": {}}}}}}
        self.free = self.fee_grains
        self.assert_rejected(action, "only the provider")
        self.signer = self.provider
        self.assertEqual(self.chain.prepare("provider.key", action)["action"], action)
        action["Paid"]["fee"] = "Service"
        self.assert_rejected(action, "sponsorship unavailable for delivery")
        action["Paid"]["fee"] = "Native"
        self.purchase["deadline"] = 9
        self.assert_rejected(action, "delivery window expired")
        self.purchase = None
        self.assert_rejected(action, "purchase is closed")

    def test_refund_checks_buyer_first_eligible_block_and_reserve(self):
        action = {"Paid": {"fee": "Service", "call": {"Service": {"Refund": {"order": self.order_id}}}}}
        self.assert_rejected(action, "before the deadline passes")
        self.purchase["deadline"] = 9
        self.signer = self.provider
        self.assert_rejected(action, "only the buyer")
        self.signer = self.buyer
        self.assertEqual(self.chain.prepare("buyer.key", action)["action"], action)
        self.purchase["refund_fee"] = 0
        self.assert_rejected(action, "no reserved refund fee")
        action["Paid"]["fee"] = self.book(self.fee_asset)
        self.assertEqual(self.chain.prepare("buyer.key", action)["action"], action)
        self.purchase = None
        self.assert_rejected(action, "purchase is closed")

    def test_v38_refund_uses_prepaid_v37_reserve_and_rejects_a_short_reserve(self):
        self.chain.call.return_value = {"specName":"silt-pq", "specVersion":38, "transactionVersion":1}
        self.fee_grains = 100_000
        self.purchase["deadline"] = 8
        action = {"Paid": {"fee": "Service", "call": {"Service": {"Refund": {"order": self.order_id}}}}}
        self.assertEqual(self.chain.prepare("buyer.key", action)["action"], action)
        self.purchase["refund_fee"] = 99_999
        self.assert_rejected(action, "no reserved refund fee")


class AdmissionPreviewTests(unittest.TestCase):
    def test_fee_quote_is_bound_to_policy_price_and_skips_an_existing_gate(self):
        chain = object.__new__(sdk_wallet.Chain)
        chain.wallet = "wallet"
        chain.call = Mock(return_value={"specName": "silt-sdk", "specVersion": 20, "transactionVersion": 1})
        actor = [1] * 32
        price = {"Fee": {"asset": "Subnet", "amount": 40, "capacity": 3}}
        admitted = False
        def query(request, block):
            self.assertEqual(block, "pinned")
            if request == "Supply":
                return {"fee": 1}
            if "Account" in request:
                return {"free": 10, "nonce": 2}
            if "Subnet" in request:
                return {"subnet": {"version": 7, "rules": {"admission": price}}}
            self.assertEqual(request, {"Holding": {"asset": [65, 65], "account": actor}})
            return {"balance": 90, "registered_miner": admitted}
        chain.query = query
        def quote(limit):
            action = {"Paid": {"fee": "Native", "call": {"Subnet": {"RegisterUid": {
                "id": [65,65], "version": 7, "coldkey": None, "proof_nonce": None, "max_admission": limit}}}}}
            return chain.prepare(None, action, identity={"account": bytes(actor).hex()}, snapshot=(10,"pinned"))
        with self.assertRaisesRegex(ValueError, "signed maximum"):
            quote(39)
        self.assertEqual(quote(40)["admission_quote"], {"grains": 40, "asset": "AA"})
        admitted = True
        self.assertNotIn("admission_quote", quote(0))


class SigningVersionTests(unittest.TestCase):
    def test_v42_is_scoped_to_the_private_scp_signing_domain(self):
        self.assertTrue(sdk_wallet.supports_runtime({"specName": "silt-scp-lab", "specVersion": 42}))
        for name, version in (("silt-sdk", 42), ("silt-pq", 42), ("silt-scp-lab", 43)):
            with self.subTest(name=name, version=version):
                self.assertFalse(sdk_wallet.supports_runtime({"specName": name, "specVersion": version}))


    def test_v42_preflight_refuses_a_classical_signer_and_native_election_bond(self):
        chain = object.__new__(sdk_wallet.Chain)
        chain.query = Mock()
        version = {"specName": "silt-scp-lab", "specVersion": 42, "transactionVersion": 1}
        for scheme, reason in (("sr25519", "ML-DSA-65"), ("ML-DSA-65", "Native NPoS")):
            with self.subTest(scheme=scheme):
                chain.call = Mock(side_effect=[version, "0x01000000"])
                with self.assertRaisesRegex(ValueError, reason):
                    chain.prepare(None, {"Bond": {"amount": 1}}, snapshot=(400001, "pinned"),
                                  identity={"scheme": scheme, "account": "21" * 32})
                chain.query.assert_not_called()

    def test_known_runtime_for_each_scheme_and_pinned_snapshot(self):
        chain = object.__new__(sdk_wallet.Chain)
        chain.wallet = "wallet"
        chain.query = Mock(return_value={"nonce": 3})
        for version, scheme in ((10, "ml-dsa-65"), (20, "ml-dsa-65"), (16, "sr25519"),
                                (23, "sr25519"), (24, "ml-dsa-65"), (28, "ml-dsa-65"), (28, "sr25519"),
                                (29, "ml-dsa-65"), (29, "sr25519"), (30, "ml-dsa-65"), (30, "sr25519"), (31, "ml-dsa-65"), (31, "sr25519")):
            with self.subTest(version=version, scheme=scheme):
                chain.call = Mock(return_value={"specName": "silt-sdk", "specVersion": version, "transactionVersion": 1})
                quote = chain.prepare(None, {"Bond": {"amount": 1}}, snapshot=(8, "pinned"),
                                      identity={"scheme": scheme, "account": "01" * 32})
                self.assertEqual((quote["block"], quote["nonce"], quote["spec_version"]), ("pinned", 3, version))
                chain.call.assert_called_once_with("state_getRuntimeVersion", "pinned")

    def test_pq_network_and_historical_network_are_distinct_signing_domains(self):
        chain = object.__new__(sdk_wallet.Chain)
        chain.wallet = "wallet"
        chain.head = Mock(return_value=(8, "pinned"))
        chain.query = Mock(return_value={"nonce": 0})
        for name, version, scheme, allowed in (
                ("silt-pq", 32, "ML-DSA-65", True), ("silt-pq", 32, "sr25519", False),
                ("silt-pq", 32, "ed25519", False), ("silt-pq", 31, "ML-DSA-65", False),
                ("silt-sdk", 32, "ML-DSA-65", False), ("silt-pq", 33, "ML-DSA-65", True),
                ("silt-pq", 33, "sr25519", False), ("silt-sdk", 33, "ML-DSA-65", False),
                ("silt-pq", 34, "ML-DSA-65", True), ("silt-pq", 35, "ML-DSA-65", True),
                ("silt-pq", 36, "ML-DSA-65", True), ("silt-pq", 36, "sr25519", False),
                ("silt-scp-lab", 39, "ML-DSA-65", True), ("silt-scp-lab", 40, "ML-DSA-65", True),
                ("silt-scp-lab", 40, "sr25519", False), ("silt-scp-lab", 38, "ML-DSA-65", False),
                ("silt-pq", 40, "ML-DSA-65", False), ("silt-pq", sdk_wallet.MAX_SDK_VERSION + 1, "ML-DSA-65", False)):
            chain.call = Mock(return_value={"specName": name, "specVersion": version, "transactionVersion": 1})
            key = {"scheme": scheme, "account": "21" * 32}
            with self.subTest(name=name, version=version, scheme=scheme):
                if allowed:
                    self.assertEqual(chain.prepare(None, {}, identity=key)["account"], [33] * 32)
                else:
                    chain.query.reset_mock()
                    with self.assertRaises(ValueError):
                        chain.prepare(None, {}, identity=key)
                    chain.query.assert_not_called()
                with self.assertRaisesRegex(ValueError, "historical"):
                    chain.account("bittensor:old")

    @patch("sdk_wallet.local")
    def test_replacing_the_previewed_quantum_key_stops_before_signing(self, codec):
        chain = object.__new__(sdk_wallet.Chain)
        chain.wallet = "wallet"
        prepared = {"account": [1] * 32, "spec_version": 32, "action": {}, "nonce": 0}
        for identity in ({"account": "01" * 32, "scheme": "sr25519"}, {"account": "02" * 32}):
            codec.return_value = identity
            with self.assertRaisesRegex(ValueError, "same ML-DSA-65"):
                chain.send_prepared("other", {}, prepared)
            codec.assert_called_once_with("wallet", "address", "other")
            codec.reset_mock()

    @patch("sdk_wallet.local")
    def test_unsupported_runtime_or_wire_format_stops_before_wallet_access(self, signer):
        chain = object.__new__(sdk_wallet.Chain)
        chain.head = Mock(return_value=(8, "pinned"))
        chain.query, chain.submit = Mock(), Mock()
        known = {"specName": "silt-sdk", "specVersion": 21, "transactionVersion": 1}
        for change in ({"specName": "other"}, {"specVersion": 32}, {"specVersion": 9},
                       {"transactionVersion": 2}, {"transactionVersion": True}, {"transactionVersion": None}):
            chain.call = Mock(return_value={**known, **change})
            for action in ({"Transfer": {"to": [0] * 32, "amount": 1}},
                           {"Paid": {"fee": "Native", "call": {"Market": {}}}}):
                with self.subTest(change=change, action=action), self.assertRaisesRegex(ValueError, "transaction version"):
                    chain.send("wallet.key", action)
                chain.query.assert_not_called()
                chain.submit.assert_not_called()
                signer.assert_not_called()


class ReceiptTests(unittest.TestCase):
    def test_grant_and_redemption_bind_to_worker_nonce_chain_and_call(self):
        c = object.__new__(sdk_wallet.Chain)
        c.wallet, c.genesis = "wallet", "0x" + "55" * 32
        c.head, c.query = Mock(return_value=(9, "tip")), Mock(return_value={"nonce": 4})
        c.account, c.send = Mock(return_value=[7] * 32), Mock()
        call = {"Subnet": {"CloseRound": {"id": [65]}}}
        request = {"genesis": c.genesis, "nonce": 4, "expires": 13,
                   "account": [2] * 32, "call": call, "call_hash": "ab" * 32}
        with patch("sdk_wallet.local", side_effect=lambda _, method, *args, **kw:
                   "ab" * 32 if method == "hash-call" else {"account": "02" * 32}):
            c.fund_or_use_grant("sponsor.key", request)
            c.send.assert_called_once_with("sponsor.key", {"Paid": {"fee": "Native", "call": {"Grant": {
                "worker": [2] * 32, "nonce": 4, "expires": 13, "call_hash": [171] * 32}}}})
            c.send.reset_mock()
            c.fund_or_use_grant("worker.key", request, sponsor="public address")
            c.send.assert_called_once_with("worker.key", {"Paid": {"fee": {"Grant": {"sponsor": [7] * 32}},
                                                               "call": call}}, expected_nonce=4)
            c.send.reset_mock()
            for change in ({"genesis": "12" * 32}, {"nonce": 5}, {"expires": 9},
                           {"call_hash": "1a" * 32}, {"account": [3] * 32}):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    c.fund_or_use_grant("worker.key", {**request, **change}, sponsor="public address")
            c.send.assert_not_called()

    def chain(self, receipt):
        class Responder(sdk_wallet.Chain):
            def __init__(self):
                self.wallet = "wallet"
                self.genesis = "00" * 32

            def prepare(self, key, action, finalized=True):
                return {"nonce": 3, "spec_version": 20, "height": 5, "block": "old", "account": [1] * 32, "action": action}

            def submit(self, signed):
                return signed

            def wait(self, signed, since, finalized=True, parent=None):
                return {"block": "0x123", "receipt": receipt}

        return Responder()

    @patch("sdk_wallet.local", return_value={"account": "01" * 32, "nonce": 3})
    def test_charged_mining_bond_and_transfer_failures_are_reported(self, _):
        for action in (
            {"Bond": {"amount": 4}},
            {"Transfer": {"to": [7] * 32, "amount": 4}},
        ):
            with self.subTest(action=action):
                r = {
                    "account": [1] * 32,
                    "nonce": 3,
                    "error": list(b"insufficient free balance"),
                }
                with self.assertRaisesRegex(
                    ValueError, "charged dispatch failure.*insufficient free balance"
                ):
                    self.chain(r).send("own.key", action, finalized=False)

    def test_signer_or_nonce_change_aborts_before_broadcast(self):
        chain = self.chain(None)
        action = {"Bond": {"amount": 7}}
        for account, nonce in [("02" * 32, 3), ("01" * 32, 4)]:
            with patch("sdk_wallet.local", return_value={"account": account, "nonce": nonce}), \
                    patch.object(chain, "submit") as submit:
                with self.assertRaisesRegex(ValueError, "differs from preflight"):
                    chain.send("own.key", action)
                submit.assert_not_called()

    @patch("sdk_wallet.local", return_value={"account": "01" * 32, "nonce": 3})
    def test_missing_or_wrong_receipt_cannot_establish_success(self, _):
        for receipt in (
            None,
            {"account": [2] * 32, "nonce": 3, "error": None},
            {"account": [1] * 32, "nonce": 4, "error": None},
        ):
            with self.subTest(receipt=receipt), self.assertRaises(ValueError):
                self.chain(receipt).send(
                    "own.key", {"Nominate": {"amount": 7, "targets": [[8] * 32]}}
                )
        ok = {"account": [1] * 32, "nonce": 3, "error": None}
        self.assertEqual(
            self.chain(ok).send("own.key", {"Bond": {"amount": 7}})["receipt"], ok
        )

    def finalized_chain(self, heads):
        block_hash = lambda n: "0x" + f"{n:064x}"
        blocks = {
            block_hash(n): {"block": {"header": {"number": hex(n), "parentHash": block_hash(n - 1)},
                                      "extrinsics": []}}
            for n in range(4, 9)
        }
        signed = {"extrinsic": "0x0102", "tx_id": "00" * 32,
                  "extrinsic_hash": "0x" + hashlib.blake2b(bytes([1, 2]), digest_size=32).hexdigest()}
        blocks[block_hash(7)]["block"]["extrinsics"] = [signed["extrinsic"]]
        tips = iter(heads)

        def rpc(method, *args):
            if method == "chain_getFinalizedHead":
                n = next(tips)
                return None if n is None else block_hash(n)
            self.assertIsNotNone(args[0], "an unspecified hash would read the best chain")
            if method == "chain_getBlockHash":
                # An unavailable or stale best-chain height index.
                return None if args[0] == 5 else block_hash(88)
            block = blocks.get(args[0])
            if method == "chain_getHeader":
                return block["block"]["header"] if block is not None else None
            if method == "chain_getBlock":
                return block
            self.fail(f"unexpected RPC {method}")

        c = object.__new__(sdk_wallet.Chain)
        c.call, c.query, c.timeout = Mock(side_effect=rpc), Mock(return_value={"fee": 1_000_000}), 2
        return c, signed, blocks, block_hash

    @patch("sdk_wallet.time.sleep")
    def test_finalized_receipt_uses_exact_ancestor_across_polls(self, _):
        c, signed, _, h = self.finalized_chain([6, 8])
        observed = c.wait(signed, 4, parent=h(4))
        self.assertEqual((observed["height"], observed["block"], observed["finalized"]), (7, h(7), True))
        c.query.assert_called_once_with({"Receipt": {"tx": [0] * 32}}, h(7))
        self.assertFalse(any(call.args[0] == "chain_getBlockHash" for call in c.call.call_args_list))
        self.assertEqual([call.args[1] for call in c.call.call_args_list if call.args[0] == "chain_getBlock"],
                         [h(5), h(6), h(7)])

    def test_pending_user_receipt_crosses_an_upgrade_sized_block_entry(self):
        chain, signed, blocks, block_hash = self.finalized_chain([8])
        size = sdk_wallet.MAX_EXTRINSIC_BYTES + 10
        wasm_length = ((size << 2) | 2).to_bytes(4, "little")
        payload = bytes([5, 2, 3]) + wasm_length + bytes(size)
        upgraded = ((len(payload) << 2) | 2).to_bytes(4, "little") + payload
        blocks[block_hash(6)]["block"]["extrinsics"] = ["0x" + upgraded.hex()]
        result = chain.wait(signed, 5, parent=block_hash(5))
        self.assertEqual((result["height"], result["block"]), (7, block_hash(7)))
        with self.assertRaises(ValueError):
            sdk_wallet.extrinsic_bytes("0x" + upgraded.hex())  # signed user payload limit still applies

    @patch("sdk_wallet.time.sleep")
    def test_lost_block_and_receipt_reads_resume_at_the_uninspected_height(self, _):
        chain, signed, _, h = self.finalized_chain([8, 8, 8])
        rpc = chain.call.side_effect
        inspected = []

        def timed_rpc(method, *args):
            if method == "chain_getBlock":
                inspected.append(args[0])
                if args[0] == h(6) and inspected.count(h(6)) == 1:
                    raise sdk_wallet.RpcReplyLost("block body timeout")
            return rpc(method, *args)

        chain.call.side_effect = timed_rpc
        chain.query.side_effect = [sdk_wallet.RpcReplyLost("receipt timeout"), {"fee": 1_000_000}]
        record = chain.wait(signed, 4, parent=h(4))
        self.assertEqual((record["height"], record["extrinsic_hash"]), (7, signed["extrinsic_hash"]))
        self.assertEqual(inspected, [h(5), h(6), h(6), h(7), h(7)])

    @patch("sdk_wallet.time.sleep")
    def test_unavailable_receipt_times_out_with_original_hash(self, _):
        chain, signed, _, h = self.finalized_chain([8])
        chain.head = Mock(side_effect=sdk_wallet.RpcReplyLost("head unavailable"))
        with patch("sdk_wallet.time.monotonic", side_effect=[0, 0, 2]), \
                self.assertRaisesRegex(TimeoutError, signed["extrinsic_hash"]):
            chain.wait(signed, 4, parent=h(4))
        chain.head.assert_called_once()

    def test_unavailable_or_disconnected_finalized_history_returns_no_receipt(self):
        for problem in ("missing head hash", "missing ancestry", "wrong height", "wrong parent"):
            c, signed, blocks, h = self.finalized_chain([None if problem == "missing head hash" else 8])
            if problem == "missing ancestry":
                del blocks[h(7)]
            elif problem == "wrong height":
                blocks[h(7)]["block"]["header"]["number"] = "0x6"
            elif problem == "wrong parent":
                blocks[h(7)]["block"]["header"]["parentHash"] = h(66)
            with self.subTest(problem=problem), self.assertRaises(ValueError):
                c.wait(signed, 6, parent=h(6))
            c.query.assert_not_called()

    def test_provisional_inclusion_follows_replacement_at_preview_height(self):
        class Fork(sdk_wallet.Chain):
            timeout = 1

            def __init__(self):
                pass

            def head(self, finalized):
                return 5, "new5"

            def call(self, method, arg):
                if method == "chain_getBlockHash":
                    return {4: "shared4", 5: "new5"}[arg]
                if method == "chain_getHeader":
                    return {"parentHash": "shared4"}
                if method == "chain_getBlock" and arg == "new5":
                    return {
                        "block": {
                            "header": {"parentHash": "shared4"},
                            "extrinsics": [self.wire],
                        }
                    }
                raise AssertionError(f"unexpected RPC {method}")

            def query(self, query, block):
                return {"fee": 1000000}

        signed = {
            "extrinsic": "0x0102",
            "tx_id": "00" * 32,
            "extrinsic_hash": "0x" + hashlib.blake2b(b"\x01\x02", digest_size=32).hexdigest(),
        }
        node = Fork()
        for wire in ([1, 2], "0x0102"):
            node.wire = wire
            observed = node.wait(signed, 5, False, "orphan5")
            self.assertEqual(
                (observed["height"], observed["block"], observed["finalized"]),
                (5, "new5", False),
            )
        with self.assertRaisesRegex(ValueError, "hash differs"):
            node.wait({**signed, "extrinsic_hash": "f0" * 32}, 5, False, "orphan5")
        for wire in ([True, 2], [256], "0x1", "12", [], [None]):
            with self.subTest(wire=wire), self.assertRaises(ValueError):
                sdk_wallet.extrinsic_bytes(wire)



if __name__ == "__main__":
    unittest.main()
