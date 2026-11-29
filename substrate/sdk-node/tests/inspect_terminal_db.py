"""Read a preserved public ParityDB on a disposable offline observer.

Mount the source volume read-only at /evidence and a writable tmpfs at /scratch.
Print standard RPC head/parent references and roots for a reproducible comparison.
"""
import hashlib
import json
import shutil
import subprocess
import time
import urllib.error
import urllib.request
from pathlib import Path


def rpc(method, *params):
    payload = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    request = urllib.request.Request(
        "http://127.0.0.1:31111",
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=3) as response:
        result = json.load(response)
    if "error" in result:
        raise RuntimeError(result["error"])
    return result["result"]


def summary(block_hash):
    header = rpc("chain_getHeader", block_hash)
    return {
        "hash": block_hash,
        "height": int(header["number"], 16),
        "parent": header["parentHash"],
        "state_root": header["stateRoot"],
    }


def main():
    source = Path("/evidence")
    scratch = Path("/scratch")
    spec = source / "raw.json"
    database = Path("chain/chains/silt-sdk-testnet/paritydb")
    shutil.copytree(source / database, scratch / database)
    node = shutil.which("silt-sdk-node")
    with (scratch / "observer.log").open("w+") as log:
        process = subprocess.Popen([
            node, "--chain", str(spec), "--base-path", str(scratch / "chain"),
            "--database", "paritydb", "--state-pruning", "archive", "--blocks-pruning", "archive",
            "--listen-addr", "/ip4/127.0.0.1/tcp/31112", "--rpc-port", "31111",
            "--no-mdns", "--no-telemetry", "--no-prometheus",
        ], stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline:
                try:
                    best = rpc("chain_getBlockHash")
                    break
                except (urllib.error.URLError, ConnectionError):
                    if process.poll() is not None:
                        log.seek(0)
                        raise RuntimeError(log.read())
                    time.sleep(0.2)
            else:
                raise TimeoutError("observer RPC did not start")
            final = summary(rpc("chain_getFinalizedHead"))
            report = {
                "node_sha256": hashlib.sha256(Path(node).read_bytes()).hexdigest(),
                "raw_spec_sha256": hashlib.sha256(spec.read_bytes()).hexdigest(),
                "genesis": rpc("chain_getBlockHash", 0),
                "best": summary(best),
                "finalized": final,
                "finalized_parent": summary(final["parent"]),
                "canonical_at_finalized_height": rpc("chain_getBlockHash", final["height"]),
            }
        finally:
            process.terminate()
            process.wait(timeout=30)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
