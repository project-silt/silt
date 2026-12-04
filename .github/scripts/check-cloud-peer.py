import json
import os
import time
import urllib.request
from pathlib import Path


def rpc(method, params=()):
    payload = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params))
    request = urllib.request.Request(
        "http://127.0.0.1:9944", data=payload.encode(), headers={"Content-Type": "application/json"}
    )
    with urllib.request.urlopen(request, timeout=8) as reply:
        return json.load(reply)["result"]


def height():
    return int(rpc("chain_getHeader")["number"], 16)


minimum = int(os.environ["REF_HEIGHT"])
deadline = time.monotonic() + 900
first = None
last_progress = 0
while time.monotonic() < deadline:
    try:
        head = height()
        health = rpc("system_health")
    except OSError:
        time.sleep(2)
        continue
    if time.monotonic() - last_progress >= 30:
        print("Import height", head, "peers", health["peers"], "syncing", health["isSyncing"], flush=True)
        last_progress = time.monotonic()
    if head >= minimum and health["peers"] == 1 and not health["isSyncing"]:
        assert rpc("chain_getBlockHash", [0]) == "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"
        assert rpc("chain_getBlockHash", [minimum]) == os.environ["REF_HASH"]
        if first is None:
            first = {"height": head, "hash": rpc("chain_getBlockHash", [head])}
        elif head >= first["height"] + 2:
            assert rpc("chain_getBlockHash", [first["height"]]) == first["hash"]
            result = dict(
                cloudPeer=os.environ["CLOUD_PEER"],
                localPeer=rpc("system_localPeerId"),
                onlyConnectedPeers=health["peers"],
                fixedBlock={"height": minimum, "hash": os.environ["REF_HASH"]},
                followedBlocks=[first, {"height": head, "hash": rpc("chain_getBlockHash", [head])}],
            )
            assert result["localPeer"] != result["cloudPeer"]
            print(json.dumps(result), flush=True)
            Path("/tmp/cloud-peer-result.json").write_text(json.dumps(result, indent=2) + "\n")
            break
    time.sleep(2)
else:
    raise TimeoutError("Fresh observer did not reach and advance beyond the comparison block")
