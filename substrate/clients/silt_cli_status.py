"""Account, mining and finality observations from a genesis-pinned Silt SDK node."""
import hashlib
import struct

from sdk_wallet import local, scp_wallet_state, supports_bonded_reads, supports_runtime, MAX_EXTRINSIC_BYTES, extrinsic_bytes, iter_storage_pages, normalize_hash, require

# FRAME storage key: twox_128("Silt") ++ twox_128("Params").
PARAMS_KEY = "0x0934b225d29c10c315cd2a2b1fea992b9a6912ecfeb5c6102fecac8201de0a8f"
# FRAME storage key for SiltTransactions.MinLaunchValidators (optional u32).
MIN_LAUNCH_KEY = "0xb2e33f60c174ac12e7b4c0ddbb3d5f587fc0d9f5c3694930deabc5fa70870e68"
# SiltStake.Claims is a Blake2_128Concat map from rotated signing key to its owning stash.
CLAIMS_PREFIX = "0x61a3bae22957dc8798f9a6d0137886b09c5d795d0297be56027a4b2464e33397"
PARAMS = struct.Struct("<IIIHIQQI")
SIGNING_WINDOW = 4
# Silt.Immature maps Twox64Concat<u32 unlock height> to (AccountId32, u64 grains).
IMMATURE_PREFIX = "0x0934b225d29c10c315cd2a2b1fea992be89521675525f9f1dc8027175510bed4"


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
    # Scan existing entries only: a large maturity at launch can still have just one payout.
    first = max(height + 1, maturity + 1)
    last_mined = min(height, terminal) if terminal is not None else height
    last = min(last_mined + maturity, 0xffffffff)
    pending = []
    if first <= last:
        seen = set()
        for page in iter_storage_pages(chain.call, block, "Silt.Immature", IMMATURE_PREFIX, page_size=128):
            for key, value in page:
                suffix = bytes.fromhex(key[len(IMMATURE_PREFIX):])
                require(len(suffix) == 12, "invalid mining reward storage key")
                unlock = int.from_bytes(suffix[8:], "little")
                require(first <= unlock <= last and unlock not in seen, "invalid mining reward unlock height")
                seen.add(unlock)
                data = Scale(value, byte_limit=40)
                miner, grains = data.take(32).hex(), data.number(8)
                data.finish()
                require(grains > 0, "invalid zero mining reward")
                if miner == account:
                    pending.append({"height": unlock, "grains": grains})
            if len(seen) == last - first + 1:
                break
    pending.sort(key=lambda row: row["height"])
    next_unlock = pending[0] if pending else None
    return {"immatureGrains": sum(row["grains"] for row in pending),
            "nextMaturityHeight": next_unlock["height"] if next_unlock else None,
            "nextMaturityGrains": next_unlock["grains"] if next_unlock else None,
            "pendingRewards": pending, "maturityScanComplete": True,
            "maturityCheckedThrough": max(height, last)}


# StorageValue aliases hash their verbatim item name for both halves of each key.
VOTING_ROSTER = "0x" + "60e157355048e5285c9250d1afa73ff1" * 2
VOTE_CREDITS = "0x" + "872a6cc332efb52b57b8b405c53c778c" * 2


def bonded_status(chain, block, height, account, *, runtime_version=43):
    raw = chain.call("state_getStorage", VOTING_ROSTER, block)
    credits = chain.call("state_getStorage", VOTE_CREDITS, block) if raw is not None and account is not None else None
    rotation = {}
    if runtime_version in (45, 46, 47) and account is not None and raw is not None:
        keys = local(chain.wallet, "scp-rotation-account-keys", account)
        require(len(keys) == 7, "wallet returned incomplete voting key storage paths")
        for name, key in zip(("votingChange", "currentVotingKey", "votingOwner"), keys[4:]):
            rotation[name] = chain.call("state_getStorage", key, block)
    return decode_bonded_status(raw, credits, height, account, runtime_version=runtime_version, rotation=rotation)


