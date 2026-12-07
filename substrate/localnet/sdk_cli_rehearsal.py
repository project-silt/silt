"""Exercise the user-facing siltcli on five local SDK nodes through the mining handoff."""

import argparse
import hashlib
import json
import secrets
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path

from sdk_docker import CLIENTS, DATA, RAW, REWARD, ROOT, RPC, Node, boot_network, common_hash, docker, parallel, require, wait
from sdk_cli_nominator import verify_nominator

CLI = CLIENTS + "/siltcli"
CLIENT_FILES = ("siltcli", "silt_cli_status.py", "sdk_wallet.py", "sdk_custody.py", "silt_nominations.py", "silt_rewards.py", "silt_subnet.py", "silt_market_pages.py")
CLI_HOME = DATA + "/cli"
RECEIVE_HOME = DATA + "/receive-only"
BOND = 150_000_000


class Operator(Node):
    def __init__(self, *args, packaged=False):
        self.packaged = packaged
        super().__init__(*args)

    def cli_args(self, *, as_json=True, home=CLI_HOME):
        args = ["siltcli" if self.packaged else CLI, "--home", home, "--account", "operator", "--rpc", RPC]
        if self.genesis:
            args += ["--genesis", self.genesis]
        if as_json:
            args.append("--json")
        return args

    def cli(self, *args, as_json=True, timeout=90):
        response = self.inside(*self.cli_args(as_json=as_json), *args, timeout=timeout)
        return json.loads(response) if as_json else response

    def create_wallet(self):
        if not self.packaged:
            for name in CLIENT_FILES:
                docker("cp", ROOT / "substrate/clients" / name, f"{self.name}:{CLIENTS}/{name}")
        ident = self.cli("wallet", "create", *self.disposable_wallet_args(self.cli_args()[0]))
        shown = self.cli("wallet", "show")
        require((ident["address"], ident["account"]) == (shown["address"], shown["account"]),
                "siltcli wallet show disagrees with the generated wallet")
        payout = "/accounts/operator"
        self.inside("mkdir", "-p", RECEIVE_HOME + payout)
        self.inside("cp", CLI_HOME + payout + "/account.json", RECEIVE_HOME + payout + "/account.json")
        self.inside("test", "!", "-e", RECEIVE_HOME + payout + "/wallet.key")
        return ident

    def command(self, mining_until):
        if self.genesis is None:
            return ["silt-sdk-node", "--chain", RAW, "--base-path", DATA + "/chain", *self.network_options()]
        mining = mining_until is not None or (self.index == 0 and self.anchor is not None)
        public_payout = mining and self.anchor is None
        args = [*self.cli_args(as_json=False, home=RECEIVE_HOME if public_payout else CLI_HOME),
                "mine" if mining else "validate", "--chain", RAW,
                "--base-path", DATA + "/chain"]
        if mining and not public_payout:
            args.append("--as-validator")
        if self.anchor:
            args.extend(["--election-anchor", self.anchor])
        node_options = self.network_options()
        if mining_until is not None:
            node_options.extend(["--mine-until", str(mining_until)])
        return [*args, "--", *node_options]


def client_hashes():
    return {name: hashlib.sha256((ROOT / "substrate/clients" / name).read_bytes()).hexdigest()
            for name in CLIENT_FILES}


def pending_bonds(nodes):
    # The clients wait for mined receipts while the height-capped nodes hold at block 12.
    # Collect each different signed transaction before resuming mining on the fifth node.
    pending = {}
    for node in nodes:
        for encoded in node.rpc("author_pendingExtrinsics"):
            if isinstance(encoded, list):
                encoded = "0x" + bytes(encoded).hex()
            raw = bytes.fromhex(encoded.removeprefix("0x"))
            pending["0x" + hashlib.blake2b(raw, digest_size=32).hexdigest()] = encoded
    return pending if len(pending) == len(nodes) else None


