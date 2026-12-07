"""Run one upgraded and three legacy Silt validators with the same fresh v33 state."""
import argparse
import hashlib
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    parser.add_argument("--old", required=True, help="existing operator image")
    parser.add_argument("--new", required=True, help="upgraded operator image")
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--observer", choices=("old", "new"), default="old",
                        help="choose the observer binary independently of the four validators")
    parser.add_argument("--observer-offline-blocks", type=int, default=0, metavar="N",
                        help="stop the observer for at least N finalized blocks before submitting transfers (0–16)")
    parser.add_argument("--max-transfers", type=int, default=24)
    args = parser.parse_args()
    if not 4 <= args.max_transfers <= 80:
        parser.error("choose 4–80 transfers")
    if not 0 <= args.observer_offline_blocks <= 16:
        parser.error("choose 0–16 offline observer blocks")
    localnet = args.repo.resolve() / "substrate/localnet"
    sys.path[:0] = [str(localnet / "cadence_rehearsal"), str(localnet), str(localnet.parent / "clients")]
    import sdk_funded_localnet as fixture
    from sdk_docker import CLIENTS, REWARD, STOP, docker, parallel, require
    from sdk_wallet import extrinsic_bytes, local
    from run import image_facts
    from missed_turn import agree, certificate, shared_slot
    from checks import digest
    old = image_facts(args.old)
    new = image_facts(args.new)
    require(old["hostSha256"] != new["hostSha256"], "expected distinct node binaries")
    require(old["wasmSha256"] == new["wasmSha256"], "compatibility requires identical runtime Wasm")
    if args.output.exists():
        parser.error("use a fresh report path")
    node_class = fixture.Node

    expected = [new, old, old, old, new if args.observer == "new" else old]

    def mixed(index, run_name, image, *positionals, **kwargs):
        chosen = expected[index]
        return node_class(index, run_name, chosen["image"], *positionals, **kwargs)

    report = dict(images={"old": old, "new": new}, scope="fresh four-validator Docker localnet; all online",
                  transfers=[], newLeader=None, oldLeader=None)
    try:
        with tempfile.TemporaryDirectory(prefix="silt-operator-mixed-") as tmp, patch.object(fixture, "Node", mixed):
            home = Path(tmp) / "network"
            with fixture.launch_funded_localnet(home, new["image"], args.wallet.resolve(), expected_version=33) as (chain, owner, meta):
                nodes = [*meta["validators"], meta["observer"]]
                running = parallel(nodes, lambda n: (
                    docker("inspect", "--format", "{{.Image}}", n.name),
                    n.inside("sha256sum", "/usr/local/bin/silt-sdk-node").split()[0],
                ))
                require(all(pair == (facts["image"], facts["hostSha256"]) for pair, facts in zip(running, expected)),
                        "one or more active containers run the wrong binary")
                ordered = sorted(n.account for n in nodes[:4])
                upgraded = nodes[0].account
                legacy = set(ordered) - {upgraded}
                report.update(genesis=chain.genesis, launch=meta["launch"], upgradedValidator=upgraded,
                              legacyValidators=sorted(legacy), observer="upgraded" if args.observer == "new" else "legacy")
                recipient = local(chain.wallet, "keygen", home / "recipient.key")["account"]
                key = home / "wallets/accounts/operator/wallet.key"
                sender = owner["account"]
                def account(who):
                    return {"Account": {"account": list(bytes.fromhex(who))}}
                stable, anchor = chain.head()
                before = chain.query(account(sender), anchor)
                recipient_before = chain.query(account(recipient), anchor)["free"]
                require(sender not in ordered and recipient not in ordered, "test users must be independent")
                if args.observer_offline_blocks:
                    observer = nodes[4]
                    validators = nodes[:4]
                    require(agree(nodes, stable) == anchor, "missing common pre-outage checkpoint")
                    observer.inside("python3", "-c", STOP)
                    observer.inside("python3", "-c", CHECK_RPC_STOPPED, observer.endpoint)
                    # Sample the validators after shutdown. All subsequent heights
                    # through target were produced while the observer process was gone.
                    start = max(parallel(validators, lambda n: n.final()))
                    target = start + args.observer_offline_blocks
                    offline_hash = agree(validators, target)
                    observer.inside("python3", "-c", CHECK_RPC_STOPPED, observer.endpoint)
                    observer.start()
                    require(agree(nodes, target) == offline_hash, "observer missed the offline checkpoint")
                    report["scope"] = "four online validators; one observer restarted with its persisted database"
                    report["observerCatchup"] = dict(anchorHeight=stable, anchorHash=anchor,
                        finalizedAfterShutdown=start, firstOfflineHeight=start + 1,
                        lastOfflineHeight=target, offlineCheckpoint=offline_hash,
                        offlineBlocksChecked=args.observer_offline_blocks, samePeerIdAfterRestart=True)
                amount = 10_000_000
                for i in range(args.max_transfers):
                    since, parent = chain.head()
                    signed = local(chain.wallet, "sign", key, data={
                        "genesis": chain.genesis, "nonce": before["nonce"] + i,
                        "action": {"Transfer": {"to": list(bytes.fromhex(recipient)), "amount": amount}},
                    })
                    chain.submit(signed)
                    record = chain.wait(signed, since, parent=parent)
                    receipt = record["receipt"]
                    require(record["finalized"] and receipt and receipt["error"] is None and receipt["fee"] > 0
                            and receipt["account"] == list(bytes.fromhex(sender)) and receipt["nonce"] == before["nonce"] + i,
                            "transfer receipt or sender mismatch")
                    h, block = record["height"], record["block"]
                    wire = chain.call("chain_getBlock", block)
                    header = wire["block"]["header"]
                    require(shared_slot(header) is not None, "fresh v33 shared schedule required")
                    hashes = ["0x" + hashlib.blake2b(extrinsic_bytes(tx), digest_size=32).hexdigest()
                              for tx in wire["block"]["extrinsics"][1:]]
                    require(hashes.count(signed["extrinsic_hash"]) == 1, "signed transfer must occur exactly once")
                    row = dict(height=h, block=block, parent=header["parentHash"])
                    cert = certificate(chain, wire, row, ordered)
                    tx = dict(**row, txId=record["tx_id"], extrinsicHash=signed["extrinsic_hash"],
                              feeGrains=receipt["fee"], nonce=receipt["nonce"])
                    report["transfers"].append(tx)
                    old_prepares = len(legacy.intersection(cert["prepare"]))
                    old_commits = len(legacy.intersection(cert["commit"]))
                    if cert["round"] == 0 and upgraded in cert["prepare"] and upgraded in cert["commit"]:
                        if cert["roundLeader"] == upgraded and min(old_prepares, old_commits) >= 2:
                            report["newLeader"] = dict(**tx, **cert)
                        elif cert["roundLeader"] in legacy:
                            report["oldLeader"] = dict(**tx, **cert)
                    print(f"Transfer {i+1} at {h}: {('new' if cert['roundLeader'] == upgraded else 'old')} leader, "
                          f"round {cert['round']}, prepares {len(cert['prepare'])}, commits {len(cert['commit'])}.", flush=True)
                    if report["newLeader"] and report["oldLeader"]:
                        break
                require(report["newLeader"] and report["oldLeader"], "mixed signed certificates missing in one direction")
                final_height = report["transfers"][-1]["height"] + 1
                agreed = agree(nodes, final_height)
                transfers = report["transfers"]
                expected_sender = before["free"] - len(transfers) * amount - sum(t["feeGrains"] for t in transfers)
                expected_recipient = recipient_before + len(transfers) * amount
                terminal = meta["launch"]["finalMiningHeight"]
                args_for_peer = [chain.genesis, stable, anchor, final_height, agreed, terminal, REWARD,
                                 transfers, sender, recipient, expected_sender, expected_recipient,
                                 before["nonce"] + len(transfers), bool(args.observer_offline_blocks)]
                def read_peer(n):
                    rows = n.inside("python3", "-c", AUDIT_PEER, CLIENTS, n.endpoint,
                                    stdin=json.dumps(args_for_peer), timeout=180)
                    return json.loads(rows)
                receipts = parallel(nodes, read_peer)
                require(all(r == receipts[0] for r in receipts), "node-by-node finalized history or receipts differ")
                if args.observer_offline_blocks:
                    offline_row = next(row for row in receipts[0] if row[0] == target)
                    require(offline_row[1] == offline_hash and transfers[0]["height"] > target,
                            "catch-up checkpoint or first post-restart transfer mismatch")
                    report["observerCatchup"].update(offlineStateRoot=offline_row[4],
                        offlinePowIssuedGrains=terminal * REWARD, offlinePosIssuedGrains=offline_row[3],
                        firstConfirmedTransfer=transfers[0], checkedHeightsIncludingTransfers=len(receipts[0]))
                report["agreement"] = dict(nodes=len(nodes), height=final_height, hash=agreed,
                    finalizedHistories=[digest(r) for r in receipts], checkedTransfers=len(transfers),
                    endingSenderGrains=expected_sender, endingRecipientGrains=expected_recipient)
                report["passed"] = True
    except Exception as exc:
        report.update(passed=False, error=f"{type(exc).__name__}: {str(exc)[:350]}")
        raise
    finally:
        with args.output.open("x") as f:
            json.dump(report, f, indent=2)
            f.write("\n")
    print(json.dumps(report["agreement"]))


