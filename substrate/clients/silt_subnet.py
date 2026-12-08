"""Stake subnet alpha, score miners and buy alpha with SILT staking rewards."""
import argparse
import json
import re
import shlex
import sys
import time
from decimal import Decimal

from sdk_wallet import is_scp_runtime, scp_wallet_state, check_targets, is_subnet_symbol, local, require, supports_bonded_reads, supports_runtime, supports_sdk, uid_limits

BURN_TARGET = 65535
READ_ONLY_WEIGHT_SETTINGS = ("max_weights_limit", "weights_rate_limit")
# CLI names and inclusive limits for raw v42 epoch configuration values.
EPOCH_SETTINGS = {
    "kappa": ("kappa", 1, 65535),
    "activity_cutoff": ("activity_cutoff", 0, 2**32 - 1),
    "bonds_moving_avg": ("bonds_moving_average", 0, 999999),
    "bonds_penalty": ("bonds_penalty", 0, 65535),
}
OWNER_SETTINGS = (*EPOCH_SETTINGS, "serving_rate_limit", "min_allowed_weights", "weights_version", "commit_reveal_period", "sn_owner_hotkey")
IDENTITY_FIELDS = {
    "subnet_name": ("--name", 256), "github_repo": ("--github-repo", 1024),
    "subnet_contact": ("--contact", 1024), "subnet_url": ("--url", 1024), "discord": ("--discord", 256),
    "description": ("--description", 1024), "logo_url": ("--logo-url", 1024), "additional": ("--additional", 1024),
}


def identity_arguments(parser, require_name=False):
    for field, (flag, _) in IDENTITY_FIELDS.items():
        names = list(dict.fromkeys((flag, "--" + field.replace("_", "-"))))
        parser.add_argument(*names, dest=field, required=require_name and field == "subnet_name",
                            help="public subnet " + field.replace("_", " ").removeprefix("subnet "))


def identity_text(raw):
    data = bytes(raw)
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return "0x" + data.hex()


def identity_payload(args, current=None, prompt=None):
    fields = {}
    for field, (_, limit) in IDENTITY_FIELDS.items():
        previous = (current or {}).get(field, [])
        value = getattr(args, field, None)
        if value is None and prompt:
            value = prompt(field.replace("_", " "), str, identity_text(previous))
            if value == identity_text(previous):
                value = None
        raw = previous if value is None else list(value.encode("utf-8"))
        require(len(raw) <= limit, f"{field} exceeds the {limit}-byte identity limit")
        fields[field] = raw
    return fields


def percent(value):
    if not re.fullmatch(r"(?:100|[0-9]{1,2})(?:\.[0-9]{1,2})?", value):
        raise argparse.ArgumentTypeError("enter a percentage from 0 to 100 with up to two decimal places")
    bps = int(Decimal(value) * 100)
    if bps > 10000:
        raise argparse.ArgumentTypeError("percentage exceeds 100")
    return bps


def ticker(value):
    if not is_subnet_symbol(value):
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


READS = {"create-cost", "burn-cost", "check-start", "subnet-start-schedule", "token-symbols", "get-identity", "hyperparameters", "owner-hotkey", "serving", "custody-offer", "grade-policy", "timed-grade", "mechanisms", "children", "roster-policy", "uid-limits", "weights-version", "weight-commitments", "show-weight-delegate", "validators", "balance", "position", "epoch", "buy-plan", "destination", "metagraph", "list"}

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


def owner_setting(name):
    if name not in OWNER_SETTINGS:
        raise argparse.ArgumentTypeError(
            f"unknown or owner-unsettable hyperparameter {name!r} (settable: {', '.join(sorted(OWNER_SETTINGS))})"
        )
    return name


