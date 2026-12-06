"""Capture the installed upstream Typer and in-tree Silt argparse action trees without RPC."""

import argparse
import hashlib
import inspect
import json
from importlib.metadata import version
from pathlib import Path

from bittensor.cli.main import app
from command_coverage import ROOT, actions, inventory
from typer.main import get_command


def upstream(command, path=(), hidden=False):
    hidden = bool(command.hidden or hidden)
    children = getattr(command, "commands", {})
    if children:
        for name, child in sorted(children.items()):
            yield from upstream(child, (*path, name), hidden)
        return
    fn = inspect.unwrap(command.callback)
    closure = inspect.getclosurevars(fn).nonlocals
    candidates = []
    if "intent_cls" in closure:
        intent = closure["intent_cls"]
        handler = "intent:" + intent.__name__
        candidates = [".".join(x) for x in intent.wraps]
    elif "spec" in closure and "name" in closure:
        handler = "read:" + closure["name"]
    else:
        handler = fn.__module__ + "." + fn.__qualname__
    yield {
        "path": " ".join(path),
        "hidden": hidden,
        "handler": handler,
        "upstreamCallCandidates": candidates,
    }


def capture():
    return {
        "distribution": {p: version(p) for p in ("bittensor", "typer")},
        "btcli": list(upstream(get_command(app))),
        "siltcli": sorted(actions(inventory())),
        "siltParserSha256": {
            n: hashlib.sha256((ROOT / n).read_bytes()).hexdigest()
            for n in ("substrate/clients/siltcli", "silt-localnet", "silt-testnet")
        },
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    args.output.write_text(json.dumps(capture(), separators=(",", ":")) + "\n")