CHECK_RPC_STOPPED = """
import errno, socket, sys
from urllib.parse import urlsplit
addr = urlsplit(sys.argv[1])
with socket.socket() as s:
    s.settimeout(2)
    assert s.connect_ex((addr.hostname, addr.port)) == errno.ECONNREFUSED, "observer RPC is still available"
"""


AUDIT_PEER = """
import collections, hashlib, json, sys
sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain, extrinsic_bytes
(genesis, first, anchor, last, last_hash, terminal, reward, transfers, sender, recipient, sf, rf, nonce, roots) = json.load(sys.stdin)
c = Chain("silt-wallet", sys.argv[2], genesis)
assert c.head()[0] >= last
def account(who):
    return {"Account":{"account":list(bytes.fromhex(who))}}
target = {x["extrinsicHash"]:x for x in transfers}
seen = collections.Counter()
history = []
previous = anchor
for h in range(first + 1, last + 1):
    block = c.call("chain_getBlockHash", h)
    body = c.call("chain_getBlock", block)["block"]
    assert body["header"]["parentHash"] == previous and int(body["header"]["number"],16) == h
    ids = []
    for wire in body["extrinsics"][1:]:
        ext = "0x" + hashlib.blake2b(extrinsic_bytes(wire), digest_size=32).hexdigest()
        if ext not in target: continue
        x = target[ext]
        assert x["height"] == h and x["block"] == block
        r = c.query({"Receipt":{"tx":list(bytes.fromhex(x["txId"]))}}, block)
        assert r["error"] is None and r["nonce"] == x["nonce"] and r["fee"] == x["feeGrains"]
        assert r["account"] == list(bytes.fromhex(sender))
        seen[ext] += 1
        ids.append(ext)
    supply = c.query("Supply", block)
    assert supply["pow"] == terminal * reward and supply["pos"] == (h - terminal) * reward
    row = [h,block,ids,supply["pos"]]
    if roots: row.append(body["header"]["stateRoot"])
    history.append(row)
    previous = block
assert previous == last_hash and set(seen) == set(target) and all(n == 1 for n in seen.values())
assert c.query(account(sender),last_hash)["free"] == sf and c.query(account(sender),last_hash)["nonce"] == nonce
assert c.query(account(recipient),last_hash)["free"] == rf
print(json.dumps(history))
"""

if __name__ == "__main__":
    main()