def format_result(args, result):
    def address(account):
        return local(args.wallet_bin, "decode-address", bytes(account).hex())["address"]
    def tokens(grains):
        return format(Decimal(grains) / 10**9, "f")
    def take(raw):
        return f"{Decimal(raw) * 100 / 65535:.4f}%"
    if args.op == "show-weight-delegate":
        delegate = address(bytes.fromhex(result["delegate"])) if result["delegate"] else "none"
        return (f"Subnet {result['netuid']}   Mechanism {result['mechanism']}   Finalized block {result['height']}\n"
                f"Validator work key   {address(bytes.fromhex(result['hotkey']))}\nWeight delegate   {delegate}")
    if args.op == "token-symbols":
        return "\n".join(["Netuid  Symbol", *(f"{netuid:>6}  {symbol}" for netuid, symbol in result.items())])
    if args.op == "subnet-start-schedule":
        if result["registered_at"] == 0:
            return f"No subnet registration recorded for netuid {args.netuid} at block {result['current_block']}."
        return (f"Subnet {args.netuid}   Registered at block {result['registered_at']}\n"
                f"Earliest owner activation   {result['earliest_start_block']}\nFinalized block   {result['current_block']}")
    if args.op == "owner-hotkey" or (args.op == "hyperparameters" and args.name == "sn_owner_hotkey"):
        row = result["designation"]
        return (f"Subnet {args.netuid}   Designated owner hotkey   {address(row['hotkey'])}\n"
                f"UID   {row['uid'] if row['uid'] is not None else 'unregistered'}\n"
                f"Next change eligible   {row['next_allowed'] or 'now'}")
    if args.op == "hyperparameters":
        lines = [f"Subnet {args.netuid}   Finalized block {result['height']}"]
        for name, value in result["parameters"].items():
            pending = result["pending"].get(name)
            suffix = f"   Scheduled {pending}" if pending is not None else ""
            lines.append(f"{name:<29}{value}{suffix}")
        if result.get("owner_settable") is False:
            lines.append("Read-only through sudo set and hparams set.")
        return "\n".join(lines)
    if args.op == "get-identity":
        if result["identity"] is None:
            return f"Subnet {args.netuid} has no published identity."
        return "\n".join(f"{name.replace('_', ' '):<16} {json.dumps(value, ensure_ascii=False)}"
                         for name, value in result["identity"].items())
    if args.op == "serving":
        import ipaddress
        view = result["serving"]
        lines = [f"Subnet {args.netuid}   Hotkey {args.hotkey}", f"Serving interval   {view['rate_limit']} blocks"]
        for key in ("axon", "prometheus"):
            if row := view.get(key):
                h, ep = row
                addr = bytes(ep["ip"])
                ip = ipaddress.ip_address(addr[-4:] if ep["ip_type"] == 4 else addr)
                lines.append(f"{key.capitalize()}   {ip} port {ep['port']}   block {h}")
        if cert := view.get("certificate"):
            lines.append("Neuron certificate   0x" + bytes([cert["algorithm"], *cert["public_key"]]).hex())
        return "\n".join(lines)
    if args.op == "check-start":
        if result["legacy"]:
            state = "Legacy subnet, epochs began at registration"
        elif result["first_emission_block"] is not None:
            state = f"Started, first emission block {result['first_emission_block']}"
        elif result["height"] >= result["earliest_start_block"]:
            state = "Ready for the owner to start"
        else:
            state = f"Waiting until block {result['earliest_start_block']}"
        return (f"Subnet {result['netuid']}   {state}\nOwner   {address(result['owner'])}\n"
                f"Registered at block   {result['registered_at']}\nFinalized block   {result['height']}")
    if args.op == "create-cost":
        opening = "Open" if result["open"] else "Opens after the first finalized staking block"
        cost = result["burn_grains"]
        burn = f"{tokens(cost)} SILT" if cost is not None else "Unavailable on this runtime"
        return (f"Registration   {opening}\nRegistration burn   {burn}\n"
                f"Network fee   {tokens(result['fee_grains'])} SILT\nFinalized block   {result['height']}")
    if args.op == "burn-cost":
        cost = ("Proof of work" if result["admission"] == "Pow" else
                f"{tokens(result['amount'])} {result['currency']}")
        return (f"Subnet {result['netuid']}    Participant admission   {cost}\n"
                f"Network fee   {tokens(result['fee_grains'])} SILT\nFinalized block   {result['height']}")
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
        if moved := result.get("stake_move"):
            msg += f"\nOrigin hotkey   {moved['origin_hotkey']}\nDestination hotkey   {moved['dest_hotkey']}"
            if "origin_grains" in moved:
                msg += (f"\nOrigin stake   {tokens(moved['origin_grains'])} {moved['symbol']}"
                        f"\nDestination stake   {tokens(moved['destination_grains'])} {moved['symbol']}")
            if moved.get("lookup_error"):
                msg += f"\nStake moved. Position lookup failed: {moved['lookup_error']}"
        if trade := result.get("trade"):
            verb = "Bought and staked" if args.op == "buy-stake" else "Withdrew and sold"
            msg += f"\n{verb}   {tokens(trade['alpha_grains'])} {trade['symbol']}"
            if "position_grains" in trade:
                msg += f"\nRemaining stake   {tokens(trade['position_grains'])} {trade['symbol']}"
            if "free_silt_grains" in trade:
                msg += f"\nSpendable   {tokens(trade['free_silt_grains'])} SILT"
            if "in_kind_exit" in trade:
                msg += f"\nWithdraw remaining alpha with {trade['in_kind_exit']}"
            if trade.get("lookup_error"):
                msg += f"\nTrade finalized. Balance lookup failed: {trade['lookup_error']}"
        if args.op == "create" and "registration" in result:
            reg = result["registration"]
            msg += "\nRegistered subnet" if "ticker" not in reg else f"\nRegistered {reg['ticker']}"
            if reg.get("netuid") is not None:
                msg += f"   netuid {reg['netuid']}"
            if "burn_grains" in reg:
                msg += f"\nRegistration burn   {tokens(reg['burn_grains'])} SILT"
            if "first_epoch_due" in reg:
                msg += (f"\nFirst epoch due at block {reg['first_epoch_due']}. "
                        "A populated epoch can issue alpha when it settles.")
            elif "netuid" in reg:
                msg += f"\nCheck activation with siltcli sudo check-start --netuid {reg['netuid']}"
            if reg.get("lookup_error"):
                msg += f"\nRegistration finalized. Details lookup failed: {reg['lookup_error']}"
        if args.op == "start":
            if "lookup_error" in result:
                msg += f"\nActivation finalized. Details lookup failed: {result['lookup_error']}"
            elif result.get("activation", {}).get("first_emission_block") is not None:
                msg += f"\nFirst emission block   {result['activation']['first_emission_block']}"
        if args.op == "enroll" and "participant" in result:
            msg += f"\nRegistered on subnet {result['participant']['netuid']} as UID {result['participant']['uid']}"
        elif args.op == "enroll" and "lookup_error" in result:
            msg += f"\nRegistration finalized. Details lookup failed: {result['lookup_error']}"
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
        source = result.get("source", "chain staking earnings")
        return (f"{asset} purchase plan   {result['bps'] / 100:g}%   Funding: {source}\n"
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
        return f"Available alpha   {tokens(result['balance'])} {bytes(args.ticker).decode()}   (finalized block {result['height']})"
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
    "set-buy-plan": "Set purchase plan",
    "cancel-buy-plan": "Cancel purchase plan",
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


def axon_certificate_options(parser):
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--certificate", help="encoded neuron certificate (v37 requires the Silt worker endpoint pin)")
    group.add_argument("--ca-file", help="PEM file containing the miner's dedicated ML-DSA-65 CA")
    parser.add_argument("--tls-name", help="certificate DNS name to bind to the endpoint with --ca-file")


def arguments(parser, amount, execution_options=None):
    axon = parser.add_parser("axon", help="publish or reset a registered hotkey's endpoint")
    endpoints = axon.add_subparsers(dest="op", title="axon actions", metavar="ACTION")
    show = endpoints.add_parser("show", help="show a hotkey's published axon, certificate and metrics")
    show.set_defaults(command="subnet", op="serving")
    show.add_argument("--netuid", required=True, type=int)
    show.add_argument("--hotkey", required=True, help="registered work-key address")
    tx = parser.add_parser("tx", help="submit typed chain transactions")
    transactions = tx.add_subparsers(dest="op", title="transactions", metavar="ACTION")
    for verb in ("set", "reset", "serve-axon", "serve-axon-tls", "serve-prometheus", "reset-axon"):
        group = endpoints if verb in ("set", "reset") else transactions
        reset = verb in ("reset", "reset-axon")
        endpoint = group.add_parser(verb, aliases=[verb.replace("-", "_")] if "-" in verb else [],
                                    help="reset the advertised endpoint" if reset else "publish the hotkey's endpoint")
        endpoint.set_defaults(command="subnet", op="serve-axon", axon_command=verb, fee_grant=None, fee_book=None,
                              max_fee_tokens=None, min_fee_price=None, version=0 if reset else 1, protocol=4,
                              tls=verb == "serve-axon-tls", certificate=None)
        endpoint.add_argument("--netuid", type=int, required=True, help="subnet ID of the registered hotkey")
        endpoint.add_argument("--wallet-hotkey", "--wallet.hotkey", "-H", help="local work key (default: default)")
        if not reset:
            endpoint.add_argument("--ip", required=True, help="public IPv4 or IPv6 address")
            endpoint.add_argument("--port", required=True, type=int, help="TCP port of the running service")
            if verb != "serve-prometheus":
                axon_certificate_options(endpoint)
            if verb == "set":
                endpoint.add_argument("--tls", action="store_true", help="publish a neuron certificate along with the axon")
            if verb.startswith("serve-"):
                endpoint.add_argument("--version", type=int, default=1)
                if verb != "serve-prometheus":
                    endpoint.add_argument("--protocol", type=int, default=4)
        else:
            endpoint.set_defaults(ip="0.0.0.0", port=1)
        if execution_options:
            execution_options(endpoint)
    sudo = parser.add_parser("sudo", aliases=["hparams"], help="read and change subnet parameters as the owner")
    sudo_actions = sudo.add_subparsers(dest="op", title="subnet owner actions", metavar="ACTION")
    get = sudo_actions.add_parser("get", help="show active subnet parameters and scheduled changes")
    get.set_defaults(command="subnet", op="hyperparameters")
    get.add_argument("--netuid", required=True, type=int)
    get.add_argument("--name", help="show one parameter")
    setting = sudo_actions.add_parser("set", help="set a supported subnet hyperparameter")
    setting.add_argument("--netuid", required=True, type=int)
    setting.add_argument("--name", "--param", required=True, type=owner_setting, choices=OWNER_SETTINGS,
                         help="owner-settable parameter to change")
    setting.add_argument("--value", required=True, help="new integer value or designated owner hotkey address")
    setting.set_defaults(command="subnet", op="set-hyperparameter", fee_grant=None, fee_book=None,
                         max_fee_tokens=None, min_fee_price=None)
    if execution_options:
        execution_options(setting)
    query = parser.add_parser("query", help="read public chain state")
    queries = query.add_subparsers(dest="op", title="queries", metavar="ACTION")
    symbols = queries.add_parser("token-symbols", aliases=["token_symbols"], help="list registered token symbols by netuid")
    symbols.set_defaults(command="subnet", op="token-symbols")
    schedule = queries.add_parser("subnet-start-schedule", aliases=["subnet_start_schedule"], help="read the owner activation schedule")
    schedule.add_argument("--netuid", required=True, type=int, help="numeric subnet ID")
    schedule.set_defaults(command="subnet", op="subnet-start-schedule")
    designated = queries.add_parser("subnet-owner-hotkey", aliases=["subnet_owner_hotkey"],
                                    help="read the designated work key and next eligible change")
    designated.add_argument("--netuid", required=True, type=int)
    designated.set_defaults(command="subnet", op="owner-hotkey")
    for target, name, mode in ((sudo_actions, "get-identity", "read"), (queries, "subnet-identity", "read"),
                               (sudo_actions, "set-identity", "edit"), (transactions, "set-subnet-identity", "replace")):
        action = target.add_parser(name, aliases=[name.replace("-", "_")], help="read or update a subnet's public profile")
        action.set_defaults(command="subnet", op="get-identity" if mode == "read" else "set-identity", identity_mode=mode)
        if name == "get-identity":
            action.add_argument("netuid", type=int, help="subnet netuid")
        else:
            action.add_argument("--netuid", type=int, required=True, help="subnet netuid")
        if mode != "read":
            identity_arguments(action, require_name=mode == "replace")
            action.set_defaults(fee_grant=None, fee_book=None, max_fee_tokens=None, min_fee_price=None)
            if execution_options:
                execution_options(action)
    for op, description in (("check-start", "show when the subnet owner can activate issuance"),
                            ("start", "activate issuance on your subnet")):
        command = sudo_actions.add_parser(op, help=description)
        command.set_defaults(command="subnet", op=op)
        command.add_argument("--netuid", type=int, required=True, help="numeric subnet ID")
        if op == "start":
            if execution_options:
                execution_options(command)
            command.set_defaults(fee_grant=None, fee_book=None, max_fee_tokens=None, min_fee_price=None)
    typed_start = transactions.add_parser("start-call", aliases=["start_call"], parents=[sudo_actions.choices["start"]],
                                          add_help=False, help="activate subnet emissions as its owner")
    typed_start.set_defaults(command="subnet", op="start")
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
        "create-cost": "show the next subnet registration burn, network fee and availability",
        "burn-cost": "show the subnet's configured participant admission charge",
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
        "register": "register a work hotkey on a subnet",
        "resign": "release your epoch UID",
        "weights": "submit relative weights to miners or the burn target",
        "burn": "keep your validator's weight on the burn target until a block height",
        "settle": "settle a completed epoch",
        "buy-plan": "show your automatic alpha purchase plan",
        "set-buy-plan": "use a percentage of future native chain earnings to buy one subnet's alpha",
        "cancel-buy-plan": "stop automatic purchases and return unused SILT",
    }.items():
        aliases = {"weights": ["set-weights"], "metagraph": ["show"], "withdraw": ["unstake"]}
        p = group.add_parser(name, aliases=aliases.get(name, []), help=help_text)
        if name == "register":
            p.set_defaults(participant_registration=True)
            p.add_argument("--wallet-hotkey", "--wallet.hotkey", "--hotkey", "-H", help="work key to register (v35)")
            name = "enroll"
        p.set_defaults(op=name)
        if execution_options and single_transaction(name):
            execution_options(p)
        if name == "set-children":
            p.usage = "%(prog)s (TICKER | --netuid NETUID) OPERATOR [ADDRESS=PERCENT ...] [options]"
            p.add_argument("--netuid", type=int, help="numeric subnet ID in place of TICKER")
            p.add_argument("family", nargs="+", metavar="ARG",
                           help="subnet ticker (unless using --netuid), operator, then child links; omit links to clear")
        elif name not in ("uid-limits", "list", "create-cost", "buy-plan", "cancel-buy-plan", "create", "set-buy-plan"):
            ref = p.add_mutually_exclusive_group(required=not p.get_default("participant_registration"))
            ref.add_argument("ticker", nargs="?", type=ticker)
            ref.add_argument("--netuid", type=int, help="numeric subnet ID (SDK v16)")
        elif name == "create":
            p.add_argument("ticker", nargs="?", type=ticker, help="choose an unused alpha ticker, or use the assigned symbol on v35")
        elif name == "set-buy-plan":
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
            axon_certificate_options(p)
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
            p.add_argument("--max-admission", type=amount, default=None, help="maximum fee in the gate currency (SILT or subnet alpha)")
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
            p.add_argument("--for-hotkey", help="validator work address that appointed the signing delegate")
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
            p.add_argument("--tempo", type=int, default=360 if name == "create" else None,
                           help="produced blocks per scoring period (default 360 at registration)")
        if name == "create":
            p.add_argument("--wallet-hotkey", "--wallet.hotkey", "--hotkey", "-H", help="owner hotkey name or address (default: wallet's default hotkey)")
            identity_arguments(p)
            p.add_argument("--miner-percent", type=percent, default=4100)
            p.add_argument("--owner-percent", type=percent, default=1800)
            p.add_argument("--max-burn", type=amount, help="maximum registration burn in SILT (defaults to the reviewed quote)")
            p.add_argument("--lot-grains", type=int, default=1, help="alpha grains per market lot (default 1)")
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
    for name, source in (("register-subnet", "create"), ("burned-register", "register")):
        typed = transactions.add_parser(name, aliases=[name.replace("-", "_")],
                                        parents=[group.choices[source]], add_help=False,
                                        help="register a subnet" if source == "create" else "register a work hotkey")
        typed.set_defaults(command="subnet", op=group.choices[source].get_default("op"), typed_registration=True)


