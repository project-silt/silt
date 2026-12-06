"""Exercise two-page attendance with real signed bond transactions, three voters and a cold SDK restart."""

import base64
import json
import hashlib
from pathlib import Path
from native_handoff import call, save
from persistent_ballots import PersistentBallots

BOND_JOBS = """import json,subprocess
def sign(command,i,*args):
 return json.loads(subprocess.check_output(['/testbin/seed_private_scp_fixture','sign',command,
  '/lab/page-accounts/wallet-'+str(i),*args]))
import sys
print(json.dumps([[sign('identity',i),sign('bond',i,sys.argv[1])['extrinsic']] for i in range(65)]))
"""


def run_paged(
    args, out, work, seeds, genesis, parent, start, stop, inside, rpc, observers
):
    accounts = json.loads(inside("python3", "-c", BOND_JOBS, genesis))
    by_account = {
        identity["account"]: identity["freeStorage"] for identity, _ in accounts
    }
    pending = {tx for _, tx in accounts}
    if len(pending) != 65:
        raise ValueError("expected 65 distinct bond transactions")
    for tx in pending:
        rpc("author_submitExtrinsic", tx)

    def balances(at):
        result = rpc("state_queryStorageAt", list(by_account.values()), at)
        rows = dict(result[0]["changes"])
        return {
            account: int.from_bytes(bytes.fromhex(rows[key][2:]), "little")
            for account, key in by_account.items()
        }

    def packet(mode):
        return json.loads(
            call(
                [
                    "node",
                    Path(__file__).with_name("paged_fixture.mjs"),
                    mode,
                    work / "page-accounts",
                    seeds,
                    genesis,
                    str(height - 1),
                    parent,
                ]
            )
        )

    certificates = {}
    wallet_pages = []

    def verify_wallet_page(height, block, participants, original_height):
        if not args.proof_wallet:
            return
        target = participants[-1].removeprefix("0x")
        signers = [account.removeprefix("0x") for account in participants[:-1]]
        keys = json.loads(call([args.proof_wallet, "scp-participation-keys", target,
                                *signers, "--round", str(original_height)]))
        body = rpc("chain_getBlock", block)["block"]
        parent_hash = body["header"]["parentHash"]
        witness = dict(
            ancestry=[rpc("chain_getHeader", rpc("chain_getBlockHash", i)) for i in range(400001, height - 1)],
            parent=rpc("chain_getHeader", parent_hash), header=body["header"],
            certificate=certificates[height], extrinsics=body["extrinsics"],
            before=rpc("state_getReadProof", keys, parent_hash), after=rpc("state_getReadProof", keys, block),
        )
        proof = json.loads(call([args.proof_wallet, "verify-scp-participation", out / "anchor.json",
                                 str(height), target], input=json.dumps(witness)))
        if proof["paidHeight"] != original_height or proof["signers"] != 65 or proof["credited"] != balances(block)[participants[-1]] - initial[participants[-1]]:
            raise ValueError("native wallet disagrees with certified attendance payout")
        wallet_pages.append(proof)

    records = []
    decisions = {}
    def certify(height, parent, cand, mesh):
        observers.validate(height, cand["block"], cand["hash"])
        cert = mesh.certify(height, parent[2:], cand["hash"][2:],
                            base64.b64encode(bytes.fromhex(cand["header"][2:])).decode(), cand["block"])
        imported = rpc("silt_privateScpImport", cand["block"], "0x" + json.dumps(cert).encode().hex())
        if imported != cand["hash"]:
            raise ValueError("author import differs from quorum")
        if args.proof_wallet:
            certificates[height] = cert
        return len(cert["envelopes"])

    with PersistentBallots(
        binary=args.mesh_binary,
        anchor=out / "anchor.json",
        seeds=seeds,
        offline=["v3"],
        sdk_links=observers.socket_volumes,
    ) as mesh:
        phase = "enroll"
        for height in range(400001, 400015):
            mode = (
                ("first" if height == 400001 else "empty")
                if phase == "enroll"
                else phase
            )
            data = packet(mode)
            # The candidate RPC may initially reject any payload while awaiting the next slot.
            # Produce a valid one first, then check that malformed inputs fail for their contents.
            cand = rpc("silt_privateScpCandidate", parent, data["inherent"])
            for label in ("missingQuorum", "replayedPage", "omitted"):
                if label in data:
                    reason = rpc(
                        "silt_privateScpCandidate", parent, data[label], reject=True
                    )
                    if "waiting for next SCP slot" in reason:
                        raise ValueError(
                            "invalid packet was tested before the slot opened"
                        )
                    decisions[mode + "-" + label] = reason
            votes = certify(height, parent, cand, mesh)
            parent = cand["hash"]
            body = rpc("chain_getBlock", parent)["block"]["extrinsics"]
            enrolled = len(pending.intersection(body))
            pending.difference_update(body)
            records.append(
                dict(
                    height=height,
                    hash=parent,
                    bondTransactions=enrolled,
                    mode=mode,
                    votes=votes,
                )
            )
            if phase == "enroll" and not pending:
                initial = balances(parent)
                original_height = height
                # This private chain has no transactions except bonds in this SCP parent.
                pot = 250_000_000 + enrolled * 100_000
                if args.attendance_load:
                    from attendance_capacity import measure
                    return measure(args, out, work, seeds, genesis, height, parent, pot,
                                   balances, inside, rpc, observers, mesh, certify)
                phase = "cohort"
            elif phase == "cohort":
                leaves = data["leaves"]
                after64 = balances(parent)
                if (
                    len(set(leaves)) != 65
                    or sum(after64[a] != initial[a] for a in leaves) != 64
                ):
                    raise ValueError("first page failed to pay exactly 64 wallets")
                verify_wallet_page(height, parent, leaves[:64], original_height)
                stop()
                start("--private-scp-anchor", "/lab/anchor.json")
                if (
                    rpc("chain_getFinalizedHead") != parent
                    or balances(parent) != after64
                ):
                    raise ValueError("persisted first-page state changed on restart")
                phase = "tail"
            elif phase == "tail":
                final = balances(parent)
                offset = (original_height - 1) % 65
                expected = [
                    pot // 65 + int((i - offset) % 65 < pot % 65) for i in range(65)
                ]
                if [final[a] - initial[a] for a in leaves] != expected or final[
                    leaves[-1]
                ] == after64[leaves[-1]]:
                    raise ValueError(
                        "65 individual balances disagree with the original escrow"
                    )
                verify_wallet_page(height, parent, leaves[64:], original_height)
                phase = "replay"
            elif phase == "replay":
                if balances(parent) != final:
                    raise ValueError("an already settled page paid again")
                result = dict(
                    scope="private v42 Wasm, 65 signed bonds, one physical host",
                    genesis=genesis,
                    runtimeSha256=hashlib.sha256(args.wasm.read_bytes()).hexdigest(),
                    parentRewardHeight=original_height,
                    potGrains=pot,
                    payoutPages=[64, 1],
                    paidWallets=len(expected),
                    paidGrains=sum(expected),
                    minShare=min(expected),
                    maxShare=max(expected),
                    restartedAfterFirstPage=True,
                    quorum=[3, 4],
                    rejected=decisions,
                    blocks=records,
                    finalHashes=observers.everywhere("chain_getFinalizedHead"),
                )
                if wallet_pages:
                    result["nativeWalletProofs"] = wallet_pages
                if result["finalHashes"] != [parent] * 3:
                    raise ValueError("independent SDKs disagree")
                save(out / "paged-attendance.json", result)
                return
    raise ValueError("wallet enrollment or payout did not complete")