def journal_view(node):
    # Sample this disposable signer's actual files. Only sizes/heights/public hashes leave the container.
    inspect = """import json,sys
from pathlib import Path
genesis, account = sys.argv[1:]
dirs = list(Path('/silt/chain').glob('chains/*/silt-votes/' + account))
if len(dirs) != 1: raise ValueError('expected one signer directory')
prefix = genesis.removeprefix('0x') + '-' + account + '-'
marker = (dirs[0] / (prefix + 'closed-v1')).read_bytes()
if len(marker) != 100 or marker[:32].hex() != genesis[2:] or marker[32:64].hex() != account:
    raise ValueError('journal marker has wrong chain or signer')
rows = {int(p.stem[len(prefix):]):p.stat().st_size for p in dirs[0].glob(prefix+'*.checkpoint')}
print(json.dumps(dict(floor=int.from_bytes(marker[64:68],'little'),block='0x'+marker[68:].hex(),rows=rows)))
"""
    view = json.loads(node.inside("python3", "-c", inspect, node.genesis, node.account))
    view["rows"] = {int(h): size for h, size in view["rows"].items()}
    require(view["rows"] and min(view["rows"]) > view["floor"], "a closed height remains in the signing journal")
    return view


def verify_journal(signer, observer):
    wait("first retained journal batch", lambda: signer.final() >= 91, 360)
    before = journal_view(signer)
    require(before["floor"] >= 32 and before["floor"] < 64, "expected the first compaction marker")
    wait("second retained journal batch", lambda: signer.final() >= 99, 160)
    after = journal_view(signer)
    require(after["floor"] >= before["floor"] + 32, "second compaction did not advance")
    removed = {h: n for h, n in before["rows"].items() if h <= after["floor"]}
    require(removed and not set(removed).intersection(after["rows"]), "older vote files remained on disk")
    for view in (before, after):
        require(observer.rpc("chain_getBlockHash", view["floor"]) == view["block"], "journal marker is off chain")
    restart_height = signer.final()
    signer.restart()
    # The old process could have voted once above its last finalized height.
    # Require two subsequent heights beyond the highest head seen on reopening.
    reopened = max(signer.best(), observer.best())

    def signed_after_restart():
        status = signer.cli("status")
        last = status["signing"]["lastObservedHeight"]
        return status if last and last > reopened + 1 and status["account"]["elected"] else None

    status = wait("fresh finalized signature after restarting the compacted signer", signed_after_restart, 180)
    observed = status["signing"]["lastObservedHeight"]
    wait("observer verified restarted signing height", lambda: observer.final() >= observed)
    block = common_hash([signer, observer], observed)
    require(block, "signer and independent observer disagree after restart")
    proofs = observer.rpc("chain_getBlock", block)["justifications"]
    proof_bytes = sum(len(bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data))
                      for _engine, data in proofs)
    require(proof_bytes > 0, "observer lacks the finalized proof body used by the SDK")
    db_kib = signer.inside("python3", "-c", """from pathlib import Path
from subprocess import check_output
db, = Path('/silt/chain/chains').glob('*/paritydb')
print(int(check_output(['du','-sk',db]).split()[0]))""")
    return {
        "before": {"floor": before["floor"], "hash": before["block"], "files": len(before["rows"]),
                   "checkpointBytes": sum(before["rows"].values())},
        "after": {"floor": after["floor"], "hash": after["block"], "files": len(after["rows"]),
                  "checkpointBytes": sum(after["rows"].values())},
        "observedRemovedHeights": sorted(removed), "observedRemovedCheckpointBytes": sum(removed.values()),
        "restartAtOrAfterHeight": restart_height, "reopenedHeadHeight": reopened, "subsequentSigningHeight": observed,
        "subsequentSigningHash": block, "observedPhases": status["signing"]["phases"],
        "observedJustificationPayloadBytes": proof_bytes, "sampleArchiveDatabaseAllocatedKiB": int(db_kib),
    }


