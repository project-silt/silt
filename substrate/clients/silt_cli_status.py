"""Account, mining and finality observations from a genesis-pinned Silt SDK node."""
import hashlib
import struct

from sdk_wallet import supports_sdk, MAX_EXTRINSIC_BYTES, extrinsic_bytes, normalize_hash, require

# FRAME storage key: twox_128("Silt") ++ twox_128("Params").
PARAMS_KEY = "0x0934b225d29c10c315cd2a2b1fea992b9a6912ecfeb5c6102fecac8201de0a8f"
# FRAME storage key for SiltTransactions.MinLaunchValidators (optional u32).
MIN_LAUNCH_KEY = "0xb2e33f60c174ac12e7b4c0ddbb3d5f587fc0d9f5c3694930deabc5fa70870e68"
# SiltStake.Claims is a Blake2_128Concat map from rotated signing key to its owning stash.
CLAIMS_PREFIX = "0x61a3bae22957dc8798f9a6d0137886b09c5d795d0297be56027a4b2464e33397"
PARAMS = struct.Struct("<IIIHIQQI")
SIGNING_WINDOW = 4
MATURITY_WINDOW = 8


def silt_amount(grains):
    whole, fractional = divmod(grains, 1_000_000_000)
    return f"{whole}.{fractional:09d}".rstrip("0").rstrip(".") + " SILT"


