"""Stake subnet alpha, score miners and buy alpha with SILT staking rewards."""
import argparse
import re
import sys
import time
from decimal import Decimal

from sdk_wallet import check_targets, local, require, supports_runtime, supports_sdk, uid_limits

BURN_TARGET = 65535


def percent(value):
    if not re.fullmatch(r"(?:100|[0-9]{1,2})(?:\.[0-9]{1,2})?", value):
        raise argparse.ArgumentTypeError("enter a percentage from 0 to 100 with up to two decimal places")
    bps = int(Decimal(value) * 100)
    if bps > 10000:
        raise argparse.ArgumentTypeError("percentage exceeds 100")
    return bps


def ticker(value):
    if not re.fullmatch(r"[A-Z][A-Z0-9]{1,11}", value) or value == "SILT":
        raise argparse.ArgumentTypeError("enter the subnet's registered alpha ticker")
    return list(value.encode("ascii"))


def price_grains(value):
    if not re.fullmatch(r"[0-9]{1,20}", value) or not 0 < int(value) < 2**64:
        raise argparse.ArgumentTypeError("enter a positive price in SILT grains per lot, within u64")
    return int(value)


def parse_scores(value):
    rows = []
    for item in value.split(","):
        try:
            name, raw = (field.strip() for field in item.split("="))
            target = BURN_TARGET if name == "burn" else int(name)
            weight = int(raw)
        except ValueError as error:
            raise argparse.ArgumentTypeError("enter UID=weight or burn=weight, separated by commas") from error
        if name != "burn" and not 0 <= target < BURN_TARGET:
            raise argparse.ArgumentTypeError("enter a miner UID or use the name 'burn' for the burn target")
        rows.append((target, weight))
    if (len(rows) > 65535 or any(not 0 <= weight <= 65535 for _, weight in rows)
            or len({target for target, _ in rows}) != len(rows)):
        raise argparse.ArgumentTypeError("use distinct 16-bit targets and unsigned 16-bit scores")
    return sorted(rows)


READS = {"custody-offer", "grade-policy", "timed-grade", "mechanisms", "children", "roster-policy", "uid-limits", "weights-version", "weight-commitments", "validators", "balance", "position", "epoch", "buy-plan", "destination", "metagraph", "list"}

