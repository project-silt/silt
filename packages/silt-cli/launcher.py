"""Entry point for the installed Silt client."""
import os
from pathlib import Path
import runpy
import sys


def main():
    installed = Path(__file__).resolve().parent
    client = installed / "client"
    if sys.argv[1:2] in (["localnet"], ["testnet"]):
        sys.exit("The Docker network launcher runs from a Silt checkout. "
                 "Use ./siltcli localnet or ./siltcli testnet there. "
                 "The installed client connects to a running node with --rpc and --genesis.")
    os.environ.setdefault("SILT_WALLET_BIN", str(installed / "bin" / "silt-wallet"))
    os.environ.setdefault("SILT_PQ_RPC_BIN", str(installed / "bin" / "silt-pq-rpc"))
    sys.path.insert(0, str(client))
    runpy.run_path(str(client / "siltcli"), run_name="__main__")
