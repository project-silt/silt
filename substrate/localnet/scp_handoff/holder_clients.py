"""Replay installed CLI and Chromium transactions against a copy of a completed private founder rehearsal."""
import argparse
from contextlib import ExitStack
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import threading

from bonded_audit import sdk
from browser_flow import run as browser_flow
from native_handoff import call, save, wait


def run(args, work):
    # Preserve the source archive. Both signers use only newly generated or disposable lab keys.
    for name in ("node", "founder-service", "founder-state"):
        shutil.copytree(args.fixture / name, work / name)
    for name in ("anchor.json", "raw.json", "wallet.seed"):
        shutil.copy2(args.fixture / name, work / name)
    anchor = json.loads((work / "anchor.json").read_bytes())
    genesis = "0x" + anchor["genesis"]
    if genesis == "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b":
        raise ValueError("this client rehearsal requires a disposable private genesis")

    def native(*argv, data=None):
        return json.loads(subprocess.check_output([args.wallet, *argv], text=True,
                          input=json.dumps(data) if data is not None else None))

    keys = work / "keys"
    keys.mkdir(mode=0o700)
    shutil.copy2(work / "wallet.seed", keys / "owner")
    recipient = native("keygen", keys / "miner")
    owner = native("address", keys / "owner")
    directory = work / "cli/accounts/tester"
    directory.mkdir(parents=True)
    shutil.copy2(keys / "owner", directory / "wallet.key")
    save(directory / "account.json", dict(name="tester", scheme="ML-DSA-65", **owner))
    with ExitStack() as stack:
        node = "silt-private-holder-" + secrets.token_hex(5)
        rpc = sdk(stack, work, args.node_bin, name=node)
        if rpc("chain_getBlockHash",0) != genesis or rpc("state_getRuntimeVersion")["specName"] != "silt-scp-lab":
            raise ValueError("unexpected private SDK archive")
        service = call(["docker","run","-d","--rm","--network","container:"+node,"-v",f"{work}:/lab",
                        "--entrypoint","python3","silt-sdk:private-pq-v37","/lab/founder-service/founder_service.py",
                        "--key","/lab/wallet.seed","--anchor","/lab/anchor.json","--engine","/lab/founder-service/engine",
                        "--state","/lab/founder-state"]).strip()
        stack.callback(call, ["docker","stop","-t","2",service])
        class Proxy(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                method = request["method"]
                try:
                    if not (method.startswith(("chain_get","state_get")) or method in
                            ("state_call","system_health","system_chain","author_submitExtrinsic")):
                        raise ValueError("unsupported test RPC")
                    answer = {"result":rpc(method,*request["params"])}
                except (ValueError, RuntimeError) as error:
                    answer = {"error":{"message":str(error)}}
                body = json.dumps(dict(id=request["id"],jsonrpc="2.0",**answer)).encode()
                self.send_response(200)
                self.end_headers()
                self.wfile.write(body)

        server = ThreadingHTTPServer(("127.0.0.1",0),Proxy)
        stack.callback(server.server_close)
        threading.Thread(target=server.serve_forever,daemon=True).start()
        stack.callback(server.shutdown)
        def cli(*argv):
            env = {k:v for k,v in os.environ.items() if k not in ("PYTHONPATH","SILT_WALLET_BIN","SILT_PQ_RPC_BIN")}
            return json.loads(subprocess.check_output([args.cli,"--home",work/"cli","--account","tester",
                "--rpc",f"http://127.0.0.1:{server.server_port}","--genesis",genesis,"--json",*argv],
                env=env,cwd=work,text=True,timeout=150))

        def query(value):
            raw = rpc("state_call","SiltApi_holder_query",native("query-encode",data=value),rpc("chain_getFinalizedHead"))
            return native("query-decode",data=raw)[value if isinstance(value,str) else next(iter(value))]

        asset = list(b"UXQA")
        account = list(bytes.fromhex(owner["account"]))
        if not query({"Netuid":{"asset":asset}}):
            config = dict(mode="Yuma",tempo=4,permits=2,activity_cutoff=40,bonds_moving_average=975000,kappa=16384,bonds_penalty=0)
            rules = dict(policy={"Epoch":{"config":config}},split=dict(miner=4100,reviewers=4100,owner=1800),admission="Open")
            register = dict(hotkey=account,id=asset,rules=rules,fixed=False,lot_size=1,max_burn=query("Supply")["next_registration"])
            tx = native("sign", keys/"owner", data=dict(genesis=genesis,nonce=query({"Account":{"account":account}})["nonce"],
                        action={"Paid":{"fee":"Native","call":{"Subnet":{"RegisterNamedNetwork":register}}}}))
            rpc("author_submitExtrinsic",tx["extrinsic"])
            wait(lambda: query({"Netuid":{"asset":asset}}),"test market registration",35)

        def transfer(address, amount):
            return cli("wallet","transfer","--dest",address,"--amount",amount,"--yes")

        paid = transfer(recipient["address"],"0.00002")
        bid_args = ("market","bid","UXQA","--quantity","0.000000100","--price-per-lot","0.000000002")
        preview = cli(*bid_args,"--dry-run")
        bid = cli(*bid_args,"--yes")
        assert paid["state"] == bid["state"] == "finalized" and preview["maximum_order_cost_grains"] == 200
        web = browser_flow(node,args.extension,args.transport,None,work,genesis,native,query,None,rpc,keys,
                           bonded_funding=lambda sender:transfer(sender,"0.02"))
        for address in (owner["address"],web["sender"]):
            rows = cli("market","orders","UXQA","--address",address)["orders"]
            assert any(side=="Buy" and row["price"]==2 and row["remaining"]==100 for side,row in rows)
        for row in web["results"]:
            block = row["block"]
            assert rpc("chain_getBlockHash",int(row["height"])) == block
            items = rpc("chain_getBlock",block)["block"]["extrinsics"]
            assert any("0x"+hashlib.blake2b(bytes.fromhex(x[2:]),digest_size=32).hexdigest()==row["hash"] for x in items)
        return dict(genesis=genesis,scope="private SDK, installed CLI and unpacked wallet, disposable accounts",
                    transfer=paid,bid=bid,browser=web)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("fixture","node-bin","wallet","cli","extension","transport","output"):
        p.add_argument("--"+name,type=lambda s:Path(s).resolve(),required=True)
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-holder-clients-") as directory:
        save(args.output,run(args,Path(directory)))
