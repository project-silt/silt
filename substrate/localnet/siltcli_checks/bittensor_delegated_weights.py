"""Drive delegated weights and funded stake-list reads on an isolated official Subtensor node."""
import argparse
from hashlib import blake2b
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen

from bittensor import Subtensor
from bittensor.sp_core import Keypair
from bittensor.wallet import Wallet

from bittensor_reference import IMAGE, official_node


def exercise(port, directory, args):
    ws = f"ws://127.0.0.1:{port}"
    http = f"http://127.0.0.1:{port}"
    st = Subtensor(ws, fallback_endpoints=[])
    folder = directory / "wallets"
    env = {k:v for k,v in os.environ.items() if not k.startswith("BT_")}
    env.update(NO_COLOR="1", BT_NETWORK=ws, BT_FALLBACK_ENDPOINTS="none", BT_ARCHIVE_ENDPOINTS="none", COLUMNS="180")
    base = ["--network", ws, "--fallback-endpoints", "none", "--archive-endpoints", "none", "--wallet-path", str(folder)]
    keys = {}
    for who, cold, hot in (("source","Alice","Charlie"), ("ordinary","Bob","Dave"),
                           ("first","Alice//GradeColdA","Alice//GradeHotA"),
                           ("second","Alice//GradeColdB","Alice//GradeHotB"), ("backer","Alice//ListCold","Alice//ListHot")):
        w = Wallet(who, path=str(folder))
        ck, hk = (Keypair.create_from_uri("//" + uri) for uri in (cold, hot))
        if not w.coldkey_file.exists_on_device():
            w.coldkey_file.set_keypair(ck,encrypt=False)
            w._set_coldkeypub(ck,False)
            w.hotkey_file.set_keypair(hk,encrypt=False)
            w._set_hotkeypub(hk,False)
        keys[who] = [ck.ss58_address, hk.ss58_address]
    def rpc(method,*params):
        req=Request(http,json.dumps(dict(id=1,jsonrpc="2.0",method=method,params=params)).encode(),{"Content-Type":"application/json"})
        with urlopen(req,timeout=6) as res:
            return json.load(res)["result"]

    def height():
        return int(rpc("chain_getHeader",rpc("chain_getFinalizedHead"))["number"],16)

    for _ in range(180):
        try:
            if height()>20:
                break
        except (OSError, TypeError, KeyError):
            pass
        time.sleep(1)
    else:
        raise RuntimeError("official node not finalized")
    genesis=rpc("chain_getBlockHash",0)
    disk = directory / "delegated-checkpoints.json"
    report = json.loads(disk.read_text()) if disk.exists() else dict(image=IMAGE, genesis=genesis,
               code=rpc("state_getStorageHash","0x3a636f6465",rpc("chain_getFinalizedHead")),
               spec=rpc("state_getRuntimeVersion")["specVersion"], fundedDevelopmentKeys=keys,
               btcli=subprocess.check_output([args.btcli,"--version"],text=True).strip(),
               releasedCli=subprocess.check_output([args.released_btcli,"--version"],text=True).strip(), checks={})
    assert genesis == report["genesis"]

    def check(name, operation):
        if name not in report["checks"]:
            result=operation()
            report["checks"][name]=result
            disk.write_text(json.dumps(report,indent=2)+"\n")
            print(name, result.get("extrinsic_id","") if isinstance(result,dict) else "",flush=True)
        return report["checks"][name]

    def cmd(who,*words,ok=True,signed=True,exe=None,text=False):
        command=[exe or args.btcli,*map(str,words),*base,"--wallet",who]
        if signed: command.append("--yes")
        if not text: command.append("--json")
        res=subprocess.run(command,capture_output=True,text=True,timeout=120,env=env)
        if (res.returncode==0)!=ok:
            raise RuntimeError((who,words,res.returncode,res.stdout,res.stderr))
        return res.stdout.strip() if text else json.loads(res.stdout or res.stderr)

    def raw(who,name,values,*,sudo=False,hot=False,ok=True):
        return cmd(who,"call",name,"--args",json.dumps(values),"--signer","hotkey" if hot else "coldkey",
                   *(["--sudo"] if sudo else []),ok=ok)

    def stored(field,*params,at=None):
        return st.query(("SubtensorModule",field),list(params),block=at)

    created=check("registered",lambda:cmd("source","subnet","create"))
    n=created["data"]["netuid"]
    ref=["--netuid",str(n)]
    source=keys["source"][1]
    ordinary=keys["ordinary"][1]
    check("freeze",lambda:raw("source","AdminUtils.sudo_set_admin_freeze_window",{"window":0},sudo=True))
    check("public",lambda:raw("source","AdminUtils.sudo_set_commit_reveal_weights_enabled",dict(netuid=n,enabled=False),sudo=True))
    check("noCooldown",lambda:raw("source","AdminUtils.sudo_set_weights_set_rate_limit",dict(netuid=n,weights_set_rate_limit=0),sudo=True))
    check("enrolled",lambda:raw("ordinary","SubtensorModule.burned_register",dict(netuid=n,hotkey=ordinary)))
    check("activated",lambda:cmd("source","sudo","start",*ref))
    for who,addr in (("first",keys["first"][1]),("second",keys["second"][1]),("backer",keys["backer"][0])):
        check("fund-"+who,lambda:cmd("source","wallet","transfer","--dest",addr,"--amount","2"))
    uid=stored("Uids",n,source)
    assert uid==0 and stored("Uids",n,ordinary)==1
    def height_of(tx):
        return int(tx["extrinsic_id"].split("-")[0])

    def account(address,at):
        a=st.query(("System","Account"),[address],block=at)
        return dict(nonce=a["nonce"],free=a["data"]["free"])

    def snapshot(at):
        return dict(height=at,block=rpc("chain_getBlockHash",at),
                    balances={key:account(addr,at) for key,addr in {
                        "sourceCold":keys["source"][0],"sourceHot":source,"firstHot":keys["first"][1],
                        "secondHot":keys["second"][1],"ordinaryHot":ordinary}.items()},
                    sourceRow=stored("Weights",n,0,at=at),ordinaryRow=stored("Weights",n,1,at=at),
                    sourceDelegate=st.at(at).read("mech_weight_delegate",netuid=n,mechid=0,hotkey_ss58=source))

    def paid(label, who, operation, succeeds=True):
        tx=check(label,operation)
        h=height_of(tx)
        before,after=snapshot(h-1),snapshot(h)
        name=who+"Hot"
        fee=before["balances"][name]["free"]-after["balances"][name]["free"]
        assert after["balances"][name]["nonce"]==before["balances"][name]["nonce"]+1 and fee>0,(label,fee,before,after)
        if who in ("first","second"):
            assert all(before["balances"][k]==after["balances"][k] for k in ("sourceHot","sourceCold")),(label,before,after)
        assert tx["success"] is succeeds,tx
        check(label+"Proof",lambda:dict(before=before,after=after,feeRao=fee))
        return after

    def read_delegate(hot):
        return cmd("source","weights","delegate","show",*ref,"--hotkey",hot,signed=False,exe=args.released_btcli)

    def grant(who,target):
        return cmd(who,"weights","delegate","set",*ref,"--delegate",target)

    def weight(who,target,weighted,*,ok=True):
        return cmd(who,"weights","set",*ref,"--for-hotkey",target,"--uids",str(weighted),"--weights","1",ok=ok)

    def delegated_raw(who,target,weighted,ok):
        return raw(who,"SubtensorModule.set_mechanism_weights_for",
                   dict(netuid=n,mecid=0,hotkey=target,uids=[weighted],weights=[65535],version_key=0),hot=True,ok=ok)

    first,second=keys["first"][1],keys["second"][1]
    initial=check("grantInitial",lambda:read_delegate(source))
    assert initial["delegate"] is None
    assert paid("grant","source",lambda:grant("source",first))["sourceDelegate"]==first
    assert check("grantRead",lambda:read_delegate(source))["delegate"]==first
    check("wrongMechanism",lambda:cmd("first","weights","set",*ref,"--for-hotkey",source,"--mechid","1",
                                       "--uids","1","--weights","1",ok=False))
    result=paid("publicGrade","first",lambda:weight("first",source,1))
    assert result["sourceRow"]==[[1,65535]] and not result["ordinaryRow"],result
    assert stored("Uids",n,first) is None
    assert paid("replace","source",lambda:grant("source",second))["sourceDelegate"]==second
    denied=paid("oldDelegateDenied","first",lambda:delegated_raw("first",source,0,False),False)
    assert denied["sourceRow"]==result["sourceRow"] and report["checks"]["oldDelegateDenied"]["error"]["name"]=="NotMechWeightDelegate"
    result=paid("replacementGrade","second",lambda:weight("second",source,0))
    assert result["sourceRow"]==[[0,65535]],result
    assert paid("revoke","source",lambda:cmd("source","weights","delegate","revoke",*ref))["sourceDelegate"] is None
    assert check("revokedRead",lambda:read_delegate(source))["delegate"] is None
    check("revokedPreflight",lambda:weight("second",source,1,ok=False))

    def stake_list():
        extent=check("backing",lambda:cmd("backer","stake","add",*ref,"--hotkey",source,"--amount-tao","0.1",
                                       "--no-mev-shield",exe=args.released_btcli))
        bound=height_of(extent)
        for _ in range(80):
            at=height()
            if at>=bound:
                amt=st.at(at).read("stake",coldkey_ss58=keys["backer"][0],hotkey_ss58=source,netuid=n).rao
                if amt>0:break
            time.sleep(0.5)
        else:
            raise RuntimeError("positive stake missing in finalized storage")
        rows=cmd("backer","stake","list",signed=False,exe=args.released_btcli)
        human=cmd("backer","stake","list",signed=False,exe=args.released_btcli,text=True)
        assert str(n) in str(rows) and source in json.dumps(rows) and human, (rows,human)
        return dict(at=at,block=rpc("chain_getBlockHash",at),netuid=n,coldkey=keys["backer"][0],
                    beneficiaryHotkey=source,registeredUid=stored("Uids",n,source,at=at),stakeAtomic=amt,
                    results=rows,human=human)
    check("fundedStakeList",stake_list)
    return report


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli",default="btcli")
    p.add_argument("--released-btcli",default="btcli")
    p.add_argument("--port",help="use an existing isolated loopback fixture and its temporary directory")
    p.add_argument("--fixture-dir",type=Path)
    p.add_argument("--output",type=Path,required=True)
    args=p.parse_args()
    if bool(args.port)!=bool(args.fixture_dir):
        p.error("--port and --fixture-dir must be supplied together")
    if args.port:
        result=exercise(str(int(args.port)),args.fixture_dir,args)
    else:
        with tempfile.TemporaryDirectory(prefix="silt-bt-delegated-") as tmp:
            with official_node(Path(tmp).name) as port:
                result=exercise(port,Path(tmp),args)
    args.output.write_text(json.dumps(result,indent=2)+"\n")
