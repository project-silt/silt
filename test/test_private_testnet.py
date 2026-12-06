"""Recovery and loopback-port regressions for the persistent private Silt network."""

import hashlib
import importlib.util
from importlib.machinery import SourceFileLoader
from io import StringIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import ANY, patch

ROOT = Path(__file__).resolve().parents[1]


def load_tool(name, path):
    loader = SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


entry = load_tool("private_node_entry", ROOT / "substrate/localnet/persistent_node.py")
launcher = load_tool("private_launcher", ROOT / "silt-testnet")
personal = load_tool("personal_launcher", ROOT / "silt-localnet")


class RetryProfile(unittest.TestCase):
    def test_fresh_node_flags_and_persistent_network_resume(self):
        self.assertEqual(launcher.tcp_retry_flags(None), [])
        self.assertEqual(launcher.tcp_retry_flags(1000), [
            "--sysctl", "net.ipv4.tcp_rto_max_ms=1000", "--sysctl", "net.ipv4.tcp_retries2=255"])
        with self.assertRaises(ValueError):
            launcher.tcp_retry_flags(100)
        with tempfile.TemporaryDirectory() as directory:
            meta = Path(directory) / "network.json"
            meta.touch()
            with patch.object(launcher, "META", meta), patch.object(launcher, "load") as load:
                load.return_value = {"tcp_retry_cap_ms": 1000}
                self.assertEqual(launcher.initialize(), load.return_value)
                self.assertEqual(launcher.initialize(1000), load.return_value)
                with self.assertRaisesRegex(ValueError, "saved TCP profile"):
                    launcher.initialize(4000)
                load.return_value = {}
                self.assertEqual(launcher.initialize(), {})
                with self.assertRaisesRegex(ValueError, "saved TCP profile"):
                    launcher.initialize(1000)