def decode_bonded_status(raw, credits, height, account, *, runtime_version=43, rotation=None):
    if raw is None:
        require(height <= 400000, "missing bonded voting roster after handoff")
        return None
    data = Scale(raw)
    data.flag()  # Founding roster marker precedes the vector in SCALE.
    owners = set()
    for _ in range(data.length(128)):
        require(data.length(1952) == 1952, "invalid bonded voting key")
        public = bytes(data.take(1952))
        owner = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + public).digest()[:32].hex()
        require(owner not in owners, "duplicate voting account")
        owners.add(owner)
    data.finish()
    require(owners, "empty voting roster")
    result = {"nextHeight": height + 1, "eligibleAccounts": len(owners),
              "requiredVotes": 2 * len(owners) // 3 + 1}
    if account is not None:
        voting_id = account
        if runtime_version in (45, 46, 47):
            require(rotation is not None, "missing account rotation state")
            selected = rotation.get("currentVotingKey")
            if rotation.get("votingChange"):
                change = Scale(rotation["votingChange"])
                at = change.number(4)
                require(change.length(1952) == 1952, "invalid scheduled voting key")
                upcoming = bytes(change.take(1952))
                change.finish()
                result["votingKeyActivationHeight"] = at
                if at <= height + 1:
                    voting_id = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + upcoming).digest()[:32].hex()
                    selected = None
            if selected:
                data = Scale(selected)
                require(data.length(1952) == 1952, "invalid current voting key")
                voting_id = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + bytes(data.take(1952))).digest()[:32].hex()
                data.finish()
            result["nextVotingKeyId"] = voting_id
            if rotation.get("votingOwner"):
                result["votingForAccount"] = normalize_hash(rotation["votingOwner"])[2:]
        result["accountEligible"] = voting_id in owners
        if credits is not None:
            data = Scale(credits)
            paid_at = data.number(4)
            require(paid_at <= height, "vote credit is from a future height")
            entries = {}
            for _ in range(data.length(128)):
                who, grains = data.take(32).hex(), data.number(8)
                require(who not in entries, "duplicate vote credit")
                entries[who] = grains
            data.finish()
            if paid_at == height:
                result.update(paidAt=paid_at, voteHeight=paid_at - (3 if runtime_version in (44, 45, 46, 47) else 1),
                              grossVoteRewardGrains=entries.get(account, 0))
    return result


def status(chain, account_hex=None):
    final_height, final_block = chain.head(finalized=True)
    best_height, best_block = chain.head(finalized=False)

    def read_state(at):
        version = chain.call("state_getRuntimeVersion", at)
        require(supports_runtime(version) or supports_bonded_reads(version),
                "unsupported Silt runtime for status")
        return version, consensus(chain, at)

    # Show provisional PoW rewards and bonds before checkpoints. Regular PoS reads finalized state.
    height, block = final_height, final_block
    try:
        version, state = read_state(final_block)
    except ValueError as error:
        # A long mining launch can retain the finalized header while pruning its runtime state.
        if best_height <= final_height or "state already discarded" not in str(error).lower():
            raise
        state = None
    if best_height > final_height and (state is None or not state["pos"]):
        tip_version, candidate = read_state(best_block)
        if not candidate["pos"]:
            height, block, version, state = best_height, best_block, tip_version, candidate
        elif state is None:
            raise ValueError("the finalized state has been pruned. Use an RPC node that retains finalized "
                             "state to check staking status.")
    params = launch_params(chain, block)
    scp = scp_wallet_state(chain, version, block, bytes.fromhex(normalize_hash(account_hex)[2:]) if account_hex else bytes(32))
    private_scp = scp["active"]
    launch_count = state["minSigners"]
    if not private_scp and version["specVersion"] >= 28:
        stored = chain.call("state_getStorage", MIN_LAUNCH_KEY, block)
        if stored is not None:
            field = Scale(stored)
            launch_count = field.number(4)
            field.finish()
            require(state["minSigners"] <= launch_count <= params["seats"], "invalid founding validator count")
    result = {"chain": chain.call("system_chain"), "genesis": chain.genesis,
              "phase": ("SCP" if private_scp else "PoS") if state["pos"] else "PoW",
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
    if private_scp and supports_bonded_reads(version):
        account_id = normalize_hash(account_hex)[2:] if account_hex else None
        result["bondedVoting"] = bonded_status(chain, block, height, account_id, runtime_version=version["specVersion"])
    if private_scp:
        result["handoff"] = "SCP"
        for key in ("seats", "minimumBondGrains", "electedCount", "minSigners", "minimumLaunchValidators",
                    "minSigningStakeGrains", "firstElectionHeight", "earliestElectionHeight"):
            result.pop(key)
    if account_hex is not None:
        account = normalize_hash(account_hex)[2:]
        funds = chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)
        stake = funds["stake"]
        if private_scp:
            result["account"] = dict(id=account, freeGrains=funds["free"], bondedGrains=stake["bonded"],
                nominatedGrains=stake["nomination"][0] if stake["nomination"] else 0,
                **pending_rewards(chain, account, height, block, params["maturityBlocks"], state["terminalMiningHeight"]))
            if version["specVersion"] >= 41:
                result["account"].update(attendanceBondedAt=scp["bonded_at"], attendancePurchasePlan=scp["attendance_plan"])
            return result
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
        if not private_scp:
            result["signing"] = signing_evidence(chain, final_height, final_block, key)
    return result


