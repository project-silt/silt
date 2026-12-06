"""Sync two isolated Silt nodes over enrolled ML-DSA peer and relay sessions."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import tempfile

from sdk_docker import ROOT, docker, wait
from sdk_pq_public_network import BOOT, RELAY, ORIGIN, VALIDATOR, config
from sdk_relay_tunnel import command

IMAGE = "sha256:9f05df601fc9ef2c92ea034426c8491035f9b5df58a1d2ff33f428d7d0f4b64d"
CODE = "0x0d71bb6c8867b614efd610f17d24dec23c0520d3a2e97fa304afffdc7489c119"


def exercise(home, parameters, raw_spec=None, seed_db=None, lifecycle=None, *, image=IMAGE, code=CODE):
    proxy = docker("image", "inspect", "-f", "{{.Id}}", "silt-test:transport")
    ssh = docker("image", "inspect", "-f", "{{.Id}}", "silt-test:relay-ssh-local")
    name = "silt-pq-sync-" + secrets.token_hex(5)
    for host in (BOOT, RELAY, ORIGIN, VALIDATOR):
        command("openssl", "req", "-x509", "-newkey", "ML-DSA-65", "-noenc", "-days", "1",
                "-subj", "/CN=" + host, "-addext", "subjectAltName=DNS:" + host,
                "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature",
                "-keyout", home / (host + ".key"), "-out", home / (host + ".pem"))
    for key in ("client", "sshd"):
        command("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", home / key)
    (home / "authorized").write_text('from="127.0.0.1",restrict,port-forwarding,permitlisten="127.0.0.1:13033" '
                                     + (home / "client.pub").read_text())
    (home / "known").write_text(RELAY + " " + (home / "sshd.pub").read_text())
    raw = home / "raw"
    if raw_spec:
        raw.write_bytes(raw_spec.read_bytes())
    else:
        raw.write_text(docker("run", "--rm", "--network", "none", "--pull=never", "-i", image, "silt-sdk-node",
                              "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm", "/usr/local/share/silt/runtime.wasm",
                              input_text=parameters.read_text()))
    with ExitStack() as cleanup:
        docker("network", "create", "--internal", name)
        cleanup.callback(docker, "network", "rm", name)

        def volume(role, path):
            identifier = name + "-" + role
            docker("volume", "create", identifier)
            cleanup.callback(docker, "volume", "rm", identifier)
            return ["-v", identifier + ":" + path]

        link = volume("link", "/run/silt-link")
        dial = volume("dial", "/run/silt-dial")

        def start(role, ns, options, image, *args):
            cname = name + "-" + role
            docker("run", "--pull=never", "-d", "--name", cname, "--network", ns, *options, image, *args)
            cleanup.callback(docker, "rm", "-f", cname)
            return cname

        def gateway(role, ns, sockets, *, host=None, identity=None, trusted=None):
            folder = home / role
            folder.mkdir()
            if identity:
                (folder / "identity.pem").write_bytes((home / (identity + ".pem")).read_bytes() +
                                                       (home / (identity + ".key")).read_bytes())
            if trusted:
                (folder / "remote.pem").write_bytes((home / (trusted + ".pem")).read_bytes())
            (folder / "gateway.cfg").write_text(config(role, host))
            return start(role, "container:" + ns, [*sockets, "-v", f"{folder}:/link:ro"], proxy,
                         "haproxy", "-C", "/link", "-db", "-f", "/link/gateway.cfg")

        def rpc(node, method, *params):
            script = ("import json,sys,urllib.request;req=urllib.request.Request('http://127.0.0.1:9944',"
                      "data=sys.argv[1].encode(),headers={'Content-Type':'application/json'});"
                      "print(json.dumps(json.load(urllib.request.urlopen(req,timeout=3))['result']))")
            return json.loads(docker("exec", node, "python3", "-c", script,
                              json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params))))

        flags = ["silt-sdk-node", "--chain", "/raw", "--base-path", "/tmp/node", "--no-telemetry", "--no-mdns",
                 "--listen-addr", "/ip4/127.0.0.1/tcp/30333", "--no-prometheus"]
        # Both P2P stacks are unrouted. Only the gateways have a network interface.
        node_mounts = ["-v", f"{raw}:/raw:ro"]
        seed_mounts = list(node_mounts)
        if lifecycle:
            if lifecycle["runtimeCodeHash"] != code or lifecycle["nodeImage"] != image:
                raise ValueError("lifecycle receipt identifies a different node or runtime")
            # Import chain state only. The newly started seed is an observer.
            db_dir = home / "observer-db"
            shutil.copytree(seed_db, db_dir)
            chain_id = json.loads(raw.read_text())["id"]
            if chain_id != "silt-sdk-testnet":
                raise ValueError("expected the disposable lifecycle chain")
            seed_mounts += ["-v", f"{db_dir}:/tmp/node/chains/{chain_id}/paritydb"]
            flags.extend(["--database", "paritydb", "--blocks-pruning", "archive", "--state-pruning", "archive",
                          "--election-anchor", lifecycle["bootstrap"]["anchor"]])
            mining = []
        else:
            mining = ["--mine-to", "5GwWXehDKRCMM2cG8CfvZyYpsqXzcrdqF8vir7d7HKhWHTpT", "--mine-until", "4"]
        seed = start("seed", "none", seed_mounts, image, *flags, *mining)
        peer = wait("seed identity", lambda: rpc(seed, "system_localPeerId"))
        genesis = rpc(seed, "chain_getBlockHash", 0)
        assert rpc(seed, "state_getStorageHash", "0x3a636f6465", genesis) == code
        if lifecycle and genesis != lifecycle["genesis"]:
            raise ValueError("chain snapshot has a different genesis")
        gateway("enrolled-peer-origin", seed, link, identity=BOOT, trusted=VALIDATOR)
        edge = start("edge", name, ["--network-alias", BOOT, "--network-alias", RELAY,
                     "-v", f"{home/'sshd'}:/sshd:ro", "-v", f"{home/'authorized'}:/authorized:ro"], ssh, "sh", "-ec",
                     "mkdir -p /run/sshd && exec /usr/sbin/sshd -De -h /sshd -o ListenAddress=127.0.0.1 -o PasswordAuthentication=no "
                     "-o PermitRootLogin=prohibit-password -o AuthorizedKeysFile=/authorized -o StrictModes=no "
                     "-o AllowTcpForwarding=remote")
        start("forward", "container:" + edge, ["-v", f"{ROOT/'packages/mainnet/relay-public.cfg'}:/cfg:ro"],
              proxy, "haproxy", "-db", "-f", "/cfg")
        gateway("relay", edge, [], identity=RELAY, trusted=ORIGIN)
        outbound = start("outbound", name, [], ssh, "sleep", "900")
        gateway("tunnel", outbound, [], host=RELAY, identity=ORIGIN, trusted=RELAY)
        tunnel = start("ssh", "container:" + outbound, [*link, "-v", f"{home/'client'}:/client:ro",
                       "-v", f"{home/'known'}:/known:ro"], ssh, "ssh", "-F", "/dev/null", "-nNT",
                       "-o", "HostKeyAlias="+RELAY, "-o", "UserKnownHostsFile=/known", "-o", "StrictHostKeyChecking=yes",
                       "-o", "ExitOnForwardFailure=yes", "-o", "BatchMode=yes", "-o", "ConnectionAttempts=8",
                       "-p", "12222", "-i", "/client", "-R", "127.0.0.1:13033:/run/silt-link/peer.sock", "root@127.0.0.1")
        incoming = start("joining-dialer", name, [], proxy, "sleep", "900")
        gateway("enrolled-peer-dial", incoming, dial, host=BOOT, trusted=BOOT, identity=VALIDATOR)
        side = start("joining-loopback", "none", [], proxy, "sleep", "900")
        gateway("node-peer-dial", side, dial)
        follower = start("follower", "container:"+side, ["-v", f"{raw}:/raw:ro"], image, *flags, "--reserved-only",
                         "--reserved-nodes", "/ip4/127.0.0.1/tcp/30335/p2p/"+peer)
        block = wait("fourth mined block", lambda: rpc(seed, "chain_getBlockHash", 4), 120)
        wait("authenticated peer synchronized", lambda: rpc(follower, "chain_getBlockHash", 4) == block, 120)
        assert rpc(follower, "chain_getBlockHash", 0) == genesis
        assert rpc(follower, "state_getStorageHash", "0x3a636f6465", block) == code
        payout = None
        if lifecycle:
            expected = lifecycle["firstPayouts"]["firstSettlementPayingScoredMiner"]
            seed_header = rpc(seed, "chain_getHeader", expected)
            height = int(seed_header["number"], 16)
            def finalized():
                tip = rpc(follower, "chain_getFinalizedHead")
                tip_height = int(rpc(follower, "chain_getHeader", tip)["number"], 16)
                return tip if tip_height >= height else None
            tip = wait("cold observer finalizes the scored payout", finalized, 180)
            assert rpc(follower, "chain_getBlockHash", height) == expected
            assert rpc(follower, "chain_getHeader", expected) == seed_header
            assert rpc(follower, "state_getStorageHash", "0x3a636f6465", expected) == code
            def codec(verb, data):
                return json.loads(docker("exec", "-i", follower, "silt-wallet", verb, input_text=json.dumps(data)))
            query = codec("query-encode", {"SubnetEpoch": {"asset": list(b"JOURNEY")}})
            result = codec("query-decode", rpc(follower, "state_call", "SiltApi_holder_query", query, expected))
            settlement = result["SubnetEpoch"]["last"]
            saved = next(s for s in lifecycle["chronologicalSettlements"] if s["block"] == expected)
            assert settlement["issued"] == saved["issued"] and settlement["through"] == saved["through"]
            assert settlement["owner_reward"] == saved["ownerReward"]
            assert saved["miner"]["mining"] > 0 and saved["validator"]["dividend"] > 0
            neurons = codec("query-encode", {"Neurons": {"asset": list(b"JOURNEY")}})
            roster = codec("query-decode", rpc(follower, "state_call", "SiltApi_holder_query", neurons, expected))["Neurons"]
            miner = roster[lifecycle["work"]["minerUid"]]["account"]
            validator = roster[lifecycle["work"]["graderUid"]]["account"]
            amounts = {tuple(who): (credit, dividend) for who, credit, dividend in settlement["payouts"]}
            assert amounts[tuple(miner)][0] == saved["miner"]["mining"]
            assert amounts[tuple(validator)][1] == saved["validator"]["dividend"]
            payout = dict(block=expected, height=height, finalizedHead=tip, stateRoot=seed_header["stateRoot"],
                          verifiedEpochThrough=settlement["through"], issued=settlement["issued"],
                          minerCredit=amounts[tuple(miner)][0], validatorDividend=amounts[tuple(validator)][1],
                          ownerReward=settlement["owner_reward"], payouts=settlement["payouts"])
        assert peer in [row["peerId"] for row in rpc(follower, "system_peers")]
        # Prove SSH is inaccessible from the network while that same SSH server
        # is carrying a real, synchronized native peer through its mTLS gateway.
        direct_ssh = subprocess.run(
            ["docker", "exec", outbound, "ssh-keyscan", "-T", "3", "-p", "22", RELAY],
            capture_output=True, timeout=8,
        )
        if direct_ssh.returncode != 1 or direct_ssh.stdout.strip():
            raise RuntimeError("the relay must keep its SSH listener private")
        probe = start("tls-check", name, ["-v", f"{home}:/fixture:ro"], proxy, "sleep", "900")

        def handshake(host, port, client, options=(), expected=None):
            files = (["-cert", "/fixture/"+client+".pem", "-key", "/fixture/"+client+".key"] if client else [])
            result = subprocess.run(["docker","exec","-i",probe,"openssl","s_client","-brief","-tls1_3",
                               "-verify_return_error","-verify_hostname",host,"-CAfile","/fixture/"+host+".pem",
                               "-connect",f"{host}:{port}",*files,*options], input=b"", capture_output=True, timeout=15)
            output = result.stderr.decode().lower()
            if expected is None:
                if result.returncode or not all(k in output for k in ("verification: ok","mldsa65","x25519mlkem768")):
                    raise RuntimeError("incomplete authenticated handshake: "+output)
            elif expected not in output:
                raise RuntimeError("missing "+expected+": "+output)

        for host, port, client in [(BOOT,30333,VALIDATOR),(RELAY,30443,ORIGIN)]:
            handshake(host, port, client)
            handshake(host, port, client, ["-groups","X25519"], "handshake failure")
            handshake(host, port, client, ["-sigalgs","ecdsa_secp256r1_sha256"], "handshake failure")
            handshake(host, port, client, ["-verify_hostname","incorrect.silt.test"], "hostname mismatch")
            handshake(host, port, client, ["-CAfile","/fixture/"+client+".pem"], "self-signed")
            # Keep the stream open to receive the server's TLS 1.3 client-auth alert.
            handshake(host, port, None, ["-ign_eof"], "certificate required")
            handshake(host, port, BOOT if client == ORIGIN else ORIGIN, ["-ign_eof"], "unknown ca")
        docker("stop","-t","1",tunnel)
        wait("relay stop disconnects the actual native peer",lambda: not rpc(follower,"system_peers"),45)
        docker("start",tunnel)
        wait("native peer authenticated again",lambda: peer in [p["peerId"] for p in rpc(follower,"system_peers")],100)
        return dict(image=image, runtimeCodeHash=code, genesis=genesis, synchronizedBlock4=block, seedPeerId=peer,
                    tls="TLS 1.3 / X25519MLKEM768 / ML-DSA-65", containersWithPublicPorts=0,
                    nodeNetwork="isolated loopback for both nodes", peerAndRelayMutualTLS=True, reconnected=True,
                    directSshListenerUnavailable=True,
                    rejectedOnBoth=["wrong hostname","wrong server pin","classical key agreement","classical signatures",
                                    "missing client identity","unenrolled client identity"],
                    transportImage=proxy, sshImage=ssh, **({"coldObserverPayout": payout} if payout else {}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--parameters",type=Path, default=ROOT/"packages/silt-testnet/sdk-testnet-spec.json")
    parser.add_argument("--raw-spec", type=Path, help="reuse the lifecycle rehearsal genesis")
    parser.add_argument("--seed-db", type=Path, help="clean ParityDB from the completed practice lifecycle")
    parser.add_argument("--lifecycle", type=Path, help="receipt for the exported database")
    parser.add_argument("--image", help="immutable Silt node image ID, paired with --runtime-code-hash")
    parser.add_argument("--runtime-code-hash", help="Blake2 hash of the expected on-chain Wasm")
    parser.add_argument("--output",type=Path)
    args = parser.parse_args()
    if bool(args.image) != bool(args.runtime_code_hash):
        parser.error("provide the node image and runtime code hash together")
    if args.image:
        if not (re.fullmatch(r"sha256:[0-9a-f]{64}", args.image)
                and re.fullmatch(r"0x[0-9a-f]{64}", args.runtime_code_hash)):
            parser.error("expected immutable 32-byte image and runtime hashes")
    if bool(args.seed_db) != bool(args.lifecycle) or (args.seed_db and not args.raw_spec):
        parser.error("cold replay requires --seed-db, --lifecycle and --raw-spec together")
    lifecycle = json.loads(args.lifecycle.read_text()) if args.lifecycle else None
    with tempfile.TemporaryDirectory(prefix="silt-sync-") as directory:
        report = exercise(Path(directory).resolve(), args.parameters, args.raw_spec, args.seed_db,
                          lifecycle, image=args.image or IMAGE, code=args.runtime_code_hash or CODE)
        result = json.dumps(report, indent=2) + "\n"
    if args.output:
        args.output.write_text(result)
    print(result, end="")