def verify_bounded_history(signer, observer, old_block):
    wait("block 33 outside the signer's body history", lambda: min(signer.final(), observer.final()) >= 71, 260)
    header = observer.rpc("chain_getHeader", old_block)
    require(signer.rpc("chain_getHeader", old_block) == header and int(header["number"], 16) == 33,
            "pruned signer disagrees on the old finalized header")
    require(signer.rpc("chain_getBlock", old_block) is None, "signer still serves the old block body")
    retained = observer.rpc("chain_getBlock", old_block)
    require(retained and retained["block"]["header"] == header and retained["justifications"],
            "archive observer lacks the old body or finality proof")
    # Block bodies and storage snapshots have separate pruning rules. Probe the known on-chain
    # System.Number storage item at height 33, since the SDK can retain additional recent state.
    number_key = "0x26aa394eea5630e07c48ae0c9558cef702a5c1b19ab7a04f536c519aca4983ac"
    original_number = observer.rpc("state_getStorage", number_key, old_block)
    require(original_number == "0x21000000", "archive did not return block 33's storage")
    try:
        historical = signer.rpc("state_getStorage", number_key, old_block)
    except RuntimeError as err:
        if not any(x in str(err).lower() for x in ("discarded", "pruned", "unknownblock", "unknown block")):
            raise
        historical = None
    require(historical is None or historical == original_number, "unexpected historical state response")
    status = signer.cli("status")
    evidence = status["signing"]
    require(status["phase"] == "PoS" and status["account"]["elected"] and evidence["observed"] and
            evidence["lastObservedHeight"] >= 67, "bounded validator lacks a recent finalized signature")
    height = status["finalized"]["height"]
    wait("archive caught up to signer's observed head", lambda: observer.final() >= height)
    recent = common_hash([signer, observer], height)
    require(recent == status["finalized"]["hash"], "pruned signer and archive disagree on the recent finalized hash")
    body = signer.rpc("chain_getBlock", recent)
    require(body and body["justifications"] and body["block"]["header"] == observer.rpc("chain_getHeader", recent),
            "pruned signer lost the recent body or finality proof")
    size = sum(len(bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data))
               for _engine, data in retained["justifications"])
    return {"signerBlocksPruning": signer.blocks_pruning, "signerStatePruning": signer.state_pruning,
            "archiveBlocksPruning": observer.blocks_pruning, "archiveStatePruning": observer.state_pruning,
            "oldHeight": 33, "oldHash": old_block, "oldHeaderOnBoth": True, "oldBodyOnSigner": False,
            "oldBodyOnArchive": True, "oldArchiveJustificationPayloadBytes": size,
            "oldSystemNumberOnSigner": historical, "oldSystemNumberOnArchive": original_number,
            "recentHeight": height, "recentHash": recent, "recentBodyAndJustificationOnSigner": True,
            "lastObservedSigningHeight": evidence["lastObservedHeight"], "observedPhases": evidence["phases"]}