class Scale:
    """Read the fixed v10 layouts in runtime::sdk and consensus::checkpoint."""
    def __init__(self, wire, *, byte_limit=MAX_EXTRINSIC_BYTES):
        self.data = memoryview(extrinsic_bytes(wire, limit=byte_limit))
        self.offset = 0

    def take(self, n):
        end = self.offset + n
        require(end <= len(self.data), "truncated Silt SCALE value")
        part = self.data[self.offset:end]
        self.offset = end
        return part

    def number(self, width):
        return int.from_bytes(self.take(width), "little")

    def flag(self):
        tag = self.number(1)
        require(tag in (0, 1), "invalid SCALE discriminant")
        return bool(tag)

    def optional_height(self):
        return self.number(4) if self.flag() else None

    def length(self, limit):
        first = self.number(1)
        mode = first % 4
        require(mode <= 2, "oversized compact SCALE length")
        width = 1 << mode
        length = ((self.number(width - 1) << 8) | first) >> 2
        require(length <= limit and (mode == 0 or length >= 1 << (8 * (width // 2) - 2)),
                "invalid compact SCALE length")
        return length

    def finish(self):
        require(self.offset == len(self.data), "unexpected trailing bytes in Silt SCALE value")


def consensus(chain, block):
    d = Scale(chain.call("state_call", "SiltApi_consensus_state", "0x", block))
    first, terminal, pos = d.optional_height(), d.optional_height(), d.flag()
    committee = {}
    for _ in range(d.length(64)):
        key, stake = d.take(32).hex(), d.number(8)
        require(key not in committee and stake > 0, "invalid Silt committee")
        committee[key] = stake
    min_signers, min_signing_stake = d.number(4), d.number(8)
    difficulty, _timestamp, _start = d.number(4), d.number(8), d.number(8)
    bootstrap, _snapshot, target = d.number(4), d.number(4), d.number(4)
    d.finish()
    return {"pos": pos, "firstElectionHeight": first, "terminalMiningHeight": terminal,
            "earliestElectionHeight": bootstrap, "earliestTerminalHeight": target,
            "committee": committee, "minSigners": min_signers,
            "minSigningStakeGrains": min_signing_stake, "nextDifficulty": difficulty}


def launch_params(chain, block):
    raw = extrinsic_bytes(chain.call("state_getStorage", PARAMS_KEY, block))
    require(len(raw) == PARAMS.size, "unknown Silt parameter layout")
    # SCALE includes exactly these fields from runtime::Genesis; the other fields use #[codec(skip)].
    terminal, snapshot, difficulty, seats, signers, backing, self_bond, maturity = PARAMS.unpack(raw)
    require(0 < snapshot < terminal and difficulty and 0 < signers <= seats <= 64
            and backing and self_bond and maturity, "invalid Silt launch parameters")
    return {"seats": seats, "minimumBondGrains": self_bond, "maturityBlocks": maturity}


def certified_phases(proof, genesis, parent, height, block, signer):
    d = Scale(proof)
    d.take(8)  # ballot view
    require(("0x" + d.take(32).hex(), "0x" + d.take(32).hex(), d.number(8), "0x" + d.take(32).hex())
            == (genesis, parent, height, block), "certificate belongs to a different checkpoint")
    phases = []
    for phase in ("prepare", "commit"):
        count = d.length(64)
        require(count > 0, "empty checkpoint certificate")
        for _ in range(count):
            require(d.length(1952) == 1952, "unexpected ML-DSA public key length")
            pub = d.take(1952)
            account = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + pub).digest()[:32].hex()
            require(d.length(3309) == 3309, "unexpected ML-DSA signature length")
            d.take(3309)
            if account == signer and phase not in phases:
                phases.append(phase)
    d.finish()
    return phases


def signing_evidence(chain, final_height, final_block, signer):
    # Only inspect justifications on the parent chain of the captured final tip.
    # The node has already authenticated these votes. An omitted voter may still be online.
    result = {"observed": False, "lastObservedHeight": None, "phases": [],
              "certificatesRead": 0, "blocksChecked": 0, "missingBodies": 0}
    height, block = final_height, final_block
    for _ in range(min(SIGNING_WINDOW, height)):
        record = chain.call("chain_getBlock", block)
        if record is None:
            result["missingBodies"] += 1
            header = chain.call("chain_getHeader", block)
        else:
            header = record["block"]["header"]
        if header is None:
            break
        require(int(header["number"], 16) == height, "invalid finalized checkpoint height")
        parent = normalize_hash(header["parentHash"])
        result["blocksChecked"] += 1
        for engine, proof in ((record or {}).get("justifications") or []):
            if extrinsic_bytes(engine) != b"SILT":
                continue
            phases = certified_phases(proof, chain.genesis, parent, height, block, signer)
            result["certificatesRead"] += 1
            if phases:
                result.update(observed=True, lastObservedHeight=height, phases=phases)
                return result
        height, block = height - 1, parent
    return result


def pending_rewards(chain, account, height, block, maturity, terminal):
    # The queue is indexed by unlock height. Bound cost for public networks with long maturity.
    last_possible = min(height, terminal if terminal is not None else height) + maturity
    through = min(height + MATURITY_WINDOW, last_possible, 0xffffffff)
    pending = []
    for unlock in range(height + 1, through + 1):
        row = chain.query({"Maturity": {"height": unlock}}, block)
        if row and bytes(row[0]).hex() == account:
            pending.append({"height": unlock, "grains": row[1]})
    complete = through >= min(last_possible, 0xffffffff)
    return {"immatureGrains": sum(row["grains"] for row in pending) if complete else None,
            "nextMaturityHeight": pending[0]["height"] if pending else None,
            "pendingRewards": pending, "maturityScanComplete": complete,
            "maturityCheckedThrough": max(through, height)}


def status(chain, account_hex=None):
    final_height, final_block = chain.head(finalized=True)
    best_height, best_block = chain.head(finalized=False)
    version = chain.call("state_getRuntimeVersion", final_block)
    require(version["specName"] == "silt-sdk" and supports_sdk(version["specVersion"]),
            "unsupported Silt runtime for status")
    state = consensus(chain, final_block)
    # Show provisional PoW rewards and bonds before checkpoints. Regular PoS reads finalized state.
    height, block = final_height, final_block
    if not state["pos"] and best_height > final_height:
        candidate = consensus(chain, best_block)
        if not candidate["pos"]:
            height, block, state = best_height, best_block, candidate
    params = launch_params(chain, block)
    launch_count = state["minSigners"]
    if version["specVersion"] >= 28:
        stored = chain.call("state_getStorage", MIN_LAUNCH_KEY, block)
        if stored is not None:
            field = Scale(stored)
            launch_count = field.number(4)
            field.finish()
            require(state["minSigners"] <= launch_count <= params["seats"], "invalid founding validator count")
    result = {"chain": chain.call("system_chain"), "genesis": chain.genesis,
              "phase": "PoS" if state["pos"] else "PoW",
              "best": {"height": best_height, "hash": best_block},
              "finalized": {"height": final_height, "hash": final_block},
              "snapshot": {"height": height, "hash": block, "finalized": block == final_block},
              "firstElectionHeight": state["firstElectionHeight"],
              "terminalMiningHeight": state["terminalMiningHeight"],
              "earliestElectionHeight": state["earliestElectionHeight"],
              "earliestTerminalHeight": state["earliestTerminalHeight"],
              "nextMiningDifficulty": state["nextDifficulty"] if not state["pos"] else None,
              **params,
              "electedCount": len(state["committee"]), "minSigners": state["minSigners"],
              "minimumLaunchValidators": launch_count,
              "minSigningStakeGrains": state["minSigningStakeGrains"], "account": None,
              "signing": None}
    if account_hex is not None:
        account = normalize_hash(account_hex)[2:]
        funds = chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)
        stake = funds["stake"]
        key = bytes(stake["signing_key"]).hex()
        require(len(key) == 64, "invalid signing account")
        owner = account
        if key == account and key in state["committee"]:
            raw_key = bytes.fromhex(key)
            key_hash = hashlib.blake2b(raw_key, digest_size=16).hexdigest()
            claim = chain.call("state_getStorage", CLAIMS_PREFIX + key_hash + key, block)
            if claim is not None:
                owner = normalize_hash(claim)[2:]
        elected = key in state["committee"] and owner == account
        result["account"] = {"id": account, "signingKey": key, "freeGrains": funds["free"],
                             "nextSigningKey": bytes(stake["next_key"]).hex() if stake.get("next_key") else None,
                             "bondedGrains": stake["bonded"],
                             "nominatedGrains": stake["nomination"][0] if stake["nomination"] else 0,
                             "eligible": stake["bonded"] >= params["minimumBondGrains"] and stake["suspended_until_generation"] is None,
                             "elected": elected, "signingFor": owner if owner != account else None,
                             "electedBackingGrains": state["committee"][key] if elected else 0,
                             **pending_rewards(chain, account, height, block, params["maturityBlocks"], state["terminalMiningHeight"])}
        result["signing"] = signing_evidence(chain, final_height, final_block, key)
    return result


def format_status(report):
    snap, best, final = report["snapshot"], report["best"], report["finalized"]
    lines = [f"{report['chain']}  |  {report['phase']}",
             f"Best block {best['height']}   Finalized block {final['height']}",
             f"Finalized hash  {final['hash']}"]
    if not snap["finalized"]:
        lines.append(f"Account and election state at provisional mined tip {snap['height']}.")
    first, end = report["firstElectionHeight"], report["terminalMiningHeight"]
    if first is None:
        lines.append(f"Waiting for the first funded election (earliest block {report['earliestElectionHeight']}).")
        if report["minimumLaunchValidators"] != report["minSigners"]:
            lines.append(f"Launch needs {report['minimumLaunchValidators']} elected validators. "
                         f"Checkpoints need at least {report['minSigners']} signers and sufficient backing.")
    elif report["phase"] == "PoW":
        lines.append(f"First election at block {first}. Terminal mining block {end}.")
    else:
        lines.append(f"Staking started at block {end + 1}.")
    lines.append(f"Committee  {report['electedCount']} of {report['seats']} seats")
    acct = report["account"]
    if not acct:
        return "\n".join(lines)
    lines.extend([f"Wallet     {report.get('walletName') or 'Selected account'}  {report.get('address') or acct['id']}",
                  f"Spendable  {silt_amount(acct['freeGrains'])}",
                  f"Bonded     {silt_amount(acct['bondedGrains'])}  (minimum {silt_amount(report['minimumBondGrains'])})"])
    if acct["nominatedGrains"]:
        lines.append(f"Nominated  {silt_amount(acct['nominatedGrains'])}")
    pending = acct["pendingRewards"]
    if pending:
        lines.append(f"Mining rewards awaiting maturity  {silt_amount(sum(r['grains'] for r in pending))} "
                     f"(next unlock at block {pending[0]['height']})")
    elif report["phase"] == "PoW":
        lines.append("Mining rewards awaiting maturity  0 SILT" if acct["maturityScanComplete"]
                     else "No mining rewards in the inspected unlock window.")
    if not acct["maturityScanComplete"]:
        lines.append(f"Mining reward lookup covers unlocks through block {acct['maturityCheckedThrough']}.")
    election = "Not elected"
    if acct["elected"]:
        election = "Elected"
    elif acct["eligible"]:
        election = "Eligible candidate"
    lines.append(f"Validator  {election}")
    if acct["signingFor"]:
        lines.append(f"Signing key for elected validator  {acct['signingFor']}")
    if acct["signingKey"] != acct["id"] or acct.get("nextSigningKey"):
        lines.append(f"Active validator key  {acct['signingKey']}")
    if acct.get("nextSigningKey"):
        lines.append(f"Queued validator key  {acct['nextSigningKey']}")
    sig = report["signing"]
    if sig["observed"]:
        evidence = f"observed at finalized block {sig['lastObservedHeight']} ({', '.join(sig['phases'])})"
    elif sig["certificatesRead"]:
        evidence = f"key absent from {sig['certificatesRead']} recent finalized certificate(s)"
    else:
        evidence = "no recent finalized certificate available"
    lines.append(f"Signing    {evidence}")
    return "\n".join(lines)
