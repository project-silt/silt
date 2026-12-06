import argparse
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subnet import arguments
from silt_subtensor import SiltSubtensor, emitted_weights, endpoint_data, resolve, subnet_graph


class SubnetCompatibilityTests(unittest.TestCase):
    def test_aliases_pin_identifier_and_still_accept_original_calls(self):
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        for line, op in (
            ("subnets show --netuid 1", "metagraph"),
            ("subnet register --netuid 2", "enroll"),
            ("subnet set-weights --netuid 1 2=4", "weights"),
            ("subnet weights VECTOR 2=4", "weights"),
        ):
            args = parser.parse_args(line.split())
            self.assertEqual((args.command, args.op), ("subnet", op))
        with self.assertRaises(ValueError):
            resolve(Mock(), -1, "pinned")

    def test_pq_work_key_accepts_its_custody_invitation(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        cold = [7] * 32
        client.chain.account.side_effect = {"5Cold": cold}.__getitem__
        client.chain.query.side_effect = [list(b"VEC"), {"subnet": {"version": 3}}]
        client._call = Mock(return_value={"finalized": True})
        key = Path("work.key")
        self.assertTrue(client.register(key, 1, custody_address="5Cold", max_admission=10))
        client._call.assert_called_once_with(
            key, 1, "Subnet", "RegisterUid", dict(version=3, proof_nonce=None, coldkey=cold, max_admission=10),
            cold=False, fee="Native",
        )

    def test_explicit_historical_endpoint_uses_silt_key_and_skips_duplicate_advertisement(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        key_file, account = Path("work.key"), bytes([7] * 32)
        axon = SimpleNamespace(external_ip="192.0.2.1", external_port=8091, wallet=object())
        endpoint = endpoint_data(axon.external_ip, axon.external_port, 8, 4)
        client._epoch = Mock(return_value={"finalized": True})
        asset = list(b"VEC")
        client.chain.query.side_effect = [asset, [], asset, [dict(hotkey=list(account), axon=[10, endpoint])]]
        with patch("silt_subtensor.local", return_value={"account": account.hex()}):
            with self.assertRaisesRegex(ValueError, "explicitly enable"):
                client.serve_axon(1, axon, wallet=key_file, version=8, protocol=4)
            client.allow_legacy_plaintext_axons = True
            self.assertTrue(client.serve_axon(1, axon, wallet=key_file, version=8, protocol=4))
            self.assertTrue(client.serve_axon(1, axon, wallet=key_file, version=8, protocol=4))
            with self.assertRaisesRegex(ValueError, "ML-DSA-65"):
                client.serve_axon(1, axon, version=8, protocol=4)
        client._epoch.assert_called_once_with(key_file, 1, "ServeAxon", {"endpoint": endpoint},
                                              fee="Native", inclusion=True, final=True)

    def test_current_axon_requires_enrolled_pq_pin_checks_rotation_and_rejects_plain_views(self):
        from silt_axon import grader_gateway_config, miner_gateway_config
        chain = SiltSubtensor.__new__(SiltSubtensor)
        chain.chain = Mock(genesis="0x" + "ab" * 32)
        chain._snapshot = Mock(return_value=(20, "head"))
        chain._epoch = Mock(return_value={"finalized": True})
        chain.chain.call.return_value = {"specName": "silt-pq", "specVersion": 37}
        chain.allow_legacy_plaintext_axons = True
        account = [9] * 32
        axon = SimpleNamespace(external_ip="192.0.2.1", external_port=8443, ip="127.0.0.1")
        ep = endpoint_data(axon.external_ip, axon.external_port, 1)
        serving = {"axon": [10, ep], "certificate": None}
        views = {"SubnetSymbol": list(b"JOBS"), "Neurons": [{"uid": 7, "hotkey": account}], "Serving": serving}
        chain.chain.query.side_effect = lambda q, h: views[next(iter(q))]
        tls = dict(tls_name="miner.test", ca_der=b"CA1")
        signer = Path("work.key")
        with patch("silt_subtensor.local", return_value={"account": bytes(account).hex()}), patch("silt_axon.verify_worker_ca"):
            with self.assertRaisesRegex(ValueError, "authenticated axon"):
                chain.serve_axon(1, axon, wallet=signer, version=1, protocol=4)
            with self.assertRaisesRegex(ValueError, "missing authenticated"):
                chain.resolve_axon(1, 7, **tls)
            chain._epoch.assert_not_called()
            axon.ip = "0.0.0.0"
            with self.assertRaisesRegex(ValueError, "loopback"):
                chain.serve_axon(1, axon, wallet=signer, version=1, protocol=4, **tls)
            axon.ip = "127.0.0.1"
            chain.serve_axon(1, axon, wallet=signer, version=1, protocol=4, **tls)
            action, payload = chain._epoch.call_args.args[2:4]
            self.assertEqual(action, "ServeAxonTls")
            pin = payload["certificate"]
            serving["certificate"] = {"algorithm": pin[0], "public_key": pin[1:]}
            self.assertTrue(chain.serve_axon(1, axon, wallet=signer, version=1, protocol=4, **tls))
            self.assertEqual(chain._epoch.call_count, 1)
            self.assertEqual(chain.resolve_axon(1, 7, **tls), ("192.0.2.1", 8443))
            self.assertIn("verifyhost miner.test", chain.axon_client_config(1, 7, **tls))
            with self.assertRaisesRegex(ValueError, "differs from finalized"):
                chain.resolve_axon(1, 7, **{**tls, "ca_der": b"CA2"})
            chain.serve_axon(1, axon, wallet=signer, version=1, protocol=4, **{**tls, "ca_der": b"CA2"})
            self.assertEqual(chain._epoch.call_count, 2)
        miner_config = miner_gateway_config()
        grader_config = grader_gateway_config("::1", 8443, tls_name="miner.test")
        for config in (grader_config, miner_config):
            self.assertIn("curves X25519MLKEM768 sigalgs mldsa65", config)
            self.assertIn("verify required", config)
        self.assertIn("no-ssl-reuse", grader_config)
        self.assertIn("tcp-request session reject if { ssl_fc_is_resumed }", miner_config)
        templates = Path(__file__).resolve().parents[1] / "packages/silt-testnet/private-work"
        self.assertEqual((templates / "miner.cfg").read_text(), miner_config)
        self.assertEqual((templates / "grader.cfg.in").read_text().replace("@MINER_HOST@", "[::1]")
                         .replace("@MINER_CERT_NAME@", "miner.test"), grader_config)
        with self.assertRaisesRegex(ValueError, "DNS name"):
            grader_gateway_config("127.0.0.1", 8443, tls_name="name other-directive")
        self.assertTrue(all(c.args[1] == "head" for c in chain.chain.query.call_args_list))

    def test_v37_cli_axon_aliases_refuse_plain_or_untyped_advertisements(self):
        from silt_subnet import run
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        chain = Mock()
        chain.head.return_value = (10, "head")
        chain.query.return_value = list(b"VEC")
        version = {"specName": "silt-pq", "specVersion": 37}
        chain.call.return_value = version
        pin = "f0535731" + "ab" * 48

        def action(cmd, extra=()):
            args = parser.parse_args([*cmd.split(), "--netuid", "1", "--ip", "192.0.2.1", "--port", "8443", *extra])
            return run(args, chain, "22" * 32, review=lambda wire, _: wire)["Paid"]["call"]["Epoch"]

        for command in ("axon set", "subnet serve-axon", "tx serve-axon", "tx serve-axon-tls", "tx serve_axon_tls"):
            with self.subTest(command=command):
                with self.assertRaisesRegex(ValueError, "worker endpoint pin"):
                    action(command)
                with self.assertRaisesRegex(ValueError, "worker endpoint pin"):
                    action(command, ("--certificate", "010203"))
                self.assertEqual(action(command, ("--certificate", pin))["ServeAxonTls"]["certificate"],
                                 list(bytes.fromhex(pin)))
        version["specVersion"] = 36
        self.assertIn("ServeAxon", action("axon set"))
        self.assertIn("ServeAxonTls", action("tx serve-axon-tls", ("--certificate", "010203")))
        args = parser.parse_args("axon reset --netuid 1".split())
        version["specVersion"] = 37
        self.assertIn("ServeAxon", run(args, chain, "22" * 32, review=lambda wire, _: wire)["Paid"]["call"]["Epoch"])

    def test_cli_computes_the_sdk_pin_and_rejects_classical_or_non_ca_trust(self):
        from silt_axon import miner_ca_der, verify_worker_ca
        from silt_subnet import run
        from silt_work import worker_endpoint_pin
        try:
            algorithms = subprocess.run(["openssl", "list", "-signature-algorithms"], capture_output=True)
        except FileNotFoundError:
            self.skipTest("requires OpenSSL with ML-DSA")
        if b"ML-DSA-65" not in algorithms.stdout:
            self.skipTest("requires OpenSSL with ML-DSA")
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        chain = Mock(genesis="0x" + "01" * 32)
        chain.head.return_value = (19, "head")
        chain.call.return_value = {"specName":"silt-pq", "specVersion":37}
        key = "02" * 32
        views = {"SubnetSymbol": list(b"TEST"), "Neurons":[{"uid":2, "hotkey":list(bytes.fromhex(key))}]}
        chain.query.side_effect = lambda q, h: views[next(iter(q))]
        with tempfile.TemporaryDirectory() as temporary:
            cert = Path(temporary, "ca.pem")
            for algorithm, is_ca in (("ML-DSA-65", True), ("ML-DSA-65", False), ("ED25519", True)):
                subprocess.run(["openssl", "req", "-x509", "-newkey", algorithm, "-nodes", "-days", "1",
                                "-subj", "/CN=worker-ca", "-addext", f"basicConstraints=critical,CA:{str(is_ca).upper()}",
                                "-keyout", str(Path(temporary, "key.pem")), "-out", str(cert)], check=True, capture_output=True)
                ca = miner_ca_der(cert)
                args = parser.parse_args(["axon", "set", "--netuid", "1", "--ip", "192.0.2.1", "--port", "8443",
                                          "--ca-file", str(cert), "--tls-name", "miner.test"])
                if algorithm == "ML-DSA-65" and is_ca:
                    verify_worker_ca("miner.test", ca)
                    action = run(args, chain, key, review=lambda value, _: value)["Paid"]["call"]["Epoch"]["ServeAxonTls"]
                    self.assertEqual(bytes(action["certificate"]),
                                     worker_endpoint_pin(chain.genesis, 1, key, 2, "192.0.2.1", 8443, "miner.test", ca))
                else:
                    with self.assertRaisesRegex(ValueError, "ML-DSA-65 CA"):
                        run(args, chain, key, review=lambda value, _: value)
            cert.write_bytes(cert.read_bytes() * 2)
            with self.assertRaisesRegex(ValueError, "one PEM"):
                miner_ca_der(cert)

    def test_pq_register_and_sign_do_not_unlock_bittensor_coldkey(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        client.chain.query.return_value = list(b"VEC")
        wallet = object()  # Has neither a private coldkey nor a hotkey.
        with self.assertRaisesRegex(ValueError, "ML-DSA-65 work key"):
            client.register(wallet, 1)
        with self.assertRaisesRegex(ValueError, "ML-DSA-65 key file"):
            client.stake_alpha(wallet, 1, "5Val", 42)
        client.chain.prepare.assert_not_called()
        client.chain.send_prepared.assert_not_called()

    def test_canonical_weight_scaling(self):
        self.assertEqual(emitted_weights([2, 4, 1], [1, 4, 0]), [(2, 16384), (4, 65535)])
        self.assertEqual(emitted_weights([2, 3], [0, 0]), [])
        self.assertEqual(emitted_weights([4, 2], [0.5, 1]), [(4, 32768), (2, 65535)])
        for ids, scores in (([1, 1], [1, 1]), ([2], [float("inf")]), ([3], [-1]), ([2], [])):
            with self.assertRaises(ValueError):
                emitted_weights(ids, scores)

    def test_graph_joins_by_uid_and_current_registration_at_one_hash(self):
        c = Mock()
        c.call.return_value = {"specName": "silt-sdk", "specVersion": 16}
        id_a, hot, cold = ([n] * 32 for n in (1, 2, 3))
        ep = endpoint_data("2001:db8::5", 8091, 5)

        def query(q, pinned):
            self.assertEqual(pinned, "hash10")
            return {
                "SubnetSymbol": list(b"VEC"),
                "Neurons": [
                    dict(uid=1, account=id_a, hotkey=hot, coldkey=cold, axon=(9, ep), stake=27, scores=None)
                ],
                "SubnetEpoch": dict(
                    last=dict(through=7, payouts=[(id_a, 5, 6)]),
                    through=7,
                    config=dict(activity_cutoff=8),
                    members=[
                        None,
                        dict(registered=8, updated=8, account=id_a, weights=[], bonds=[], permitted=True),
                    ],
                    consensus=[],
                ),
            }[next(iter(q))]

        c.query.side_effect = query
        with patch("silt_subtensor.local", side_effect=lambda wallet, op, hexkey: {"address": hexkey}):
            g = subnet_graph(c, 1, 10, "hash10")
        (row,) = g["neurons"]
        self.assertEqual(
            (row["uid"], row["hotkey"], row["staking_address"]), (1, bytes(hot).hex(), bytes(id_a).hex())
        )
        self.assertEqual(row["axon"]["ip"], "2001:db8::5")
        self.assertEqual((row["miner_grains"], row["dividend_grains"]), (0, 0))