def run(image, temporary, packaged, verify_retention, bounded_history, nominator_flow=False, after_handoff=None,
        runtime_wasm="/usr/local/share/silt/runtime.wasm", packaged_hashes=None):
    image = json.loads(docker("image", "inspect", image))[0]["Id"]
    parameters = ROOT / "packages/silt-testnet/sdk-testnet-spec.json"
    raw = temporary / "raw.json"
    raw.write_text(docker("run", "--rm", "--network", "none", "--mount",
                          f"type=bind,source={parameters},target=/parameters.json,readonly", image,
                          "silt-sdk-node", "build-spec", "--parameters", "/parameters.json",
                          "--runtime-wasm", runtime_wasm, timeout=150) + "\n")
    report = {"scope": "Five disposable nodes on one local Docker host.",
              "clientSource": "packaged executables and clients" if packaged else "checkout clients over the specified image",
              "image": image, "clientSha256": packaged_hashes if packaged_hashes is not None else client_hashes(),
              "rawSpecSha256": hashlib.sha256(raw.read_bytes()).hexdigest()}
    run_id = "silt-cli-" + secrets.token_hex(5)
    with ExitStack() as stack:
        label = "org.silt.localnet.run=" + run_id
        networks, subnets = boot_network(stack, run_id, label)
        common = (run_id, image, stack, networks, subnets, raw, label)
        operators = [Operator(i, *common, packaged=packaged) for i in range(4)]
        if bounded_history:
            operators[0].state_pruning = operators[0].blocks_pruning = "32"
        observer = Node(4, *common)
        nodes = [*operators, observer]
        installed = operators[0].inside("sha256sum", *[CLIENTS + "/" + n for n in CLIENT_FILES]).splitlines()
        require({Path(p).name: h for h, p in (s.split() for s in installed)} == report["clientSha256"],
                "executed CLI client files differ from the expected release or checkout")
        parallel(nodes, lambda n: n.start())
        genesis = common_hash(nodes, 0)
        require(genesis, "peers started on different chains")
        for node in nodes:
            node.genesis = genesis
            node.peers = [p for p in nodes if p is not node]
        report.update(genesis=genesis, wallets=[n.address for n in operators])
        parallel(nodes, lambda n: n.restart())
        wait("full peer set", lambda: all(n.rpc("system_health")["peers"] >= 4 for n in nodes))
        first = operators[0]
        for i, node in enumerate(operators, 1):
            target = i * 3
            node.restart(target)
            wait("all peers saw the mined rewards", lambda: common_hash(nodes, target), 240)
            if i == 1:
                before = first.cli("status")
                require(first.cli("election") == {"anchor": None, "genesis": genesis}, "unexpected pre-election anchor")
                require(before["phase"] == "PoW" and not before["account"]["elected"] and
                        before["account"]["bondedGrains"] == 0 and not before["signing"]["observed"],
                        "fresh miner shows unexpected phase, bond, election or signing")
                require(before["account"]["freeGrains"] + before["account"]["immatureGrains"] == target * REWARD,
                        "miner did not receive its three canonical block rewards")
                report["mining"] = {"status": before, "display": first.cli("status", as_json=False),
                                    "miningWalletFiles": ["account.json"]}
        print("Four CLI wallets mined three canonical blocks each.", flush=True)
        with ThreadPoolExecutor(max_workers=len(operators)) as pool:
            futures = [pool.submit(n.cli, "bond", "0.15", "--mined", timeout=240) for n in operators]
            pending = wait("four distinct signed CLI bonds", lambda: pending_bonds(operators), 45)
            observer.address = first.address
            observer.restart(20)
            for key, encoded in pending.items():
                try:
                    require(observer.rpc("author_submitExtrinsic", encoded) == key, "wrong bond extrinsic hash")
                except RuntimeError as e:
                    if not any(word in str(e).lower() for word in ("already", "stale", "duplicate")):
                        raise
            results = [f.result() for f in futures]
        wait("shared block 20", lambda: common_hash(nodes, 20), 240)
        manifests = parallel(nodes, lambda n: n.rpc("silt_electionManifest"))
        manifest = manifests[0]
        require(manifest and all(m == manifest for m in manifests) and manifest["height"] == 20 and
                manifest["genesis"] == genesis, "nodes did not derive the same first funded election")
        require({bytes(key).hex(): amount for key, amount in manifest["committee"]} ==
                {n.account: BOND for n in operators}, "elected balances differ from the four CLI bonds")
        supplied = first.cli("election")
        require(supplied == {**manifest, "anchor": f"20:{manifest['hash']}"}, "CLI election differs from the node manifest")
        report["electionAnchor"] = supplied["anchor"]
        elected = first.cli("status")
        require(elected["phase"] == "PoW" and elected["account"]["elected"] and
                elected["account"]["bondedGrains"] == BOND and not elected["signing"]["observed"],
                "first funded election should show an elected signer awaiting its first certificate")
        report["electedDuringMining"] = {"status": elected, "display": first.cli("status", as_json=False)}
        report["bonds"] = []
        for node, result in zip(operators, results):
            fee = result["fee_grains"]
            require(result["extrinsic_hash"] in pending and result["state"] == "mined" and
                    not result["finalized"] and result["bond_grains"] == BOND and fee == 1_000_000,
                    "CLI bond did not report its expected provisional inclusion")
            receipt = observer.query({"Receipt": {"tx": list(bytes.fromhex(result["tx_id"]))}}, result["block"])
            require(receipt == result["receipt"] and receipt["account"] == list(bytes.fromhex(node.account)) and
                    receipt["fee"] == fee and receipt["error"] is None, "observer disagreed with the bond receipt")
            report["bonds"].append({k: result[k] for k in ("state", "height", "block", "extrinsic_hash", "tx_id", "bond_grains", "fee_grains")})
        print("Four signed CLI bonds returned provisional receipts. All five nodes agreed on the election.", flush=True)
        for node in nodes:
            node.anchor = report["electionAnchor"]
        parallel(nodes, lambda n: n.restart())
        wait("first finalized PoS blocks across all five nodes", lambda: all(n.final() >= 34 for n in nodes), 280)

        def signed_status():
            status = first.cli("status")
            return status if status["phase"] == "PoS" and status["signing"]["observed"] and status["signing"]["lastObservedHeight"] >= 33 else None

        after = wait("on-chain evidence of this account signing after the switch", signed_status, 130)
        require(after["account"]["elected"] and after["account"]["bondedGrains"] == BOND,
                "bond and elected identity differ after the switch")
        report["staking"] = {"status": after, "display": first.cli("status", as_json=False)}
        signed_height = after["signing"]["lastObservedHeight"]
        require(common_hash(nodes, signed_height), "peers disagree at observed signature height")
        mined, staked = common_hash(nodes, 32), common_hash(nodes, 33)
        require(mined and staked and observer.rpc("chain_getHeader", staked)["parentHash"] == mined,
                "first PoS block has the wrong mined parent")
        before_supply, after_supply = observer.query("Supply", mined), observer.query("Supply", staked)
        require(before_supply["pow"] == after_supply["pow"] == 32 * REWARD and before_supply["pos"] == 0 and
                after_supply["pos"] == REWARD, "handoff paid the wrong subsidy")
        report["handoff"] = {"minedHeight": 32, "minedHash": mined, "stakingHeight": 33,
                             "stakingHash": staked, "powIssuedGrains": before_supply["pow"],
                             "firstPosIssuedGrains": after_supply["pos"], "agreeingNodes": len(nodes)}
        if nominator_flow:
            report["nominator"] = verify_nominator(stack, label, image, operators, observer)
        if after_handoff:
            report["subnetStaking"] = after_handoff(operators, observer)
        if verify_retention:
            report["signingJournal"] = verify_journal(first, observer)
        if bounded_history:
            report["boundedHistory"] = verify_bounded_history(first, observer, staked)
        return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="locally built Silt SDK Docker image tag or digest")
    parser.add_argument("--output", required=True, type=Path, help="fresh path for the public CLI evidence")
    parser.add_argument("--packaged", action="store_true", help="only run clients installed in the specified image")
    parser.add_argument("--verify-retention", action="store_true",
                        help="test two journal retention advances and a signing restart using the packaged image")
    parser.add_argument("--bounded-history", action="store_true",
                        help="test one packaged signer with a 32-block history window alongside archive peers")
    parser.add_argument("--nominator-flow", action="store_true",
                        help="stake with an elected validator, reconcile earnings, unbond and withdraw using a separate CLI wallet")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh evidence file")
    with tempfile.TemporaryDirectory(prefix="silt-cli-rehearsal-") as directory:
        packaged = args.packaged or args.verify_retention or args.bounded_history or args.nominator_flow
        report = run(args.image, Path(directory), packaged, args.verify_retention, args.bounded_history, args.nominator_flow)
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(report["mining"]["display"], report["staking"]["display"], sep="\n\n")
    print(json.dumps(report["handoff"]))


if __name__ == "__main__":
    main()