def mechanism_split(value):
    """Percentages with two decimal places; leftover u16 parts go to the first mechanism."""
    parts = [percent(item) for item in value.split(",")]
    if not 1 <= len(parts) <= 8 or sum(parts) != 10000:
        raise argparse.ArgumentTypeError("enter one to eight percentages totaling 100")
    result = [p * 65535 // 10000 for p in parts]
    result[0] += 65535 - sum(result)
    return result


def scoring_mode(args):
    if args.mode != "YumaLiquid":
        require(all(getattr(args, k, None) is None for k in ("alpha_low", "alpha_high", "steepness", "consensus_source")),
                "adaptive bond parameters require --mode YumaLiquid")
        return args.mode
    require(all(getattr(args, k, None) is not None for k in ("alpha_low", "alpha_high", "steepness", "consensus_source")),
            "provide --alpha-low, --alpha-high, --steepness and --consensus-source for adaptive bonds")
    require(1639 <= args.alpha_low <= args.alpha_high <= 65535 and -32768 <= args.steepness <= 32767,
            "adaptive bonds require 1639 <= alpha-low <= alpha-high <= 65535 and a signed 16-bit steepness")
    return {"YumaLiquid": {"low": args.alpha_low, "high": args.alpha_high, "steepness": args.steepness,
                           "consensus": args.consensus_source}}


def format_result(args, result):
    def address(account):
        return local(args.wallet_bin, "decode-address", bytes(account).hex())["address"]
    def tokens(grains):
        return format(Decimal(grains) / 10**9, "f")
    def take(raw):
        return f"{Decimal(raw) * 100 / 65535:.4f}%"
    if args.op == "custody-offer":
        if result is None:
            return "No pending key handover."
        return (f"Current custody account    {address(result['from'])}\n"
                f"Proposed ML-DSA account    {address(result['to'])}\n"
                f"Subnet policy version      {result['policy_version']}")
    if args.op == "relay-grades":
        return f"Finalized {len(result['relayed'])} timed grade(s) in this scan."
    if args.op == "grade-policy":
        if result is None:
            return "This subnet has no grading policy."
        p = result["active"]
        return (f"Minimum registered targets   {p['min_allowed_weights']}\n"
                f"Maximum share per target    {take(p['max_weights_limit'])}\n"
                f"Blocks between submissions  {p['weights_rate_limit']}\nPending change              {result['pending']}")
    if args.op == "timed-grade":
        if result is None:
            return "This validator has no pending timed grade."
        return f"Quicknet round   {result['round']}\nReveal epoch     {result['reveal_epoch']}"
    if args.op == "mechanisms":
        def shares(values):
            return "   ".join(f"{i}: {Decimal(v)*100/65535:.3f}%" for i,v in enumerate(values))
        text = "Active shares   " + shares(result["split"])
        return text + ("\nNext epoch   " + shares(result["pending"][0]) if result["pending"] else "")
    if args.op == "children":
        def family(f):
            return ", ".join(f"{address(key)} ({Decimal(prop)*100/(2**64-1):.3f}%)"
                             for prop,key in f["children"]) or "none"
        text = "Active children   " + family(result["active"]) + "   Child take " + take(result["active"]["take"])
        if result["pending"] is not None:
            text += "\nNext epoch   " + family(result["pending"]) + "   Child take " + take(result["pending"]["take"])
        return text
    if args.op == "burn":
        return (f"Burn runner stopped at finalized block {result['height']} ({result['reason'].replace('_', ' ')}).\n"
                f"{len(result['transactions'])} confirmed weight transactions   Fees {tokens(result['fees_paid'])} SILT")
    if args.op not in READS:
        receipt = result["receipt"]
        msg = (f"Finalized at block {result['height']}   {result['extrinsic_hash']}\n"
               f"Transaction fee {tokens(receipt['fee'])} SILT")
        if receipt["asset_sold"]:
            paid = result["preflight"]["action"]["Paid"]
            fee = paid["fee"]
            from_stake = "StakedBook" in fee
            limits = fee["StakedBook"]["limits"] if from_stake else fee["Book"]
            fee_asset = bytes(limits["asset"]).decode()
            source = " from the staked position" if from_stake else ""
            msg += f"   Sold {tokens(receipt['asset_sold'])} {fee_asset}{source} for the fee"
            if receipt["native_change"]:
                msg += f"   Change {tokens(receipt['native_change'])} SILT"
            if from_stake:
                amount = paid["call"]["Delegation"]["Withdraw"]["amount"]
                msg += (f"\nWithdrew {tokens(amount)} {fee_asset} to your liquid balance" if amount is not None
                        else f"\nClosed the position and returned its remaining {fee_asset} to your liquid balance")
        return msg
    if args.op == "roster-policy":
        if result is None:
            return "This subnet has no epoch roster."
        cap = result["capacity"] or "mechanism maximum"
        rule = result["replacement"]
        if rule is None:
            return f"UID ceiling   {cap}\nFull roster   Wait for a vacancy"
        fallback = rule["min_nonimmune"]
        return (f"UID ceiling   {cap}\nFull roster   Replace the lowest-emission eligible UID"
                f"\nNewcomer immunity   {rule['immunity_blocks']} blocks"
                f"\nProtected owner UIDs   {rule['owner_protected']}"
                f"\nSubtensor immunity fallback   {'disabled' if fallback is None else fallback}")
    if args.op == "uid-limits":
        lines = [f"{name}   {row['roster']} UIDs   permit setting up to {row['permits']}   "
                 f"{row['weight_targets']} scoring targets" for name, row in result.items() if row]
        return "\n".join([*lines, "Null elects one scoring validator from its roster."])
    if args.op == "buy-plan":
        if result is None:
            return "No automatic purchase configured."
        asset = bytes(result["asset"]).decode()
        due = result["next_execution"]
        return (f"Buy {asset} with {result['bps'] / 100:g}% of chain staking earnings\n"
                f"Spending cap per purchase {tokens(result['max_spend'])} SILT   Reserved {tokens(result['pending'])} SILT\n"
                f"Price ceiling {result['max_price']} SILT grains per lot   Earliest execution {due if due is not None else 'after new earnings'}")
    if args.op == "validators":
        lines = []
        for (account, v), effective, status in zip(result["entries"], result["epoch_takes"], result["epoch_status"]):
            row = f"{address(account)}   {tokens(v['stake'])} staked   published commission {take(v['take'])}"
            if effective is not None:
                row += f"   current epoch {take(effective)}"
            if result["epoch_mode"] is None:
                row += "   no epoch policy"
            elif status["uid"] is None:
                row += "   outside the epoch roster"
            else:
                permit = "scoring permit" if status["permitted"] else "no scoring permit"
                row += f"   UID {status['uid']}   {permit}"
            if status["last_dividend"] is not None:
                row += f"   last epoch gross dividend {tokens(status['last_dividend'])} {bytes(args.ticker).decode()}"
            lines.append(row)
        if lines and result["epoch_mode"] == "Null":
            lines.append("Null allocates the validator reward budget by enrolled stake. A scoring permit controls weight submission.")
        if result["next_after"] is not None:
            lines.append("Next page: --after " + address(result["next_after"]))
        return "\n".join(lines) or "No registered subnet validators."
    if args.op == "weights-version":
        return f"Minimum weights version: {result['minimum']}\nPending change: {result['pending']}"
    if args.op == "weight-commitments":
        p = result["policy"]
        return f"Manual reveal period: {p['period']} epochs (0 is disabled)\nEpoch: {p['epoch']}\nQueued commitments: {len(result['commits'])}\nPending change: {p['pending']}"
    if args.op == "metagraph":
        lines = [f"Subnet {result['netuid']}  {result['symbol']}   Finalized block {result['block']}",
                 "UID  Permit   Alpha stake   Hotkey   Axon"]
        if getattr(args, "keys", False):
            lines.pop()
        for row in result["neurons"]:
            if getattr(args, "keys", False):
                lines.append(f"UID {row['uid']}\n  Work hotkey ({row['hotkey_type']})   {row['hotkey']}\n"
                             f"  Custody coldkey ({row['coldkey_type']})   {row['coldkey']}\n"
                             f"  Silt receiving address   {row['custody_address']}\n"
                             f"  Stable staking address   {row['staking_address']}")
                continue
            ep = row["axon"]
            endpoint = "—"
            if ep:
                host = f"[{ep['ip']}]" if ep["ip_type"] == 6 else ep["ip"]
                endpoint = f"{host}:{ep['port']}"
            lines.append(f"{row['uid']:>3}  {'yes' if row['validator_permit'] else 'no':>6}  "
                         f"{tokens(row['stake_grains']):>12}   {row['hotkey']}   {endpoint}")
        return "\n".join(lines)
    if args.op == "list":
        if not result["subnets"]:
            return f"No subnets on this page at finalized block {result['height']}."
        lines = ["Netuid  Alpha"] + [f"{row['netuid']!s:>6}  {row['symbol']}" for row in result["subnets"]]
        if result["next_after"]:
            lines.append(f"Next page: --after {result['next_after']}")
        return "\n".join(lines)
    if args.op == "balance":
        return f"Free balance   {tokens(result['balance'])} {bytes(args.ticker).decode()}   (finalized block {result['height']})"
    if args.op == "position":
        unit = bytes(args.ticker).decode()
        return f"Redeemable {tokens(result['stake'])} {unit}\nNet staking earnings {tokens(result['earned'])} {unit}"
    if args.op == "destination":
        return address(result)
    if result is None:
        return "This subnet has no epoch policy."
    cfg = result["config"]
    lines = [f"{cfg['mode']}   {cfg['tempo']} blocks per epoch   Last settled through block {result['through']}"]
    if result.get("pending"):
        lines.append(f"Scheduled configuration after block {result['pending']['effective_after']}")
    if "burn" in result:
        unit = bytes(args.ticker).decode()
        burn = result["burn"]
        lines.append(f"Miner rewards burned last epoch: {tokens(burn['last_burn'])} {unit}"
                     f"   Total burned: {tokens(burn['burned'])} {unit}")
        lines.append(f"Gross issued: {tokens(burn['issued'])} {unit}   Circulating: {tokens(burn['circulating'])} {unit}")
    for uid, member in enumerate(result["members"]):
        if member:
            role = "scoring permit" if member["permitted"] else "participant"
            text = f"UID {uid}   {address(member['account'])}   {role}"
            if member.get("weights"):
                weights = [f"{'burn' if target == BURN_TARGET else target}={weight}"
                           for target, weight in member["weights"]]
                text += "   Weights " + ", ".join(weights)
            lines.append(text)
    return "\n".join(lines)


REVIEWABLE = {
    "transfer-alpha": "Send alpha",
    "stake": "Add alpha stake",
    "withdraw": "Remove alpha stake",
    "switch": "Move alpha stake",
    "buy-stake": "Buy and stake alpha",
    "withdraw-sell": "Unstake and sell alpha",
}


def single_transaction(op):
    return op not in READS and op not in ("prepare-reveal", "burn", "relay-grades")


SUBNET_HELP = ("Mainnet subnet registration opens after the first finalized staking block. "
               "Trading needs a registered subnet and funded orders. "
               "Practice on your own staking localnet, or view the test-token replay at https://localnet.siltapp.io/#trade.")


def arguments(parser, amount, execution_options=None):
    commands = parser.add_parser("subnet", aliases=["subnets"], help="find subnets, stake alpha and manage participants",
                                 usage="%(prog)s [OPTIONS] ACTION ...", description=SUBNET_HELP,
                                 epilog="Start here\n  siltcli subnet list\n  siltcli subnet metagraph TICKER"
                                        "\n  siltcli subnet stake TICKER VALIDATOR AMOUNT --dry-run")
    commands.set_defaults(command="subnet")
    group = commands.add_subparsers(dest="op", title="subnet actions", metavar="ACTION")
    private = group.add_parser("prepare-reveal", help="prepare an owner-only salted grade file offline")
    private.add_argument("--scores-file", required=True, help="private JSON with uids, weights, version_key")
    private.add_argument("--output", required=True, help="new private file to retain until reveal")
    for name, help_text in {
        "custody-offer": "inspect a pending subnet owner or linked operator handover",
        "offer-custody": "offer your existing role to a new ML-DSA-65 custody account",
        "accept-custody": "accept an offered role with the replacement ML-DSA-65 wallet",
        "cancel-custody": "revoke your pending role offer",
        "transfer-alpha": "send spendable subnet alpha directly to another account",
        "roster-policy": "show the subnet owner's UID ceiling, replacement and immunity policy",
        "set-roster-policy": "choose a UID ceiling and how new participants join a full subnet",
        "claim-uid": "pay or prove admission and register a UID in one transaction",
        "mechanisms": "show each mechanism’s share of the subnet reward",
        "set-mechanisms": "schedule a percentage split across simultaneous grading mechanisms",
        "children": "show a validator’s active and scheduled child hotkeys",
        "set-children": "delegate scoring weight from an operator to child hotkeys",
        "child-take": "set the share kept on dividends earned from parents",
        "uid-limits": "show roster capacity, validator permits and score-row limits for each mechanism",
        "create": "register a new open-admission epoch subnet",
        "mode": "schedule a scoring mode for your editable epoch subnet",
        "cancel-mode": "cancel a pending change to this subnet's scoring mode",
        "validators": "show a page of subnet validators, stake and commissions",
        "balance": "show spendable subnet alpha at a finalized block",
        "position": "show your redeemable subnet stake and earnings",
        "commission": "register or set your subnet validator commission",
        "stake": "delegate a subnet's spendable alpha",
        "switch": "move subnet stake between validators",
        "withdraw": "unstake alpha from a subnet validator into your spendable alpha balance",
        "withdraw-sell": "withdraw an exact quantity and sell it into funded bids at your price limit",
        "buy-stake": "buy an exact quantity and stake it in one transaction",
        "destination": "show the staking destination of epoch miner rewards",
        "set-destination": "select the validator for your miner rewards",
        "epoch": "show epoch configuration, registered UIDs and scores",
        "metagraph": "show subnet UIDs, hotkeys, stake, permits and advertised axons",
        "list": "list subnet IDs and alpha symbols at a finalized block",
        "serve-axon": "publish this subnet participant's service address",
        "prepare-hotkey": "authorize a work hotkey from the custody wallet",
        "accept-hotkey": "accept the custody wallet's invitation using your work key",
        "cancel-hotkey": "cancel the pending hotkey invitation",
        "retire-hotkey": "release the work UID from the custody wallet",
        "hotkey-commission": "set the validator's commission from the custody wallet",
        "weights-version": "show the minimum accepted scoring software version",
        "grade-policy": "show grading coverage, maximum share and cooldown",
        "schedule-grade-policy": "set grading limits at the next epoch",
        "timed-weights": "submit encrypted grades for automatic Quicknet reveal",
        "timed-grade": "inspect a validator's pending encrypted grade",
        "relay-grades": "run a fee-paying reveal relay for selected validators",
        "schedule-weights-version": "schedule a new minimum weights version at the next epoch",
        "schedule-commit-reveal": "schedule a manual reveal period (zero disables it)",
        "commit-weights": "submit the commitment for a private reveal file",
        "reveal-weights": "reveal the exact weights from a previously committed file",
        "weight-commitments": "inspect reveal policy and a validator's pending commits",
        "enroll": "take an available epoch UID",
        "resign": "release your epoch UID",
        "weights": "submit relative weights to miners or the burn target",
        "burn": "keep your validator's weight on the burn target until a block height",
        "settle": "settle a completed epoch",
        "buy-plan": "show your automatic alpha purchase plan",
        "set-buy-plan": "use a percentage of future SILT staking earnings to buy one subnet's alpha",
        "cancel-buy-plan": "stop automatic purchases and return unused SILT",
    }.items():
        aliases = {"enroll": ["register"], "weights": ["set-weights"], "metagraph": ["show"], "withdraw": ["unstake"]}
        p = group.add_parser(name, aliases=aliases.get(name, []), help=help_text, description=help_text, epilog=SUBNET_HELP)
        p.set_defaults(op=name)
        if execution_options and single_transaction(name):
            execution_options(p)
        if name == "set-children":
            p.usage = "%(prog)s (TICKER | --netuid NETUID) OPERATOR [ADDRESS=PERCENT ...] [options]"
            p.add_argument("--netuid", type=int, help="numeric subnet ID in place of TICKER")
            p.add_argument("family", nargs="+", metavar="ARG",
                           help="subnet ticker (unless using --netuid), operator, then child links; omit links to clear")
        elif name not in ("uid-limits", "list", "buy-plan", "cancel-buy-plan", "create", "set-buy-plan"):
            ref = p.add_mutually_exclusive_group(required=True)
            ref.add_argument("ticker", nargs="?", type=ticker)
            ref.add_argument("--netuid", type=int, help="numeric subnet ID (SDK v16)")
        elif name in ("create", "set-buy-plan"):
            p.add_argument("ticker", type=ticker, help="subnet alpha ticker, such as VEC or SCI")
        if name in ("custody-offer", "offer-custody", "accept-custody", "cancel-custody"):
            p.add_argument("--operator", help="stable staking address of a linked UID; omit for subnet ownership")
            if name == "offer-custody":
                p.add_argument("--to", required=True, help="replacement ML-DSA custody account")
            if name == "accept-custody":
                p.add_argument("--from", dest="previous", required=True, help="current Silt custody account")
        if name == "transfer-alpha":
            p.add_argument("amount", type=amount)
            p.add_argument("--to", required=True, help="recipient custody address")
        if name == "set-mechanisms":
            p.add_argument("split", type=mechanism_split, help="percentages totaling 100, e.g. 70,30")
        if name in ("children", "child-take"):
            p.add_argument("operator", help="operator or active work-key address")
            if name == "child-take":
                p.add_argument("percent",type=percent)
        if name in ("weights","metagraph","weight-commitments","commit-weights","reveal-weights","relay-grades","timed-grade","timed-weights","commit-timed-weights"):
            p.add_argument("--mechanism",type=int,choices=range(8),default=0)
        if name == "serve-axon":
            p.add_argument("--ip", required=True)
            p.add_argument("--port", type=int, required=True)
            p.add_argument("--version", type=int, default=0)
            p.add_argument("--protocol", type=int, default=4)
        if name == "metagraph":
            p.add_argument("--keys", action="store_true", help="show custody, work and stable staking addresses")
            p.add_argument("--block", type=int, help="read at a finalized block height")
        if name == "list":
            p.add_argument("--after", type=ticker)
            p.add_argument("--limit", type=int, default=32)
        if name in ("claim-uid", "enroll"):
            p.add_argument("--max-admission", type=amount, default=0, help="maximum fee in the gate currency (SILT or subnet alpha)")
            p.add_argument("--proof-nonce", type=int, help="nonce satisfying the subnet's PoW gate")
            p.add_argument("--coldkey", help="coldkey which authorized this work key")
        if name == "set-roster-policy":
            p.add_argument("--capacity", type=int, help="owner ceiling (default uses the mechanism maximum)")
            p.add_argument("--when-full", choices=("wait", "replace"), required=True)
            p.add_argument("--immunity-blocks", type=int, default=0)
            p.add_argument("--protect-owner-uids", type=int, default=0)
            p.add_argument("--min-nonimmune", type=int,
                           help="opt in to Subtensor's immunity fallback with this mature-seat floor")
        if name == "prepare-hotkey":
            p.add_argument("hotkey", help="Silt work account receiving the invitation")
            p.add_argument("--operator", help="existing stable stake address when rotating a hotkey")
        if name == "accept-hotkey":
            p.add_argument("coldkey", help="custody account that prepared the invitation")
        if name in ("retire-hotkey", "hotkey-commission"):
            p.add_argument("operator", help="stable subnet staking address shown in the metagraph")
        if name == "schedule-commit-reveal":
            p.add_argument("--period",type=int,required=True,help="reveal delay in epochs, 1–100, or 0 for public weights")
        if name == "schedule-grade-policy":
            p.add_argument("--min-allowed-weights", type=int, required=True)
            p.add_argument("--max-weights-limit", type=int, required=True, help="share in 65535ths")
            p.add_argument("--weights-rate-limit", type=int, required=True, help="cooldown in blocks")
        if name == "timed-weights":
            p.add_argument("--scores-file", required=True, help="local JSON file with uids, weights and version_key")
        if name in ("timed-grade", "relay-grades"):
            p.add_argument("--operator", action="append" if name == "relay-grades" else "store", required=True,
                           help="validator's stable staking address")
        if name == "relay-grades":
            p.add_argument("--once", action="store_true", help="scan once and exit")
            p.add_argument("--poll-seconds", type=int, default=3)
            p.add_argument("--pulse-directory", help="read <round>.json Quicknet pulses locally instead of fetching them")
        if name == "schedule-weights-version":
            p.add_argument("--minimum", type=int, required=True, help="unsigned 64-bit minimum scoring software version")
        if name in ("weights", "burn"):
            p.add_argument("--version-key", type=int, default=0, help="unsigned 64-bit scoring software version")
        if name in ("commit-weights", "reveal-weights"):
            p.add_argument("--reveal-file", required=True, help="private JSON file holding uids, weights, salt and version_key")
        if name == "weight-commitments":
            p.add_argument("--validator",help="work key to inspect (optional for policy only)")
        if name == "hotkey-commission":
            p.add_argument("percent", type=percent)
        if name in ("create", "mode"):
            p.add_argument("--permits", type=int, default=32 if name == "create" else None,
                           help="maximum validators with a permit in each epoch")
            p.add_argument("--mode", choices=("Yuma", "Null", "YumaLiquid"), default="Yuma", required=name == "mode")
            p.add_argument("--alpha-low", type=int, help="lower adaptive bond coefficient (units of 1/65535)")
            p.add_argument("--alpha-high", type=int, help="upper adaptive bond coefficient (units of 1/65535)")
            p.add_argument("--steepness", type=int, help="adaptive bond sigmoid steepness")
            p.add_argument("--consensus-source", choices=("Auto", "Current", "Previous"))
            p.add_argument("--tempo", type=int, required=name == "create", help="produced blocks per scoring period")
        if name == "create":
            p.add_argument("--miner-percent", type=percent, default=4100)
            p.add_argument("--owner-percent", type=percent, default=1800)
            p.add_argument("--max-burn", type=amount, required=True, help="maximum registration burn in SILT")
            p.add_argument("--lot-grains", type=int, required=True, help="alpha grains per market lot")
            p.add_argument("--fixed", action="store_true", help="permanently freeze these rules at registration")
        if name in ("position", "stake", "withdraw", "withdraw-sell", "buy-stake", "switch"):
            p.add_argument("validator", help="validator staking address")
        if name == "switch":
            p.add_argument("to_validator")
        if name in ("stake", "buy-stake", "withdraw-sell"):
            p.add_argument("amount", type=amount, help="quantity in units of this subnet's alpha")
        if name == "withdraw-sell":
            p.add_argument("--min-price", type=price_grains, required=True, help="minimum SILT grains per lot")
        if name in ("switch", "withdraw"):
            p.add_argument("amount", type=lambda s: None if s == "all" else amount(s), help="amount of alpha or all")
        if name in ("buy-stake", "set-buy-plan"):
            p.add_argument("--max-price", type=price_grains, required=True, help="maximum SILT grains per subnet market lot")
            p.add_argument("--max-spend", type=amount, required=True, help="maximum SILT per purchase")
        if name in ("commission", "set-buy-plan"):
            p.add_argument("percent", type=percent)
        if name == "weights":
            p.add_argument("scores", type=parse_scores, help="UID=weight or burn=weight, separated by commas")
        if name == "burn":
            p.add_argument("--until-block", type=int, required=True, help="stop renewing at this finalized height")
        if name == "set-destination":
            p.add_argument("destination", help="validator address or self")
        if name == "validators":
            p.add_argument("--after", help="continuation cursor as a public account")
            p.add_argument("--limit", type=int, default=32)
        if name in ("balance", "position", "buy-plan", "destination"):
            p.add_argument("--address", help="inspect this public account")
        if name not in READS:
            fees = p.add_mutually_exclusive_group()
            fees.add_argument("--fee-grant", help="sponsor who granted the fee for this exact transaction")
            fees.add_argument("--fee-book", type=ticker, help="sell the chosen alpha into bids to fund the fee")
            if name == "withdraw":
                fees.add_argument("--fee-from-stake", action="store_true",
                                  help="sell tokens from this position for the fee; a numeric amount is what you receive")
            p.add_argument("--max-fee-tokens", type=amount, help="maximum amount of alpha to sell to fund the fee")
            p.add_argument("--min-fee-price", type=price_grains, help="minimum SILT grains per fee-token lot")


def weight_commitments(chain, base, operator, mechanism, block):
    if mechanism:
        return chain.query({"MechanismCommitments": dict(base, operator=operator, mechanism=mechanism)}, block)
    return chain.query({"WeightCommitments": dict(base, validator=operator)}, block)


def run(args, chain, own=None, key=None, review=None):
    def send(action):
        return review(action, (height, block)) if review else chain.send(key, action)

    height, block = chain.head()
    version = chain.call("state_getRuntimeVersion", block)
    require(supports_runtime(version, 11),
            "subnet staking and epoch operations require a supported Silt SDK runtime with subnet staking (v11 or later)")
    op = args.op
    asset = getattr(args, "ticker", None)
    if op == "set-children":
        family_args = iter(args.family)
        if args.netuid is None:
            try:
                asset = ticker(next(family_args))
            except argparse.ArgumentTypeError as error:
                raise ValueError(str(error)) from error
        operator = next(family_args, None)
        require(operator and "=" not in operator, "supply the parent operator after the subnet ticker or --netuid")
    if op == "uid-limits":
        return uid_limits(chain, None, block, version["specVersion"])
    if op == "list":
        require(supports_sdk(version["specVersion"], 16) and 1 <= args.limit <= 32, "use SDK v16 and a page size from 1 to 32")
        page = chain.query({"Subnets": dict(after=args.after, limit=args.limit)}, block)
        rows = [dict(symbol=bytes(a).decode(), netuid=chain.query({"Netuid":{"asset": a}}, block)) for a in page["ids"]]
        cursor = page["next_after"]
        return dict(block=block, height=height, subnets=rows, next_after=bytes(cursor).decode() if cursor else None)
    directory_calls = {"prepare-hotkey": "PrepareHotkey", "accept-hotkey": "AcceptHotkey",
                       "cancel-hotkey": "CancelHotkey", "retire-hotkey": "RetireHotkey",
                       "hotkey-commission": "SetHotkeyCommission"}
    if op in directory_calls:
        require(supports_sdk(version["specVersion"], 16), "independent hotkeys require Silt SDK v16")
    if op == "metagraph" or op == "serve-axon" or getattr(args, "netuid", None) is not None:
        from silt_subtensor import resolve, subnet_graph
        if op == "metagraph" and args.block is not None:
            require(0 <= args.block <= height, "requested height is not finalized")
            height, block = args.block, chain.call("chain_getBlockHash", args.block)
            version = chain.call("state_getRuntimeVersion", block)
        require(supports_runtime(version, 16), "discovery requires Silt SDK v16")
        ref = args.netuid if args.netuid is not None else asset
        if op == "metagraph":
            return subnet_graph(chain, ref, height, block, mechid=getattr(args,"mechanism",0))
        if args.netuid is not None:
            asset, _ = resolve(chain, ref, block)
            args.ticker = asset
    base = {"asset": asset}
    # Several holder queries return the protocol default even for an unregistered ticker.
    if asset is not None and op in READS and op not in ("balance", "validators", "metagraph") and args.netuid is None:
        if version["specVersion"] >= 16:
            require(chain.query({"Netuid": base}, block) is not None, f"unknown subnet {bytes(asset).decode()}")
        else:
            chain.query({"Subnet": base}, block)  # Older runtimes report an error here for unknown assets.
    if op == "transfer-alpha":
        call = {"Transfer": dict(id=asset, to=chain.account(args.to), amount=args.amount)}
        action = paid_action(args, chain, height, "Subnet", call)
        return send(action)
    if op in ("custody-offer", "offer-custody", "accept-custody", "cancel-custody"):
        require(version["specVersion"] >= 31, "role handover requires Silt SDK v31")
        fields = dict(base, role={"Operator": chain.account(args.operator)} if args.operator else "SubnetOwner")
        if op == "custody-offer":
            return chain.query({"CustodyOffer": fields}, block)
        if op == "offer-custody":
            call = {"Offer": dict(fields, successor=chain.account(args.to))}
        elif op == "accept-custody":
            call = {"Accept": dict(fields, previous=chain.account(args.previous))}
        else:
            call = {"Cancel": fields}
        return send(paid_action(args, chain, height, "Custody", call))
    mechanism = getattr(args, "mechanism", 0)
    if mechanism:
        require(version["specVersion"] >= 18, "secondary mechanisms require SDK v18")
    if op in ("grade-policy", "schedule-grade-policy", "timed-grade", "timed-weights", "relay-grades"):
        require(version["specVersion"] >= 18, "grading controls and encrypted weights require SDK v18")
        if op == "grade-policy":
            return chain.query({"GradePolicy": base}, block)
        if op == "timed-grade":
            who=chain.account(args.operator)
            if mechanism:
                return chain.query({"MechanismCommitments":dict(base,operator=who,mechanism=mechanism)},block)["envelope"]
            return chain.query({"TimedGrade":dict(base,operator=who)},block)
        if op == "schedule-grade-policy":
            require(0 <= args.min_allowed_weights <= 65535 and 0 <= args.max_weights_limit <= 65535 and
                    0 <= args.weights_rate_limit < 2**32, "invalid coverage, weight limit or cooldown")
            limits = {field: getattr(args, field) for field in ("min_allowed_weights", "max_weights_limit", "weights_rate_limit")}
            rules = chain.query({"Subnet": base}, block)["subnet"]
            call = {"ScheduleGradePolicy": {**base, "version": rules["version"], "limits": limits}}
        else:
            from silt_timed_grades import encrypted_submission, from_file, serve
            if op == "relay-grades":
                return serve(chain, key, asset, [chain.account(v) for v in args.operator],
                             lambda h,c: paid_action(args, chain, h, "Epoch", c), args.once, args.poll_seconds,
                             args.pulse_directory,mechanism)
            fields = encrypted_submission(chain, asset, key, *from_file(args.scores_file), height, block,mechanism)
            call = ({"MechanismGrade":dict(base,mechanism=mechanism,grade={"Timed":fields})} if mechanism
                    else {"CommitTimedWeights": {**base, **fields}})
        return send(paid_action(args, chain, height, "Epoch", call))
    if op in ("mechanisms","set-mechanisms","children","set-children","child-take"):
        require(version["specVersion"] >= 18,"this operation requires SDK v18")
        if op == "mechanisms":
            return chain.query({"Mechanisms":base},block)
        if op == "set-mechanisms":
            net=chain.query({"Subnet":base},block)["subnet"]
            call={"ScheduleMechanisms":dict(base,version=net["version"],split=args.split)}
        else:
            fields=dict(base,operator=chain.account(operator if op == "set-children" else args.operator))
            if op == "children":
                return chain.query({"ChildKeys":fields},block)
            if op == "child-take":
                call={"SetChildTake":dict(fields,take=args.percent*65535//10000)}
            else:
                links=[]
                total=0
                for link in family_args:
                    addr,sep,raw=link.rpartition("=")
                    require(sep and addr,"expected ADDRESS=PERCENT")
                    try:
                        weight = percent(raw)
                    except argparse.ArgumentTypeError as error:
                        raise ValueError(str(error)) from error
                    require(weight>0,"child proportion must be positive")
                    total+=weight
                    links.append([weight*(2**64-1)//10000,chain.account(addr)])
                require(len(links)<=5 and total<=10000,"use at most five children totaling at most 100 percent")
                call={"SetChildren":dict(fields,children=links)}
        return send(paid_action(args, chain, height, "Epoch", call))

    if op == "enroll" and version["specVersion"] < 18:
        require(not (getattr(args, "coldkey", None) or getattr(args, "max_admission", 0)
                     or getattr(args, "proof_nonce", None) is not None), "atomic admission options require SDK v18")
    if op in ("roster-policy", "set-roster-policy", "claim-uid") or (op == "enroll" and version["specVersion"] >= 18):
        require(supports_sdk(version["specVersion"], 18), "roster policy and atomic registration require SDK v18")
        if op == "roster-policy":
            return chain.query({"RosterPolicy": base}, block)
        v = chain.query({"Subnet": base}, block)["subnet"]["version"]
        if op in ("claim-uid", "enroll"):
            nonce = getattr(args, "proof_nonce", None)
            require(nonce is None or 0 <= nonce < 2**64, "invalid admission proof nonce")
            cold = chain.account(args.coldkey) if getattr(args, "coldkey", None) else None
            call = {"RegisterUid": dict(id=asset, version=v, proof_nonce=nonce, coldkey=cold,
                                        max_admission=getattr(args, "max_admission", 0))}
            return send(paid_action(args, chain, height, "Subnet", call))
        require(args.capacity is None or 0 < args.capacity < 65535, "invalid UID ceiling")
        require(0 <= args.immunity_blocks < 2**32 and 0 <= args.protect_owner_uids < 65535
                and (args.min_nonimmune is None or 0 <= args.min_nonimmune < 65535), "invalid immunity setting")
        require(args.when_full == "replace" or not (args.immunity_blocks or args.protect_owner_uids or args.min_nonimmune is not None),
                "immunity settings require --when-full replace")
        replacement = (dict(immunity_blocks=args.immunity_blocks, owner_protected=args.protect_owner_uids,
                            min_nonimmune=args.min_nonimmune) if args.when_full == "replace" else None)
        call = {"SetRosterPolicy": dict(base, version=v, policy=dict(capacity=args.capacity, replacement=replacement))}
        return send(paid_action(args, chain, height, "Epoch", call))
    if op in ("weights-version", "schedule-weights-version"):
        require(supports_sdk(version["specVersion"], 16), "weights version policy requires SDK v16")
        if op == "weights-version":
            return chain.query({"WeightsVersion": base}, block)
        require(0 <= args.minimum < 2**64, "minimum weights version must be an unsigned 64-bit integer")
        net = chain.query({"Subnet": base}, block)["subnet"]
        call = {"ScheduleWeightsVersion": dict(base, version=net["version"], minimum=args.minimum)}
        return send(paid_action(args, chain, height, "Epoch", call))
    if op in ("weights", "burn"):
        if op == "weights":
            check_targets([target for target, _ in args.scores], uid_limits(chain, asset, block, version["specVersion"])["current"])
        require(0 <= args.version_key < 2**64, "weights version must be an unsigned 64-bit integer")
        require(args.version_key == 0 or supports_sdk(version["specVersion"], 16), "versioned weights require SDK v16")
    if op in ("weight-commitments", "schedule-commit-reveal", "commit-weights", "reveal-weights"):
        require(supports_sdk(version["specVersion"], 16), "manual weight commitments require SDK v16")
        if op == "weight-commitments":
            validator = chain.account(args.validator) if args.validator else [0]*32
            return weight_commitments(chain, base, validator, mechanism, block)
        if op == "schedule-commit-reveal":
            require(0 <= args.period <= 100, "choose a reveal period between 0 and 100")
            rules = chain.query({"Subnet":base},block)["subnet"]
            call = {"ScheduleCommitReveal": {**base,"version":rules["version"],"period":args.period}}
        else:
            from silt_weight_commits import fields_from_file, wallet_hotkey, weight_hash
            fields = fields_from_file(args.reveal_file, wallet_hotkey(chain.wallet, key, version))
            check_targets(fields["uids"], uid_limits(chain, asset, block, version["specVersion"])["current"])
            minimum = chain.query({"WeightsVersion":base},block)["minimum"]
            require(fields["version_key"] >= minimum, f"weights version is below the subnet minimum of {minimum}")
            netuid = chain.query({"Netuid":base},block)
            if op == "commit-weights":
                payload = {"commit_hash": list(weight_hash(netuid, fields, mechanism))}
                name, scoped_name = "CommitWeights", "Commit"
            else:
                queued = weight_commitments(chain, base, chain.account(own), mechanism, block)
                policy = queued["policy"]
                require(policy["period"], "manual commit/reveal is disabled")
                digest = list(weight_hash(netuid, fields, mechanism))
                windows = [c["epoch"] + policy["period"] for c in queued["commits"] if c["hash"] == digest]
                require(windows, "no finalized commitment matches this wallet and reveal file")
                last = max(windows)
                require(last >= policy["epoch"],
                        f"weight commitment expired after epoch {last} (current epoch {policy['epoch']})")
                payload = fields
                name, scoped_name = "RevealWeights", "Reveal"
            call = {name: {**base, **payload}}
            if mechanism:
                call = {"MechanismGrade": dict(base, mechanism=mechanism, grade={scoped_name: payload})}
        return send(paid_action(args, chain, height, "Epoch", call))
    if op == "epoch":
        epoch = chain.query({"SubnetEpoch": base}, block)
        if epoch is not None and version["specVersion"] >= 15:
            return {**epoch, "burn": chain.query({"SubnetBurn": base}, block)}
        return epoch
    if op == "burn" or (op == "weights" and any(target == BURN_TARGET for target, _ in args.scores)):
        require(version["specVersion"] >= 15, "the burn target requires Silt SDK runtime v15")
        net = chain.query({"Subnet": base}, block)["subnet"]
        policy = net["rules"]["policy"]
        require(isinstance(policy, dict) and "Epoch" in policy, "burn weights require an epoch subnet")
        require(net["issued"] > 0 or policy["Epoch"]["config"]["mode"] == "Null",
                "Yuma burn weights require a funded validator after fair-launch bootstrap")
        if op == "burn":
            return maintain_burn(args, chain, key, chain.account(own), height, block, version["specVersion"])
    if op == "validators":
        page = chain.query({"SubnetValidators": dict(base, after=chain.account(args.after) if args.after else None,
                                                     limit=args.limit)}, block)
        epoch = chain.query({"SubnetEpoch": base}, block)
        mode = epoch["config"]["mode"] if epoch else None
        roster = {bytes(m["account"]): (uid, m["permitted"]) for uid, m in enumerate(epoch["members"]) if m} if epoch else {}
        dividends = {bytes(account): gross for account, _, gross in epoch["last"]["payouts"]} if epoch and epoch["last"] else {}
        statuses = []
        for account, _ in page["entries"]:
            uid, permitted = roster.get(bytes(account), (None, False))
            statuses.append({"uid": uid, "permitted": permitted, "last_dividend": dividends.get(bytes(account))})
        return {**page, "epoch_mode": next(iter(mode)) if isinstance(mode, dict) else mode, "epoch_status": statuses}
    if op in ("balance", "position", "destination", "buy-plan"):
        who = chain.account(args.address or own)
        if op == "balance":
            holding = chain.query({"Holding": dict(base, account=who)}, block)
            return dict(height=height, block=block, balance=holding["balance"])
        if op == "position":
            return chain.query({"SubnetPosition": dict(base, holder=who, validator=chain.account(args.validator))}, block)
        if op == "destination":
            return chain.query({"RewardDestination": dict(base, account=who)}, block)
        return chain.query({"RewardBuyPlan": {"account": who}}, block)

    family = "Delegation"
    if op in ("create", "mode") and args.tempo is not None:
        require(2 <= args.tempo <= 2**32 - 2 - height, "tempo must fit a future scoring period of at least two blocks")
    if op == "create":
        require(args.miner_percent + args.owner_percent <= 10000, "miner and owner shares exceed 100 percent")
        limit = uid_limits(chain, None, block, version["specVersion"])["null" if args.mode == "Null" else "yuma"]["permits"]
        require(1 <= args.permits <= limit, f"choose between one and {limit} validator permits for {args.mode}")
        require(args.lot_grains > 0 and 10**9 % args.lot_grains == 0, "market lot must evenly divide one unit of alpha")
        config = dict(mode=scoring_mode(args), tempo=args.tempo, permits=args.permits, activity_cutoff=min(2**32 - 1, args.tempo * 2),
                      bonds_moving_average=900000, kappa=32767, bonds_penalty=65535)
        split = dict(miner=args.miner_percent, owner=args.owner_percent,
                     reviewers=10000-args.miner_percent-args.owner_percent)
        family = "Subnet"
        call = {"Register": dict(id=asset, rules=dict(policy={"Epoch": {"config": config}}, admission="Open", split=split),
                                 fixed=args.fixed, lot_size=args.lot_grains, max_burn=args.max_burn, bootstrap_miner=None)}
    elif op in ("mode", "cancel-mode"):
        net = chain.query({"Subnet": base}, block)["subnet"]
        require(not net["fixed"] and "Epoch" in net["rules"]["policy"], "requires an editable epoch subnet")
        family = "Epoch"
        if op == "cancel-mode":
            call = {"CancelConfig": dict(base, version=net["version"])}
        else:
            config = dict(net["rules"]["policy"]["Epoch"]["config"], mode=scoring_mode(args))
            limit = uid_limits(chain, None, block, version["specVersion"])["null" if args.mode == "Null" else "yuma"]["permits"]
            if args.permits is not None:
                config["permits"] = args.permits
            require(1 <= config["permits"] <= limit, f"choose between one and {limit} validator permits for {args.mode}")
            if args.tempo is not None:
                config.update(tempo=args.tempo, activity_cutoff=max(config["activity_cutoff"], args.tempo))
            call = {"ScheduleConfig": dict(base, version=net["version"], config=config)}
    elif op == "commission":
        take = args.percent * 65535 // 10000
        limits = chain.query({"SubnetValidators": dict(base, after=None, limit=1)}, block)
        require(take <= limits["max_take"], "commission exceeds the network maximum")
        call = {"SetCommission": dict(base, take=take)}
    elif op in ("stake", "withdraw", "buy-stake", "withdraw-sell"):
        params = dict(base, validator=chain.account(args.validator), amount=args.amount)
        if op == "buy-stake":
            params.update(max_price=args.max_price, max_spend=args.max_spend)
        if op == "withdraw-sell":
            params.update(min_price=args.min_price)
        name = {"stake":"Stake", "withdraw":"Withdraw", "buy-stake":"BuyAndStake", "withdraw-sell":"WithdrawAndSell"}[op]
        call = {name: params}
    elif op == "switch":
        call = {"Switch": {**base, "from": chain.account(args.validator), "to": chain.account(args.to_validator),
                           "amount": args.amount}}
    elif op == "set-destination":
        call = {"SetRewardDestination": dict(base, validator=None if args.destination == "self" else chain.account(args.destination))}
    elif op in directory_calls:
        family = "Epoch"
        fields = dict(base)
        if op == "prepare-hotkey":
            fields.update(hotkey=chain.account(args.hotkey), operator=chain.account(args.operator) if args.operator else None)
        elif op == "accept-hotkey":
            fields.update(coldkey=chain.account(args.coldkey))
        elif op in ("retire-hotkey", "hotkey-commission"):
            fields.update(operator=chain.account(args.operator))
            if op == "hotkey-commission":
                fields["take"] = args.percent * 65535 // 10000
        call = {directory_calls[op]: fields}
    elif op == "serve-axon":
        from silt_subtensor import endpoint_data
        family = "Epoch"
        call = {"ServeAxon": dict(base, endpoint=endpoint_data(args.ip, args.port, args.version, args.protocol))}
    elif op in ("enroll", "resign", "weights", "settle"):
        family = "Epoch"
        if op == "settle":
            epoch = chain.query({"SubnetEpoch": base}, block)
            require(epoch is not None, "subnet has no active epoch to settle")
            due = epoch["through"] + epoch["config"]["tempo"]
            require(height + 1 >= due, f"epoch is not due until block {due} (latest finalized block {height})")
        name = {"enroll": "Enroll", "resign": "Resign", "weights": "SetWeights", "settle": "Settle"}[op]
        call = {name: dict(base, weights=args.scores) if op == "weights" else base}
        if op == "weights" and args.version_key:
            call = {"SetWeightsVersioned": dict(base, weights=args.scores, version_key=args.version_key)}
        if op == "weights" and getattr(args,"mechanism",0):
            require(version["specVersion"] >= 18,"secondary mechanisms require SDK v18")
            call={"SetMechanismWeights":dict(base,mechanism=args.mechanism,weights=args.scores,version_key=args.version_key)}
    else:
        family = "RewardBuy"
        if op == "set-buy-plan":
            require(args.percent > 0, "purchase percentage must be positive; use cancel-buy-plan to stop")
        call = "Cancel" if op == "cancel-buy-plan" else {"Configure": dict(base, bps=args.percent,
                                                                            max_price=args.max_price, max_spend=args.max_spend)}
    return send(paid_action(args, chain, height, family, call))


def paid_action(args, chain, height, family, call):
    fee = "Native"
    if args.fee_grant:
        fee = {"Grant": {"sponsor": chain.account(args.fee_grant)}}
    fee_from_stake = getattr(args, "fee_from_stake", False)
    if args.fee_book or fee_from_stake:
        require(args.max_fee_tokens and args.min_fee_price and args.min_fee_price > 0,
                "a fee sale requires --max-fee-tokens and --min-fee-price")
        limits = {"asset": args.ticker if fee_from_stake else args.fee_book, "min_price": args.min_fee_price,
                  "max_tokens": args.max_fee_tokens, "max_change": None, "valid_until": height + 32}
        fee = ({"StakedBook": {"validator": call["Withdraw"]["validator"], "limits": limits}} if fee_from_stake
               else {"Book": limits})
    else:
        require(args.max_fee_tokens is None and args.min_fee_price is None,
                "fee sale limits require --fee-book or --fee-from-stake")
    return {"Paid": {"fee": fee, "call": {family: call}}}


def maintain_burn(args, chain, key, actor, height, block, initial_version):
    end = args.until_block
    require(0 < end < 2**32, "choose a positive block height within u32")
    base = {"asset": args.ticker}
    transactions = []
    previous = registration = None
    reason = "until_block"
    while height < end:
        epoch = chain.query({"SubnetEpoch": base}, block)
        operator = actor
        if initial_version >= 16:
            neurons = chain.query({"Neurons": base}, block) or []
            operator = next((n["account"] for n in neurons if n["hotkey"] == actor), None)
            commitments = chain.query({"WeightCommitments": dict(base, validator=actor)}, block)
            require(not commitments["policy"]["period"], "the burn runner needs public weights; use commit/reveal on this subnet")
            minimum = chain.query({"WeightsVersion": base}, block)["minimum"]
            require(args.version_key >= minimum, f"weights version is below the subnet minimum of {minimum}")
        member = next((m for m in epoch["members"] if m and m["account"] == operator), None) if epoch else None
        if not member or not member["permitted"] or (registration is not None and registration != member["registered"]):
            require(previous is not None, "this account needs a current subnet scoring permit to run burn code")
            reason = "permit_lost"
            break
        registration = member["registered"]
        updated, weights = member["updated"], member["weights"]
        burn_only = [uid for uid, weight in weights if weight > 0] == [BURN_TARGET]
        row = (updated, weights)
        if not burn_only and previous is not None and (transactions or previous != row):
            reason = "grading_resumed"
            break
        previous = row
        cutoff = epoch["config"]["activity_cutoff"]
        refresh = (epoch["config"]["mode"] != "Null" and updated + cutoff < end
                   and height >= updated + max(1, cutoff // 2))
        if not burn_only or refresh:
            call = {"SetWeights": dict(base, weights=[(BURN_TARGET, 65535)])}
            if args.version_key:
                call = {"SetWeightsVersioned": dict(base, weights=[(BURN_TARGET, 65535)], version_key=args.version_key)}
            action = paid_action(args, chain, height, "Epoch", call)
            preview = chain.prepare(key, action)
            if preview["block"] == block:
                # Pin the nonce to the same state as the inspected row. A concurrent grade
                # cannot be overwritten by an automatic retry with the next nonce.
                require(preview["account"] == actor, "preflight signer differs from the validator")
                record = chain.send_prepared(key, action, preview)
                fee = record["receipt"]["fee"]
                transactions.append({k: record[k] for k in ("height", "block", "tx_id")})
                transactions[-1]["fee"] = fee
                if not args.json:
                    print(f"Burn weights confirmed at block {record['height']}   Fee {Decimal(fee)/10**9:f} SILT",
                          file=sys.stderr, flush=True)
        while True:
            next_height, next_block = chain.head()
            if next_block != block:
                break
            time.sleep(0.5)
        require(next_height > height, "finalized chain moved backwards")
        height, block = next_height, next_block
        if height < end:
            version = chain.call("state_getRuntimeVersion", block)
            require(supports_runtime(version, 11) and version["specVersion"] == initial_version,
                    "runtime changed during burn maintenance")
    return dict(reason=reason, height=height, until_block=end, transactions=transactions,
                fees_paid=sum(tx["fee"] for tx in transactions))
