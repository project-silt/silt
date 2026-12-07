"""Interrupt the independently supervised validator and its SDK on a disposable private node."""
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import time
from native_handoff import call, save, wait


def exercise(args, node, work, out, rpc, start, stop):
    install = work / "founder-service"
    install.mkdir(mode=0o700)
    for name in ("founder_service.py", "bonded_native_peer.py", "bonded_wire.py"):
        shutil.copy2(Path(__file__).with_name(name),install/name)
    shutil.copy2(args.unattended_founder_engine, install/"engine")
    service = "silt-private-founder-" + secrets.token_hex(5)
    def height():
        return int(rpc("chain_getHeader",rpc("chain_getFinalizedHead"))["number"],16)
    cmd = ["docker","run","-d","--restart","on-failure:3","--name",service,"--network","container:"+node,
           "-v",f"{work}:/lab","--entrypoint","/bin/sh",args.image,"-c",
           'python3 "$@" & child=$!; echo "$child" >/lab/founder-service.pid; wait "$child"',
           "founder-supervisor","/lab/founder-service/founder_service.py",
           "--key","/lab/wallet.seed","--anchor","/lab/anchor.json","--engine","/lab/founder-service/engine",
           "--state","/lab/founder-state"]
    call(cmd)
    try:
        wait(lambda: height()>=400004,"four unattended blocks",60)
        terminal = rpc("chain_getBlockHash", 400000)
        first = rpc("chain_getBlockHash", 400001)
        first_block = rpc("chain_getBlock", first)
        assert first_block["block"]["header"]["parentHash"] == terminal
        assert first_block["justifications"]
        before=rpc("chain_getFinalizedHead")
        # Crash the signer. Its supervisor exits with the child status and Docker restarts it.
        call(["docker","exec",service,"sh","-c",'kill -KILL "$(cat /lab/founder-service.pid)"'])
        wait(lambda: int(call(["docker","inspect","-f","{{.RestartCount}}",service]))>=1,"service restart",20)
        wait(lambda: height()>=400006,"votes after signer restart",40)
        stop()
        time.sleep(4)
        start("--private-scp-anchor","/lab/anchor.json")
        wait(lambda: height()>=400009,"reconnect after SDK restart",50)
        head=rpc("chain_getFinalizedHead")
        rows=[json.loads(line) for line in call(["docker","logs",service]).splitlines() if line.startswith("{")]
        for record in rows:
            assert rpc("chain_getBlockHash",record["height"])==record["hash"]
        assert rpc("chain_getHeader",before) and rpc("chain_getBlock",head)["justifications"]
        save(out/"unattended.json",dict(scope="private v45 singleton, one machine, separately supervised node and signer",
             genesis=rpc("chain_getBlockHash",0),terminal=rpc("chain_getBlockHash",400000),restarts=int(call(["docker","inspect","-f","{{.RestartCount}}",service])),
             firstScpHash=first, firstScpParent=terminal, sdkRestarted=True,finalHeight=height(),finalHash=head,blocks=rows))
    finally:
        (out/"validator.log").write_text(subprocess.run(["docker","logs",service],capture_output=True,text=True).stderr)
        call(["docker","rm","-f",service])
