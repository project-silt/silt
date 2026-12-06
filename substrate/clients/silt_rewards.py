"""Replay the gross Silt staking earnings for a finalized block range."""

from collections import Counter

from sdk_custody import issuance
from sdk_wallet import supports_runtime, normalize_hash, require
from silt_cli_status import Scale, consensus, silt_amount
from silt_nominations import elected_exposures


# FRAME key twox_128("SiltEconomy") ++ twox_128("Recent").
RECENT_KEY = "0x13a9cf7f9fee1f94a4d548e8da9b8a14541a9c2817abb7aa15dc7df5036756f5"
DEFAULT_WINDOW = 24


def receipt_fees(wire):
    # Recent is cleared at the start of every block. Each included fee, even
    # for an unsuccessful dispatch, has one receipt; an empty block has no key.
    if wire is None:
        return 0
    rows = Scale(wire)
    fees = 0
    for _ in range(rows.length(64)):
        rows.take(32 + 32 + 8)  # transaction ID, account, nonce
        fees += rows.number(8)
        rows.take(8 + 8)  # subnet grains sold and native change on a fee sale
        if rows.flag():
            rows.take(rows.length(192))  # paid dispatch failure
    rows.finish()
    return fees


def staking_share(account, exposures, payout):
    # Mirror runtime::pay_elected. It combines each owner's stakes across all
    # elected validators before assigning whole grains and rounding leftovers.
    owners = Counter()
    for backing in exposures.values():
        owners.update(backing)
    total = sum(owners.values())
    require(total > 0, "elected staking payout has no backing")
    if account not in owners or payout == 0:
        return 0
    whole, remainder = divmod(owners[account] * payout, total)
    unallocated = payout
    ahead = 0
    for owner, stake in owners.items():
        share, fraction = divmod(stake * payout, total)
        unallocated -= share
        if fraction > remainder or (fraction == remainder and owner < account):
            ahead += 1
    return whole + int(ahead < unallocated)


def parent_hash(chain, height, block):
    header = chain.call("chain_getHeader", block)
    require(header and int(header["number"], 16) == height,
            f"missing finalized ancestry at block {height}")
    return normalize_hash(header["parentHash"])


def check_version(chain, block):
    version = chain.call("state_getRuntimeVersion", block)
    require(version and supports_runtime(version),
            "unsupported Silt runtime for staking reward replay")
    return version["specVersion"]


def staking_rewards(chain, account, from_block=None, to_block=None):
    account = normalize_hash(account)[2:]
    tip, block = chain.head(finalized=True)
    end = tip if to_block is None else to_block
    require(type(end) is int and 0 <= end <= tip, "reward end must be a finalized block height")
    start = max(0, end - DEFAULT_WINDOW + 1) if from_block is None else from_block
    require(type(start) is int and 0 <= start <= end, "reward start must be between genesis and the end")

    # The genesis-pinned node's canonical index is immutable at finalized
    # heights. Resolve a distant endpoint once, then follow only its parents.
    height = end
    try:
        if end != tip:
            selected = chain.call("chain_getBlockHash", end)
            require(selected is not None, f"missing finalized block hash at height {end}")
            block = normalize_hash(selected)
            header = chain.call("chain_getHeader", block)
            require(header and int(header["number"], 16) == end,
                    f"canonical index returned the wrong height for block {end}")
        end_hash = block
        end_version = check_version(chain, block)
        attendance = False
        if end_version >= 39:
            from sdk_wallet import scp_wallet_state
            attendance = scp_wallet_state(chain, {"specName":"silt-scp-lab", "specVersion":end_version}, block, bytes.fromhex(account))["active"]
        state = consensus(chain, block)
        terminal = state["terminalMiningHeight"]
        require(state["pos"] == (terminal is not None and end > terminal),
                "inconsistent terminal mining height at reward endpoint")
        earned = credited = 0
        if state["pos"]:
            for height in range(end, max(start, terminal + 1) - 1, -1):
                parent = parent_hash(chain, height, block)
                # Use the payout rule of the runtime that executed this block.
                version = check_version(chain, parent)
                if attendance and version in (39, 40):
                    raise ValueError("v39/v40 attendance totals require per-block participation witnesses")
                if version >= 12:
                    credit = Scale(chain.call("state_call", "SiltApi_staking_reward", "0x" + account, block))
                    amount = credit.number(8)
                    credit.finish()
                else:
                    backing = elected_exposures(chain, parent)
                    fees = receipt_fees(chain.call("state_getStorage", RECENT_KEY, block))
                    subsidy = issuance(height) - issuance(height - 1)
                    amount = staking_share(account, backing, subsidy + fees)
                earned += amount
                credited += int(amount > 0)
                block = parent
    except ValueError as error:
        raise ValueError(f"Could not read staking rewards at block {height}: {error}. "
                         "Older ranges may require an archive node.") from error
    return {"account": account, "fromHeight": start, "throughHeight": end,
            **({"rewardSource": "SCP attendance"} if attendance else {}),
            "throughHash": end_hash, "earnedGrains": earned, "creditedBlocks": credited,
            "coversAllStakingThroughEnd": not state["pos"] or start <= terminal + 1}


def format_rewards(report):
    kind = report.get("rewardSource", "staking")
    lines = [f"Account  {report.get('address') or report['account']}",
             f"Finalized blocks  {report['fromHeight']} through {report['throughHeight']} (inclusive)",
             f"Gross {kind} rewards earned  {silt_amount(report['earnedGrains'])} "
             f"across {report['creditedBlocks']} blocks",
             f"Includes {kind} subsidy and transaction fee shares credited to this account."]
    if report["coversAllStakingThroughEnd"]:
        lines.append(f"Includes all {kind} payouts since launch through the selected end block.")
    else:
        lines.append(f"Earlier {kind} payouts are outside this range.")
    return "\n".join(lines)
