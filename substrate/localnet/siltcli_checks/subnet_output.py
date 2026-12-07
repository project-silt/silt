"""Exercise the human-readable renderer using the live CLI's response for the same call."""
from decimal import Decimal
import hashlib
from pathlib import Path
import re
import runpy

from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes, require
from silt_subnet import READS, format_result
from silt_subtensor import resolve


CLIENT = Path(__file__).resolve().parents[2] / "clients/siltcli"
client = runpy.run_path(str(CLIENT))
parse_args = client["parse_args"]


def amount(grains):
    return format(Decimal(grains) / 1_000_000_000, "f")


def text_receipt_block(chain, rendered):
    """Look up the real finalized extrinsic named in the CLI's default terminal output."""
    match = re.match(r"Finalized at block (\d+)\s+(0x[0-9a-f]{64})\nTransaction fee ([\d.]+) SILT\b", rendered)
    require(match and Decimal(match[3]) > 0, "missing finalized height, transaction hash or positive SILT fee")
    height, tx = int(match[1]), match[2]
    block = chain.call("chain_getBlockHash", height)
    require(height <= chain.head()[0] and any(
        "0x" + hashlib.blake2b(extrinsic_bytes(item, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest() == tx
        for item in chain.call("chain_getBlock", block)["block"]["extrinsics"]),
        "printed transaction is absent from the specified finalized block")
    return block


def check_subnet_text(chain, words, result):
    """Validate in memory. Signed preflights and private reveal inputs never enter the report."""
    if isinstance(result, dict) and result.get("state") == "preview":
        rendered = client["transaction_summary"](result)
        require(all(label in rendered for label in ("Network", "From", "Network fee")),
                "subnet preview lost transaction details")
        require("receipt" not in result and "extrinsic_hash" not in result, "preview included a submitted transaction")
        return
    args = parse_args(words, defaults={"wallet_bin": str(chain.wallet)})
    if getattr(args, "netuid", None) is not None and args.op != "metagraph":
        # The production dispatcher resolves the ticker before calling the renderer.
        at = result.get("block") if isinstance(result, dict) else None
        args.ticker, _ = resolve(chain, args.netuid, at or chain.head()[1])
    rendered = format_result(args, result)
    require(isinstance(rendered, str) and rendered.strip(), f"{args.op} printed an empty result")
    fragments = []
    if args.op == "burn":
        fragments = [f"block {result['height']} ({result['reason'].replace('_', ' ')})",
                     f"{len(result['transactions'])} confirmed weight transactions",
                     f"Fees {amount(result['fees_paid'])} SILT"]
    elif args.op == "relay-grades":
        fragments = [f"Finalized {len(result['relayed'])} timed grade(s)"]
    elif args.op not in READS:
        receipt = result["receipt"]
        fragments = [f"Finalized at block {result['height']}", result["extrinsic_hash"],
                     f"Transaction fee {amount(receipt['fee'])} SILT"]
        if receipt["asset_sold"]:
            from_stake = getattr(args, "fee_from_stake", False)
            unit = bytes(args.ticker if from_stake else args.fee_book).decode("ascii")
            fragments.append(f"Sold {amount(receipt['asset_sold'])} {unit}")
            if receipt["native_change"]:
                fragments.append(f"Change {amount(receipt['native_change'])} SILT")
            if from_stake:
                fragments.append("from the staked position")
                if args.amount is None:
                    fragments.append(f"returned its remaining {unit} to your liquid balance")
                else:
                    fragments.append(f"Withdrew {amount(args.amount)} {unit} to your liquid balance")
    require(all(item in rendered for item in fragments), f"{args.op} display disagrees with the finalized result")