def weight_commitments(chain, base, operator, mechanism, block):
    if mechanism:
        return chain.query({"MechanismCommitments": dict(base, operator=operator, mechanism=mechanism)}, block)
    return chain.query({"WeightCommitments": dict(base, validator=operator)}, block)


def run(args, chain, own=None, key=None, review=None):
    def send(action):
        return review(action, (height, block)) if review else chain.send(key, action)

    height, block = chain.head()
    version = chain.call("state_getRuntimeVersion", block)
    require(supports_runtime(version, 11) or (args.op in ("balance", "position") and supports_bonded_reads(version)),
            "subnet staking and epoch operations require a supported Silt SDK runtime with subnet staking (v11 or later)")
    op = args.op
    asset = getattr(args, "ticker", None)
    if op in ("show-weight-delegate", "set-weight-delegate"):
        from silt_weight_commits import current_delegate
        from silt_subtensor import resolve, mechanism_state
        asset, _ = resolve(chain, args.netuid, block)
        args.ticker = asset
        mechanism_state(chain, asset, block, args.mechanism, version["specVersion"])
        target = chain.account(args.hotkey) if getattr(args, "hotkey", None) else list(bytes.fromhex(own))
        prior = current_delegate(chain, asset, args.mechanism, target, block, version)
        if op == "show-weight-delegate":
            return dict(height=height, block=block, netuid=args.netuid, mechanism=args.mechanism,
                        hotkey=bytes(target).hex(), delegate=bytes(prior).hex() if prior is not None else None)
        delegate = chain.account(args.delegate) if args.delegate_action == "set" else None
        args.previous_delegate = bytes(prior).hex() if prior is not None else None
        call = {"SetMechWeightDelegate": dict(asset=asset, mechanism=args.mechanism, delegate=delegate)}
        return send(paid_action(args, chain, height, "Epoch", call))
    if getattr(args, "weights_command", False):
        from silt_weights_cli import build
        return send(paid_action(args, chain, height, "Epoch", build(args, chain, own, key, height, block, version)))
    if getattr(args, "typed_registration", False):
        require(supports_runtime(version, 35), "typed registration requires Silt runtime v35 or later")
        if op == "enroll":
            require(args.proof_nonce is None and args.coldkey is None,
                    "burned-register uses the signing coldkey and a public hotkey")
    if op in ("get-identity", "set-identity"):
        require(supports_runtime(version, 36), "subnet identity requires Silt runtime v36")
        require(0 < args.netuid < 2**64, "netuid must be a positive u64")
        schedule = chain.query({"SubnetStartSchedule": {"netuid": args.netuid}}, block)
        require(schedule is not None, f"unknown subnet {args.netuid}")
        current = chain.query({"SubnetIdentity": {"netuid": args.netuid}}, block)
        if op == "get-identity":
            visible = {name: identity_text(raw) for name, raw in current.items()} if current else None
            return dict(height=height, block=block, netuid=args.netuid, identity=visible)
        require(schedule["owner"] == list(bytes.fromhex(own)), "only the subnet owner can change its identity")
        keep = args.identity_mode == "edit"
        fields = identity_payload(args, current if keep else None, getattr(args, "identity_prompt", None) if keep else None)
        call = {"SetSubnetIdentity": {"netuid": args.netuid, "identity": fields}}
        return send(paid_action(args, chain, height, "Subnet", call))
    profile = None
    if op == "create" and any(getattr(args, field, None) is not None for field in IDENTITY_FIELDS):
        require(supports_runtime(version, 36), "attaching a subnet identity requires Silt runtime v36")
        profile = identity_payload(args)
    if op == "token-symbols":
        from silt_subtensor import token_symbols
        require(supports_runtime(version, 16), "token symbols require Silt runtime v16 or later")
        return token_symbols(chain, block)
    if op == "subnet-start-schedule":
        require(supports_runtime(version, 35), "owner activation requires Silt runtime v35 or later")
        require(0 <= args.netuid < 2**64, "netuid must be an unsigned 64-bit integer")
        schedule = chain.query({"SubnetStartSchedule": {"netuid": args.netuid}}, block) or {}
        # The upstream raw query decodes storage defaults for an unregistered ID.
        # Both supported owner-activation runtimes have a zero-block start delay.
        return dict(netuid=args.netuid, registered_at=schedule.get("registered_at", 0),
                    start_call_delay=schedule.get("start_call_delay", 0),
                    earliest_start_block=schedule.get("earliest_start_block", 0), current_block=height)
    if op in ("check-start", "start"):
        require(supports_runtime(version, 35), "owner activation requires Silt runtime v35 or later")
        require(0 < args.netuid < 2**64, "netuid must be a positive u64")
        if op == "check-start":
            schedule = chain.query({"SubnetStartSchedule": {"netuid": args.netuid}}, block)
            require(schedule is not None, f"unknown subnet {args.netuid}")
            return dict(schedule, height=height, block=block)
        return send(paid_action(args, chain, height, "Subnet", {"StartCall": {"netuid": args.netuid}}))
    if op == "create" and supports_runtime(version, 35):
        legacy_options = {"--tempo", "--permits", "--mode", "--miner-percent", "--owner-percent", "--fixed",
                          "--lot-grains", "--alpha-low", "--alpha-high", "--steepness", "--consensus-source"}
        if asset is None:
            require(not any(word.split("=")[0] in legacy_options for word in args.input_words),
                    "supply a ticker to customize the subnet's registration rules")
            cap = args.max_burn if args.max_burn is not None else chain.query("Supply", block).get("next_registration")
            require(cap is not None, "registration quote is unavailable")
            hotkey = chain.account(args.owner_hotkey_address)
            registration = {"hotkey": hotkey, "max_burn": cap}
            call = {"RegisterNetwork": registration} if profile is None else {
                "RegisterNetworkWithIdentity": dict(registration, named=None, identity=profile)}
            return send(paid_action(args, chain, height, "Subnet", call))
        require(re.fullmatch(rb"[A-Z][A-Z0-9]{1,11}", bytes(asset)) is not None, "choose an unused alphanumeric ticker")
    if op == "create-cost":
        from silt_cli_status import consensus
        supply = chain.query("Supply", block)
        pos = consensus(chain, block)["pos"]
        quote = dict(height=height, block=block, open=pos,
                     burn_grains=supply.get("next_registration"), fee_grains=supply["fee"])
        return quote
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
    if op == "owner-hotkey" or (op == "hyperparameters" and args.name == "sn_owner_hotkey"):
        require(supports_runtime(version, 36), "reading a designated owner hotkey requires Silt runtime v36")
        designation = chain.query({"SubnetOwnerHotkey": {"netuid": args.netuid}}, block)
        require(designation is not None, "unknown subnet")
        return dict(height=height, block=block, netuid=args.netuid, designation=designation)
    if getattr(args, "stake_move", False):
        holder = list(bytes.fromhex(own))
        origin, dest = (chain.account(address) for address in (args.validator, args.to_validator))
        members = chain.query({"Neurons": base}, block) or []
        registered = {tuple(n.get("hotkey") or n["account"]) for n in members}
        require(tuple(origin) in registered, "the origin hotkey is not registered on this subnet")
        require(tuple(dest) in registered, "the destination hotkey is not registered on this subnet")
        require(origin != dest, "choose two different validator hotkeys")
        position = chain.query({"SubnetPosition": dict(base, holder=holder, validator=origin)}, block)
        available = position["stake"]
        require(available > 0, "this coldkey has no redeemable alpha staked on the origin hotkey")
        require(args.amount is None or args.amount == available or args.amount <= position["max_partial"],
                "the requested alpha exceeds the redeemable amount for a partial move; use all to move the full position")
        args.move_quantity = available if args.amount is None else args.amount
        require(chain.query({"Account": {"account": holder}}, block)["free"] >= chain.query("Supply", block)["fee"],
                "the staking coldkey needs enough SILT to pay the network fee")
    if getattr(args, "subnet_trade", False):
        from silt_market_pages import stake_trade_quote
        require(supports_runtime(version, 22), "subnet stake trading requires paged order books on runtime v22 or later")
        owner = list(bytes.fromhex(own))
        buying = op == "buy-stake"
        requested = args.amount
        fee = chain.query("Supply", block)["fee"]
        free = chain.query({"Account": {"account": owner}}, block)["free"]
        require(free >= fee, "insufficient SILT to pay the network fee")
        hotkey = chain.account(args.validator)
        lot = chain.query({"Subnet": base}, block)["subnet"]["lot_size"]
        if buying:
            neurons = chain.query({"Neurons": base}, block)
            require(any((row.get("hotkey") or row["account"]) == hotkey for row in neurons or []),
                    "validator hotkey is not registered on this subnet")
            if args.stake_all:
                args.exit_fee_reserve = fee
                requested = free - fee - args.exit_fee_reserve
                require(requested > 0, "stake --all needs enough SILT for the purchase, its fee, and a future exit fee")
            require(requested <= free - fee, "insufficient SILT for the stake and network fee")
        else:
            position = chain.query({"SubnetPosition": dict(base, holder=owner, validator=hotkey)}, block)
            requested = position["stake"] if args.stake_all else requested
            if args.stake_all and requested % lot:
                requested = min(requested, position["max_partial"]) // lot * lot
                args.position_residual = position["stake"] - requested
                args.in_kind_exit = shlex.join(["siltcli", "subnet", "withdraw", "--netuid", str(args.netuid),
                                                args.validator, "all", "-w", args.account])
                require(requested > 0, f"no whole market lot is available. To withdraw the alpha, run {args.in_kind_exit}")
            require(requested == position["stake"] or requested <= position["max_partial"],
                    "amount exceeds the position available to withdraw")
        quote = stake_trade_quote(chain, asset, block, owner, requested, buying, args.stake_price, lot=lot)
        args.amount = quote["quantity"]
        args.trade_native = quote["native"]
        if buying:
            args.max_price = quote["limit"]
            args.max_spend = requested
        else:
            args.min_price = quote["limit"]
    if op == "hyperparameters":
        require(supports_runtime(version, 18), "owner parameter reads require Silt runtime v18 or later")
        epoch = chain.query({"SubnetEpoch": base}, block)
        require(epoch is not None, "this subnet has no epoch parameters")
        config = epoch["config"]
        limits = chain.query({"GradePolicy": base}, block)
        weights = chain.query({"WeightsVersion": base}, block)
        reveal = weight_commitments(chain, base, [0]*32, 0, block)["policy"]
        params = dict(epoch_consensus=config["mode"], tempo=config["tempo"], max_validators=config["permits"],
                      activity_cutoff=config["activity_cutoff"], bonds_moving_avg=config["bonds_moving_average"],
                      kappa=config["kappa"], bonds_penalty=config["bonds_penalty"], **limits["active"],
                      weights_version=weights["minimum"], commit_reveal_period=reveal["period"],
                      commit_reveal_weights_enabled=bool(reveal["period"]))
        if supports_runtime(version, 36):
            params["serving_rate_limit"] = chain.query({"SubnetServingRateLimit": base}, block)
        pending = {}
        if epoch.get("pending"):
            next_cfg = epoch["pending"]["config"]
            for field, name in (("mode", "epoch_consensus"), ("tempo", "tempo"), ("permits", "max_validators"),
                                ("activity_cutoff", "activity_cutoff"), ("bonds_moving_average", "bonds_moving_avg"),
                                ("kappa", "kappa"), ("bonds_penalty", "bonds_penalty")):
                if next_cfg[field] != config[field]:
                    pending[name] = next_cfg[field]
        if limits["pending"]:
            pending.update({k:v for k,v in limits["pending"][0].items() if v != params[k]})
        if weights["pending"]:
            pending["weights_version"] = weights["pending"][0]
        if reveal["pending"]:
            pending["commit_reveal_period"] = reveal["pending"][0]
            pending["commit_reveal_weights_enabled"] = bool(reveal["pending"][0])
        if args.name:
            require(args.name in params, "available parameters: " + ", ".join(sorted(params)))
            params = {args.name: params[args.name]}
            pending = {k:v for k,v in pending.items() if k == args.name}
        result = dict(height=height, block=block, netuid=args.netuid, parameters=params, pending=pending)
        if args.name in READ_ONLY_WEIGHT_SETTINGS:
            result["owner_settable"] = False
        return result
    if op == "set-hyperparameter":
        require(supports_runtime(version, 36 if args.name in ("serving_rate_limit", "sn_owner_hotkey") else 18),
                "this runtime does not support the selected owner parameter")
        net = chain.query({"Subnet": base}, block)["subnet"]
        require(net["owner"] == list(bytes.fromhex(own)), "only the subnet owner can change its parameters")
        if args.name == "sn_owner_hotkey":
            designation = chain.query({"SubnetOwnerHotkey": {"netuid": args.netuid}}, block)
            due = designation["next_allowed"]
            require(due is None or height + 1 >= due, f"owner hotkey change is eligible at block {due}")
            call = {"SetSubnetOwnerHotkey": dict(netuid=args.netuid, hotkey=chain.account(args.value))}
            return send(paid_action(args, chain, height, "Subnet", call))
        require(not net["fixed"], "this subnet's rules are permanently fixed")
        change = dict(base, version=net["version"])
        if args.name in EPOCH_SETTINGS:
            require(supports_runtime(version, 42), "these epoch setters require private SCP v42")
            epoch = chain.query({"SubnetEpoch": base}, block)
            require(epoch is not None and epoch["pending"] is None,
                    "wait for the pending epoch configuration to activate or cancel it before editing a field")
            field, minimum, maximum = EPOCH_SETTINGS[args.name]
            config = epoch["config"]
            if field == "activity_cutoff":
                minimum = config["tempo"]
            require(minimum <= args.value <= maximum, f"{args.name} must be between {minimum} and {maximum}")
            require(config[field] != args.value, f"{args.name} already has that value")
            call = {"ScheduleConfig": dict(change, config={**config, field: args.value})}
        elif args.name == "serving_rate_limit":
            require(0 <= args.value < 2**64, "serving rate limit must be a nonnegative u64")
            call = {"SetServingRateLimit": dict(change, blocks=args.value)}
        elif args.name == "weights_version":
            require(0 <= args.value < 2**64, "weights version must be a nonnegative u64")
            call = {"ScheduleWeightsVersion": dict(change, minimum=args.value)}
        elif args.name == "commit_reveal_period":
            require(0 <= args.value <= 100, "choose a reveal period between 0 and 100 epochs")
            call = {"ScheduleCommitReveal": dict(change, period=args.value)}
        else:
            require(args.name == "min_allowed_weights", "unknown or owner-unsettable hyperparameter")
            require(0 <= args.value <= 65535, "min_allowed_weights must be between 0 and 65535")
            limits = chain.query({"GradePolicy": base}, block)
            require(limits is not None and limits["pending"] is None, "grading policy unavailable or changing")
            require(limits["active"][args.name] != args.value, f"{args.name} already has that value")
            updated = {**limits["active"], args.name: args.value}
            call = {"ScheduleGradePolicy": dict(change, limits=updated)}
        return send(paid_action(args, chain, height, "Epoch", call))
    if op == "serving":
        require(supports_runtime(version, 36), "endpoint configuration requires Silt runtime v36")
        view = chain.query({"Serving": dict(base, hotkey=chain.account(args.hotkey))}, block)
        require(view is not None, "hotkey is not registered on the subnet")
        return dict(height=height, block=block, netuid=args.netuid, serving=view)
    if op == "burn-cost":
        net = chain.query({"Subnet": base}, block)["subnet"]
        mode = net["rules"]["admission"]
        gate = mode if isinstance(mode, str) else next(iter(mode))
        price = mode["Fee"] if gate == "Fee" else None
        return dict(height=height, block=block, netuid=chain.query({"Netuid": base}, block),
                    admission=gate, amount=price["amount"] if price else 0,
                    currency=bytes(asset).decode() if price and price["asset"] == "Subnet" else "SILT",
                    fee_grains=chain.query("Supply", block)["fee"])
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
        net = chain.query({"Subnet": base}, block)["subnet"]
        v = net["version"]
        if op == "enroll" and getattr(args, "participant_registration", False) and hasattr(args, "owner_hotkey_address"):
            if args.netuid is None:
                args.netuid = chain.query({"Netuid": base}, block)
            require(args.netuid is not None, "unknown subnet")
            gate = net["rules"]["admission"]
            charge = gate.get("Fee", {}).get("amount", 0) if isinstance(gate, dict) else 0
            ceiling = args.max_admission if args.max_admission is not None else charge
            call = {"BurnedRegister": dict(netuid=args.netuid, hotkey=chain.account(args.owner_hotkey_address),
                                            version=v, max_burn=ceiling)}
            return send(paid_action(args, chain, height, "Subnet", call))
        if op in ("claim-uid", "enroll"):
            nonce = getattr(args, "proof_nonce", None)
            require(nonce is None or 0 <= nonce < 2**64, "invalid admission proof nonce")
            cold = chain.account(args.coldkey) if getattr(args, "coldkey", None) else None
            call = {"RegisterUid": dict(id=asset, version=v, proof_nonce=nonce, coldkey=cold,
                                        max_admission=getattr(args, "max_admission", None) or 0)}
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
            from silt_weight_commits import effective_hotkey, manual_weight_call
            signer = list(wallet_hotkey(chain.wallet, key, version))
            for_hotkey = getattr(args, "for_hotkey", None)
            target = effective_hotkey(chain, asset, mechanism, signer, for_hotkey, block, version)
            fields = fields_from_file(args.reveal_file, target)
            check_targets(fields["uids"], uid_limits(chain, asset, block, version["specVersion"])["current"])
            minimum = chain.query({"WeightsVersion":base},block)["minimum"]
            require(fields["version_key"] >= minimum, f"weights version is below the subnet minimum of {minimum}")
            netuid = chain.query({"Netuid":base},block)
            if op == "commit-weights":
                operator = target if for_hotkey else chain.account(own)
                policy = weight_commitments(chain, base, operator, mechanism, block)["policy"]
                require(policy["period"], "manual commit/reveal is disabled")
                require(policy.get("pending") is None,
                        "a reveal-period change is scheduled. New commitments would be cleared at the next boundary. "
                        "Wait for the new period before committing.")
                if supports_runtime(version, 36):
                    from silt_weights_cli import grading_member
                    grading_member(chain, asset, netuid, fields["hotkey"], mechanism, block, version)
                payload = {"commit_hash": list(weight_hash(netuid, fields, mechanism))}
                operation = "Commit"
            else:
                operator = target if for_hotkey else chain.account(own)
                queued = weight_commitments(chain, base, operator, mechanism, block)
                from silt_weight_commits import require_reveal_window
                require_reveal_window(queued, weight_hash(netuid, fields, mechanism))
                payload = fields
                operation = "Reveal"
            name, call_fields = manual_weight_call(operation, payload, mechanism, target if for_hotkey else None)
            call = {name: {**base, **call_fields}}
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
        plan = chain.query({"RewardBuyPlan": {"account": who}}, block)
        if plan and is_scp_runtime(version):
            scp = scp_wallet_state(chain, version, block, who)
            if scp["active"]:
                return {**plan, "source": "attendance" if scp["attendance_plan"] else "legacy escrow only"}
        return plan

    family = "Delegation"
    if op in ("create", "mode") and args.tempo is not None:
        require(2 <= args.tempo <= 2**32 - 2 - height, "tempo must fit a future scoring period of at least two blocks")
    if op == "create":
        if args.max_burn is None:
            require(review is not None, "pass --max-burn in SILT for unattended registration, or use --dry-run to see the quote")
            ceiling = chain.query("Supply", block).get("next_registration")
            require(ceiling is not None, "this runtime has no registration quote; provide --max-burn in SILT")
        else:
            ceiling = args.max_burn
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
                                 fixed=args.fixed, lot_size=args.lot_grains, max_burn=ceiling, bootstrap_miner=None)}
        if supports_runtime(version, 35):
            fields = call["Register"]
            del fields["bootstrap_miner"]
            hotkey = chain.account(args.owner_hotkey_address)
            if profile is None:
                call = {"RegisterNamedNetwork": dict(fields, hotkey=hotkey)}
            else:
                ceiling = fields.pop("max_burn")
                call = {"RegisterNetworkWithIdentity": dict(named=fields, max_burn=ceiling, hotkey=hotkey, identity=profile)}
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
        ep = endpoint_data(args.ip, args.port, args.version, args.protocol)
        command = getattr(args, "axon_command", None)
        current_axon = supports_runtime(version, 37) and command not in ("reset", "reset-axon", "serve-prometheus")
        certificate = getattr(args, "certificate", None)
        ca_file, tls_name = getattr(args, "ca_file", None), getattr(args, "tls_name", None)
        require(bool(ca_file) == bool(tls_name), "use --ca-file and --tls-name together")
        if ca_file:
            from silt_axon import miner_ca_der, verify_worker_ca
            from silt_work import worker_endpoint_pin
            require(supports_runtime(version, 36), "authenticated axon publication requires Silt runtime v36 or later")
            der = miner_ca_der(ca_file)
            verify_worker_ca(tls_name, der)
            neurons = chain.query({"Neurons": base}, block) or []
            member = next((m for m in neurons if m.get("hotkey") and bytes(m["hotkey"]).hex() == own), None)
            require(member is not None, "miner work key is not enrolled in this subnet")
            number = args.netuid or chain.query({"Netuid": base}, block)
            certificate = worker_endpoint_pin(chain.genesis, number, own, member["uid"], args.ip, args.port,
                                              tls_name, der).hex()
        if current_axon:
            from silt_axon import worker_ip
            require(re.fullmatch(r"(?:0x)?f0535731[0-9a-f]{96}", certificate or "", re.I) is not None,
                    "v37 axons require --ca-file and --tls-name or a Silt worker endpoint pin in --certificate")
            require(args.protocol == 4, "authenticated axons require a TCP endpoint")
            worker_ip(args.ip)
        if getattr(args, "tls", False) or ca_file or current_axon:
            require(supports_runtime(version, 36), "serving a neuron certificate requires Silt runtime v36")
            require(re.fullmatch(r"(?:0x)?(?:[a-fA-F0-9]{2}){1,65}", certificate or "") is not None,
                    "supply --certificate with one algorithm byte and up to 64 public key bytes in hex")
            call = {"ServeAxonTls": dict(base, endpoint=ep, certificate=list(bytes.fromhex(certificate.removeprefix("0x"))))}
        elif getattr(args, "axon_command", None) == "serve-prometheus":
            require(supports_runtime(version, 36), "serving a metrics endpoint requires Silt runtime v36")
            del ep["protocol"]
            call = {"ServePrometheus": dict(base, **ep)}
        else:
            require(not getattr(args, "certificate", None), "use --tls to publish a certificate")
            call = {"ServeAxon": dict(base, endpoint=ep)}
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
            state = scp_wallet_state(chain, version, block, bytes(32))
            require(not state["active"] or version["specVersion"] >= 41, "Attendance purchases open on SCP v41.")
            configure = "ConfigureAttendance" if state["active"] else "Configure"
        call = "Cancel" if op == "cancel-buy-plan" else {configure: dict(base, bps=args.percent,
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