def format_status(report):
    snap, best, final = report["snapshot"], report["best"], report["finalized"]
    lines = [f"{report['chain']}  |  {report['phase']}",
             f"Genesis hash    {report['genesis']}",
             f"Best block {best['height']}   Finalized block {final['height']}",
             f"Finalized hash  {final['hash']}"]
    if report.get("handoff") == "SCP":
        end = report["earliestTerminalHeight"]
        lines.append(f"Last mining block {end}. SCP quorum certificates finalize blocks from {end + 1}.")
        roster = report.get("bondedVoting")
        if roster:
            lines.append(f"Votes required at {roster['nextHeight']}  {roster['requiredVotes']} of {roster['eligibleAccounts']}")
            if "accountEligible" in roster:
                lines.append("Account eligible for the next vote  " + ("Yes" if roster["accountEligible"] else "No"))
            if "grossVoteRewardGrains" in roster:
                lines.append(f"Vote reward for {roster['voteHeight']}  {silt_amount(roster['grossVoteRewardGrains'])} gross")
        if report["account"]:
            acct = report["account"]
            lines.append(f"Wallet  {report.get('address') or acct['id']}")
            lines.append(f"Free balance  {silt_amount(acct['freeGrains'])}")
            if "attendanceBondedAt" in acct:
                bonded_at = acct["attendanceBondedAt"]
                lines.append(f"Seat bond  10 SILT, bonded at block {bonded_at}" if bonded_at is not None else "Seat bond  None")
            if acct["bondedGrains"] or acct["nominatedGrains"]:
                lines.append(f"Legacy bond {silt_amount(acct['bondedGrains'])}   Nominations {silt_amount(acct['nominatedGrains'])}")
            if acct["immatureGrains"]:
                lines.append(f"Pending mining rewards  {silt_amount(acct['immatureGrains'])}")
        return "\n".join(lines)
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
                  f"Free balance  {silt_amount(acct['freeGrains'])}",
                  f"Bonded     {silt_amount(acct['bondedGrains'])}  (minimum {silt_amount(report['minimumBondGrains'])})"])
    if acct["nominatedGrains"]:
        lines.append(f"Nominated  {silt_amount(acct['nominatedGrains'])}")
    pending = acct["pendingRewards"]
    if pending or report["phase"] == "PoW":
        lines.append(f"Pending mining rewards  {silt_amount(acct['immatureGrains'])}")
    if pending:
        lines.append(f"Next mining reward unlock  {silt_amount(pending[0]['grains'])} at block {pending[0]['height']}")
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