class PersonalWalletCommands(unittest.TestCase):
    def test_generated_reveal_uses_the_persistent_vault(self):
        from types import SimpleNamespace
        from cli_container import wallet_paths
        options = SimpleNamespace(command="subnet", weights_command=True, save_reveal=Path("round7"))
        words, mounts, guard = wallet_paths(options, ["weights", "set"], "/wallets")
        self.assertEqual(words[-2:], ["--save-reveal", "/wallets/round7"])
        self.assertEqual(mounts, [])
        self.assertEqual(guard[-2:], ["/wallets", "/wallets/round7"])
        for path in ("/tmp/lost", "../lost"):
            options.save_reveal = Path(path)
            with self.assertRaises(ValueError):
                wallet_paths(options, [], "/wallets")

    def test_prepare_reveal_uses_host_paths_before_a_node_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            home = directory / "unused"
            (directory / "private scores.json").write_text(json.dumps({"uids": [1], "weights": [2], "version_key": 3}))
            cmd = [ROOT / "siltcli", "localnet", "subnets", "prepare-reveal",
                   "--scores-file", "private scores.json", "--output", "reveal.json", "--json"]
            env = dict(os.environ, SILT_LOCALNET_HOME=str(home))
            prepared = subprocess.run(cmd, cwd=tmp, env=env, capture_output=True, text=True)
            self.assertEqual(prepared.returncode, 0, prepared.stderr)
            self.assertEqual(json.loads(prepared.stdout), {"file": "reveal.json"})
            reveal = directory / "reveal.json"
            self.assertEqual(reveal.stat().st_mode & 0o077, 0)
            original = reveal.read_bytes()
            self.assertNotEqual(subprocess.run(cmd, cwd=tmp, env=env, capture_output=True).returncode, 0)
            self.assertEqual(reveal.read_bytes(), original)
            self.assertFalse(home.exists())

    def test_checkout_help_and_wallet_overview_on_a_fresh_home(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "unused"
            env = dict(os.environ, SILT_LOCALNET_HOME=str(home))
            def cli(*args):
                return subprocess.run([ROOT / "siltcli", "localnet", *args], env=env, capture_output=True, text=True)
            for args, expected in (
                    (["wallet", "create", "--help"], "--unencrypted"),
                    (["market"], "market views"), (["subnet"], "subnet actions"), (["subnets"], "subnet actions"),
                    (["cli", "--", "subnet", "--help"], "subnet actions"),
                    (["wallet"], "siltcli localnet up"), (["wallet", "--json"], "[]")):
                with self.subTest(args=args):
                    result = cli(*args)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn(expected, result.stdout)
            self.assertFalse(home.exists())
            (home / "wallets").mkdir(parents=True)
            incomplete = cli("wallet", "--json")
            self.assertNotEqual(incomplete.returncode, 0)
            self.assertEqual(incomplete.stdout, "")

    def test_passthrough_preserves_offline_wallet_and_pinned_network(self):
        meta = dict(genesis="0x" + "27" * 32, port=9955)
        with patch.object(personal, "load", return_value=meta), patch.object(personal, "wallet_cli") as client:
            cmd = ["--account", "holder", "--json", "wallet", "list"]
            with patch.object(sys, "argv", ["silt-localnet", "cli", "--", *cmd]):
                personal.main()
            client.assert_called_once_with(meta, cmd, "holder", offline=True, options=ANY)
            client.reset_mock()
            for option, value in (("--home", "/other"), ("--rpc", "http://elsewhere"), ("--genesis", "other")):
                with self.subTest(option=option), patch.object(sys, "argv", ["silt-localnet", "status", option, value]), \
                        patch.object(sys, "stderr"), self.assertRaises(SystemExit) as caught:
                    personal.main()
                self.assertEqual(caught.exception.code, 2)
                client.assert_not_called()

    def test_docker_wallet_password_uses_one_utf8_line_per_unlock(self):
        read_fd, write_fd = os.pipe()
        self.addCleanup(os.close, read_fd)
        with os.fdopen(write_fd, "wb") as stream:
            stream.write("first🔑\r\nsecond🔑\n".encode("utf-8"))
        with patch.dict(os.environ, SILT_WALLET_PASSWORD_FD=str(read_fd), SILT_LOCALNET_HISTORICAL_WALLET_IMAGE=""), \
                patch.object(personal.personal_rpc, "certificate", return_value=Path("/test/rpc.crt")), \
                patch.object(personal, "wallet_image", return_value="fixture"), patch.object(personal, "docker") as docker:
            for words in (["status"], ["wallet", "show"], ["wallet", "list"], ["wallet", "create", "--unencrypted"],
                          ["market", "book", "GAMMA", "--side", "bid"], ["subnet", "balance", "--netuid", "1"]):
                with self.subTest(words=words):
                    personal.wallet_cli({"port": 9955, "genesis": "0x" + "01" * 32}, words, "holder",
                                        offline=words[0] == "wallet")
                    self.assertIsNone(docker.call_args.kwargs["stdin"])
                    self.assertNotIn("SILT_WALLET_PASSWORD_FD=3", docker.call_args.args)
            docker.reset_mock()
            for expected in ("first🔑", "second🔑"):
                personal.wallet_cli({}, ["wallet", "verify-backup"], "holder", offline=True)
                self.assertEqual(docker.call_args.kwargs["stdin"], expected + "\n")
                self.assertIn("SILT_WALLET_PASSWORD_FD=3", docker.call_args.args)
                self.assertTrue(all(expected not in arg for arg in docker.call_args.args))
            self.assertEqual(docker.call_count, 2)

    def test_personal_rpc_pin_and_legacy_home_fail_closed(self):
        with tempfile.TemporaryDirectory() as name:
            home = Path(name)
            cert = home / "rpc-identity/rpc.crt"
            cert.parent.mkdir()
            cert.write_bytes(b"dedicated private identity")
            meta = dict(transport=personal.personal_rpc.PROFILE, rpc_certificate_sha256=hashlib.sha256(cert.read_bytes()).hexdigest())
            self.assertEqual(personal.personal_rpc.certificate(home, meta), cert)
            cert.write_bytes(b"replacement")
            with self.assertRaisesRegex(ValueError, "saved pin"):
                personal.personal_rpc.certificate(home, meta)
            with self.assertRaisesRegex(ValueError, "predates pinned RPC"):
                personal.personal_rpc.certificate(home, {})

    def test_node_image_pin_survives_a_new_wallet_release(self):
        immutable = "sha256:" + "a1"*32
        meta = {"image": immutable}
        with patch.object(personal, "docker") as docker:
            personal.retain_node_image(meta)
            personal.retain_node_image(meta)
            docker.assert_called_once_with("image","tag",immutable,"silt-localnet:node-" + "a1"*32)
        self.assertEqual(meta["image"],immutable)
        self.assertNotEqual(meta["image_pin"], personal.DEFAULT_IMAGE)

    def test_top_level_and_passthrough_unstake_forward_the_same_args(self):
        meta = {"port": 9944, "genesis": "0x" + "01"*32, "image": "historical-node-id"}
        for tail in (["unstake", "0.05", "--self-bond"], ["cli", "--", "unstake", "0.05", "--self-bond"]):
            args = ["silt-localnet", "--account", "backer", *tail]
            with self.subTest(tail=tail), patch.object(sys, "argv", args), \
                 patch.object(personal.personal_rpc, "certificate", return_value=Path("/test/rpc.crt")), \
                 patch.object(personal, "load", return_value=meta), patch.object(personal, "wallet_image", return_value="current-wallet-id"), \
                 patch.object(personal, "docker") as docker:
                personal.main()
                call = docker.call_args.args
                expected = ("current-wallet-id", "siltcli", "--home", "/wallets", "--account", "backer",
                            "--rpc", personal.endpoint(meta), "--genesis", meta["genesis"], "unstake", "0.05", "--self-bond")
                self.assertEqual(call[-len(expected):], expected)
                self.assertIn("SILT_RPC_CERT=/rpc.pem", call)
                self.assertEqual(call[call.index("--network") + 1], "container:" + personal.NAME + "-edge")
                for module in ("siltcli", "silt_nominations.py", "sdk_wallet.py"):
                    self.assertTrue(any("dst=/opt/silt/substrate/clients/" + module + ",readonly" in part
                                        for part in call))


class RecoveryStop(unittest.TestCase):
    def test_private_operator_and_gateway_are_retained_before_candidate_tags_move(self):
        operator, gateway = "sha256:" + "71" * 32, "sha256:" + "82" * 32
        with patch.object(launcher, "docker") as docker:
            launcher.retain_images({"image": operator, "transport_image": gateway})
            self.assertEqual([call.args for call in docker.call_args_list], [
                ("image", "tag", operator, "silt-private:operator-" + "71" * 32),
                ("image", "tag", gateway, "silt-private:gateway-" + "82" * 32)])
            docker.reset_mock()
            launcher.retain_images({"image": operator})
            docker.assert_called_once_with("image", "tag", operator, "silt-private:operator-" + "71" * 32)

    def test_archived_network_requires_conscious_resume_before_starting_containers(self):
        with tempfile.TemporaryDirectory() as tmp:
            for words in (["up"], ["start"], ["start", "observer"], ["cli", "--", "status"],
                          ["restart-check", "--output", "evidence.json"]):
                with self.subTest(words=words), patch.dict(os.environ, SILT_TESTNET_HISTORICAL=""), \
                     patch.object(launcher, "HOME_DIR", Path(tmp)), patch.object(launcher, "load", return_value={}), \
                     patch.object(launcher, "initialize", return_value={}), patch.object(launcher, "bootstrap") as boot, \
                     patch.object(launcher, "docker") as docker, patch.object(sys, "argv", ["silt-testnet", *words]):
                    with self.assertRaisesRegex(ValueError, "SILT_TESTNET_HISTORICAL=1"):
                        launcher.main()
                    boot.assert_not_called()
                    docker.assert_not_called()

    def test_axon_aliases_mount_the_selected_host_ca_readonly(self):
        parse = launcher.runpy.run_path(str(ROOT / "substrate/clients/siltcli"))["parse_args"]
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            ca = home / "miner ca.pem"
            ca.write_bytes(b"miner CA")
            public = home / "v1-rpc.pem"
            public.write_bytes(b"RPC pin")
            meta = {"transport": launcher.tls.PROFILE, "port":19945, "genesis":"0x01", "image":"operator",
                    "nodes":{"v1":{"container":"silt-private-v1"}},
                    "transport_pins":{"v1:rpc":hashlib.sha256(public.read_bytes()).hexdigest()}}
            peer = launcher.Peer(meta, "v1")
            for alias in (["axon", "set"], ["tx", "serve-axon-tls"]):
                with self.subTest(alias=alias), patch.object(launcher, "HOME_DIR", home), \
                     patch.object(peer, "active", return_value=True), patch.object(launcher, "owned", return_value=True), \
                     patch.object(launcher.subprocess, "run") as docker:
                    words = [*alias, "--netuid", "1", "--ip", "192.0.2.1", "--port", "8091", "--ca-file", str(ca),
                             "--tls-name", "miner.test", "--dry-run"]
                    parsed = parse(words, defaults=dict(home=Path("/silt/cli"), account="operator", rpc=None, genesis=None,
                                                       wallet_bin="silt-wallet"))
                    launcher.forward_cli(peer, words, parsed)
                    cmd = docker.call_args.args[0]
                    self.assertIn(f"type=bind,src={ca.resolve()},dst=/silt-grading/ca_file,readonly", cmd)
                    forwarded = cmd[cmd.index("/opt/silt/substrate/clients/siltcli")+1:]
                    self.assertEqual(parse(forwarded).ca_file, "/silt-grading/ca_file")
                    self.assertIn("SILT_RPC_CERT=/rpc.pem", cmd)

    def test_forwarded_help_and_empty_vault_use_current_checkout_without_setup(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "testnet"
            env = dict(os.environ, SILT_TESTNET_HOME=str(home))
            for command, expected in ((["wallet", "create", "--help"], "--unencrypted"),
                                      (["market"], "market views"), (["subnets"], "subnet actions"),
                                      (["wallet"], "siltcli testnet up"), (["wallet", "--json"], "[]")):
                with self.subTest(command=command):
                    result = subprocess.run([ROOT / "siltcli", "testnet", "cli", "--", *command], env=env,
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn(expected, result.stdout)
            self.assertFalse(home.exists())

    def test_copied_metadata_rejected_before_inspection_or_control(self):
        meta = {"nodes": {"v1": {"container": launcher.RESOURCE_PREFIX + "v1"}}}
        with patch.object(launcher, "RESOURCE_PREFIX", "silt-private-different-"), \
             patch.object(launcher, "owned") as owned, patch.object(launcher, "docker") as docker:
            with self.assertRaisesRegex(ValueError, "different testnet home"):
                launcher.Peer(meta, "v1").stop()
            owned.assert_not_called()
            docker.assert_not_called()

    def test_bare_testnet_and_cli_show_help_before_opening_saved_state(self):
        for args in ([], ["cli"], ["cli", "--node", "v1", "--"]):
            with self.subTest(args=args), patch.object(sys, "argv", ["silt-testnet", *args]), \
                    patch.object(launcher, "HOME_DIR") as home, patch.object(sys, "stdout", new_callable=StringIO) as output:
                launcher.main()
                self.assertIn("usage:", output.getvalue())
                home.mkdir.assert_not_called()

    def test_personal_stops_owned_node_when_chain_files_are_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(personal, "DATA", Path(tmp)), patch.object(sys, "argv", ["silt-localnet", "stop"]), \
                 patch.object(personal, "existing", return_value={"State": {"Running": True}}), \
                 patch.object(personal, "load", side_effect=AssertionError("stop tried to load chain")), \
                 patch.object(personal, "docker") as docker, patch("builtins.print"):
                personal.main()
                docker.assert_called_with("stop", "--time", "45", personal.NAME)

    def test_private_stops_owned_node_with_missing_raw_spec(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            meta = directory / "network.json"
            meta.write_text(json.dumps({"instance": "fixture", "port": 19945, "nodes": {"v1": {"container": "silt-private-v1"}}}))
            with patch.object(launcher, "HOME_DIR", directory), patch.object(launcher, "META", meta), \
                 patch.object(launcher, "RAW", directory / "missing-chain.json"), patch.object(launcher.os, "umask"), \
                 patch.object(sys, "argv", ["silt-testnet", "stop", "v1"]), \
                 patch.object(launcher, "inspect") as inspect, patch.object(launcher, "docker") as docker:
                inspect.return_value = {"Config": {"Labels": {launcher.LABEL: "foreign"}}, "State": {"Running": True}}
                with self.assertRaisesRegex(ValueError, "belongs to another network"):
                    launcher.main()
                docker.assert_not_called()
                inspect.return_value["Config"]["Labels"][launcher.LABEL] = "fixture"
                launcher.main()
                docker.assert_called_once_with("stop", "silt-private-v1", timeout=65)


class StartupHistory(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        base = Path(scratch.name)
        self.config, self.volume = base / "launch", base / "data"
        self.config.mkdir()
        self.chains = self.volume / "chain/chains/test"
        self.db = self.chains / "paritydb/full/metadata"
        self.db.parent.mkdir(parents=True)
        self.db.write_bytes(b"fixture")
        self.account = "02" * 32
        self.genesis = "0x" + "01" * 32
        self.anchor = "20:0x" + "03" * 32
        self.state = {
            "raw_sha256": hashlib.sha256(b"spec").hexdigest(),
            "chain_id": "test",
            "nodes": {"v1": {"account": self.account}},
            "genesis": self.genesis,
            "anchor": self.anchor,
            "ready": False,
        }
        self.cmd = [
            "silt-sdk-node",
            "--chain",
            "/launch/chain.json",
            "--base-path",
            "/silt/chain",
            "--validator-key",
            "/silt/cli/accounts/operator/wallet.key",
            "--election-anchor",
            self.anchor,
        ]
        (self.config / "chain.json").write_bytes(b"spec")
        self.write_state()
        (self.config / "v1.json").write_text(json.dumps(self.cmd))
        self.marker = (
            self.chains / "silt-votes" / self.account / (self.genesis[2:] + "-" + self.account + "-closed-v1")
        )
        signer = patch.object(
            entry.subprocess, "check_output", return_value=json.dumps({"account": self.account}).encode()
        )
        self.address = signer.start()
        self.addCleanup(signer.stop)

    def write_state(self):
        (self.config / "network.json").write_text(json.dumps(self.state))

    def check(self):
        return entry.checked_command(self.config, self.volume, "v1")

    def test_interrupted_handoff_cannot_restart_without_original_journal(self):
        self.assertEqual(self.check(), self.cmd)
        with self.assertRaisesRegex(ValueError, "Missing signing history"):
            self.check()
        self.marker.parent.mkdir(parents=True)
        self.marker.write_bytes(bytes.fromhex(self.genesis[2:] + self.account) + bytes(36))
        self.assertEqual(self.check(), self.cmd)

    def test_empty_database_fails_before_start(self):
        self.db.unlink()
        with self.assertRaisesRegex(ValueError, "database"):
            self.check()

    def test_wrong_key_and_spec_fail_before_start(self):
        self.address.return_value = b'{"account":"different"}'
        with self.assertRaisesRegex(ValueError, "signer key differs"):
            self.check()
        (self.config / "chain.json").write_bytes(b"different")
        with self.assertRaisesRegex(ValueError, "specification"):
            self.check()

    def test_previous_ready_installation_requires_existing_marker(self):
        self.state["ready"] = True
        self.write_state()
        with self.assertRaisesRegex(ValueError, "Missing signing history"):
            self.check()
        self.marker.parent.mkdir(parents=True)
        self.marker.write_bytes(bytes(100))
        with self.assertRaisesRegex(ValueError, "Signing history does not match"):
            self.check()


class ObserverPort(unittest.TestCase):
    def setUp(self):
        self.meta = {
            "port": 19945,
            "instance": "fixture",
            "image": "sha256:fixture",
            "endpoint": "http://127.0.0.1:19945",
            "genesis": "0x1",
            "anchor": None,
            "nodes": {"observer": {"container": "silt-private-observer", "ip": "10.1.0.14"}},
        }
        self.peer = launcher.Peer(self.meta, "observer")
        self.info = {
            "Image": "sha256:fixture",
            "Mounts": [
                {"Destination": "/silt", "Name": self.peer.volume},
                {"Destination": "/launch", "RW": False, "Source": str(launcher.HOME_DIR)},
            ],
            "HostConfig": {"PortBindings": {}},
            "State": {"Running": True},
        }

        def owned(meta, kind, name):
            return self.info if kind == "container" else {"Name": self.peer.volume}

        self.ownership = patch.object(launcher, "owned", side_effect=owned)
        self.ownership.start()
        self.addCleanup(self.ownership.stop)

    def test_pq_default_only_enrolls_loopback_peer_routes(self):
        self.meta["transport"] = launcher.tls.PROFILE
        self.meta["nodes"]["v1"] = {"container": "silt-private-v1", "peer_id": "enrolled"}
        self.peer = launcher.Peer(self.meta, "observer")
        options = self.peer.options(mesh=True)
        self.assertEqual(self.peer.port, 9944)
        self.assertIn("--reserved-only", options)
        self.assertNotIn("--rpc-external", options)
        self.assertEqual(options[options.index("--listen-addr")+1], "/ip4/127.0.0.1/tcp/30333")
        self.assertEqual(options[options.index("--reserved-nodes")+1], "/ip4/127.0.0.1/tcp/32000/p2p/enrolled")

    def test_observer_publish_matches_sdk_listen_port_and_pinned_wallet_url(self):
        self.info["HostConfig"]["PortBindings"] = {"9944/tcp": [{"HostIp": "127.0.0.1", "HostPort": "19945"}]}
        with patch.object(launcher, "docker") as docker:
            self.peer.ensure_container()
        calls = [call.args for call in docker.call_args_list]
        creation = next(cmd for cmd in calls if cmd[0] == "create")
        self.assertEqual(creation[creation.index("-p") + 1], "127.0.0.1:19945:19945")
        self.assertIn("type=volume,source=silt-private-observer-data,target=/silt", creation)
        self.assertFalse(any(cmd[:2] == ("volume", "rm") for cmd in calls))
        options = self.peer.options()
        self.assertEqual(options[options.index("--rpc-port") + 1], "19945")
        self.assertEqual(options[options.index("--rpc-methods") + 1], "safe")
        with patch.object(launcher, "wallet_rpc", return_value="0x1") as rpc:
            launcher.verify_wallet_endpoint(self.meta)
            rpc.assert_called_once_with(self.meta["endpoint"], "chain_getBlockHash", [0])

    def test_unexpected_image_or_external_binding_is_rejected_without_changes(self):
        with patch.object(launcher, "docker") as docker:
            self.info["HostConfig"]["PortBindings"] = {
                "19945/tcp": [{"HostIp": "0.0.0.0", "HostPort": "19945"}]
            }
            with self.assertRaisesRegex(ValueError, "Unexpected host port"):
                self.peer.ensure_container()
            self.info["Image"] = "another"
            with self.assertRaisesRegex(ValueError, "image or storage"):
                self.peer.ensure_container()
            docker.assert_not_called()


if __name__ == "__main__":
    unittest.main()
