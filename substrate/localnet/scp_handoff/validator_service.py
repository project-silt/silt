"""Run a bonded voting key against a local SDK. Peer data travels over native node connections."""
import base64
import hashlib
import json
import os
from pathlib import Path
import queue
import sqlite3
import subprocess
import threading
import time
from urllib.error import URLError

from bonded_native_peer import rpc, ballot_id, compact_vote
from mainnet_activation import MAINNET_SCP_SPEC
from bonded_wire import batch, vector, unpack

VOTERS = "0x" + "60e157355048e5285c9250d1afa73ff1" * 2


def identity(key):
    return hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + key).digest()[:32].hex()


def roster_at(parent):
    record = bytes.fromhex(rpc("state_getStorage", VOTERS, parent)[2:])
    if record[:1] != b"\0":
        raise ValueError("invalid dynamic roster flag")
    pos = 1
    def compact():
        nonlocal pos
        width = (1, 2, 4)[record[pos] & 3]
        value = int.from_bytes(record[pos:pos + width], "little") >> 2
        pos += width
        return value
    count = compact()
    if not 1 <= count <= 128:
        raise ValueError("invalid dynamic roster count")
    result = {}
    for _ in range(count):
        if compact() != 1952 or len(record) - pos < 1952:
            raise ValueError("invalid voting key")
        pk = record[pos:pos + 1952]
        pos += 1952
        result[identity(pk)] = base64.b64encode(pk).decode()
    if pos != len(record) or len(result) != count or list(result) != sorted(result):
        raise ValueError("invalid dynamic roster ordering")
    return result


def publish(parent, kind, value):
    data = json.dumps([kind, value],separators=(",",":")).encode()
    # Split large SDK blocks. The receiver bounds and reassembles by content digest.
    if len(data) > 16 << 20:
        raise ValueError("validator message too large")
    digest = hashlib.sha256(data).digest()
    size = 900_000
    for start in range(0,len(data),size):
        frame = digest + start.to_bytes(4,"little") + len(data).to_bytes(4,"little") + data[start:start+size]
        rpc("silt_validatorPublish", parent, "0x"+frame.hex())


class Inbox:
    def __init__(self, parent):
        self.parent = parent
        self.cursors = {}
        self.partial = {}
        self.peers = []
        self.discover = 0
        self.seen = set()

    def poll(self):
        if time.monotonic() >= self.discover:
            self.peers = [p["peerId"] for p in rpc("system_peers")][:128]
            self.discover = time.monotonic() + 1
        for peer in self.peers:
            for _ in range(24):
                idx = self.cursors.get(peer,0)
                try:
                    raw = rpc("silt_validatorRead",peer,self.parent,idx)
                except (RuntimeError, URLError, ConnectionError):
                    break
                if raw is None:
                    break
                self.cursors[peer] = idx+1
                frame = bytes.fromhex(raw[2:])
                if len(frame)<41:
                    continue
                ident, offset, size = frame[:32],int.from_bytes(frame[32:36],"little"),int.from_bytes(frame[36:40],"little")
                if ident in self.seen or size > 16 << 20:
                    continue
                if offset==0:
                    # One incomplete frame sequence per peer, with a shared memory limit.
                    if sum(map(len,self.partial.values())) > 32 << 20:
                        self.partial.clear()
                    self.partial[peer]=bytearray()
                buf = self.partial.get(peer)
                if buf is None or offset!=len(buf) or len(frame)-40+offset>size:
                    continue
                buf.extend(frame[40:])
                if len(buf)==size:
                    del self.partial[peer]
                    if hashlib.sha256(buf).digest()==ident:
                        try:
                            packet=json.loads(buf)
                        except (ValueError,RecursionError):
                            continue
                        if isinstance(packet,list) and len(packet)==2 and isinstance(packet[0],str) and isinstance(packet[1],dict):
                            self.seen.add(ident)
                            yield packet


def parent_votes(parent, height):
    if height==400001:
        return vector([])
    rec=rpc("chain_getBlock",parent)
    for tag,cert in rec["justifications"]:
        rawtag=bytes.fromhex(tag[2:]) if isinstance(tag,str) else bytes(tag)
        if rawtag==b"SSCP":
            data=bytes.fromhex(cert[2:]) if isinstance(cert,str) else bytes(cert)
            if height==400002:
                return vector([compact_vote(json.loads(data)["envelopes"][0],["founder"])])
            return data
    raise ValueError("missing prior SCP certificate")


def recorded_indices(parent):
    # The H+1 block body, rather than any node's locally stored justification,
    # is the canonical record of votes already credited for H.
    def number(data, pos):
        width = (1, 2, 4)[data[pos] & 3]
        return int.from_bytes(data[pos:pos+width], "little") >> 2, pos + width

    for encoded in rpc("chain_getBlock",parent)["block"]["extrinsics"]:
        data = bytes.fromhex(encoded[2:])
        _, pos = number(data, 0)
        if data[pos:pos+4] != bytes([5, 2, 10, 0]):
            continue
        count, pos = number(data, pos+4)
        indices = set()
        for _ in range(count):
            indices.add(data[pos])
            size, pos = number(data, pos+9)
            if size != 3309 or pos+size > len(data):
                raise ValueError("incomplete finalized ballot")
            pos += size
        return indices
    raise ValueError("finalized block lacks its bonded consensus inherent")


def supplemental_votes(args, setup, key, parent):
    height = setup["Height"] - 2
    if height <= 400001:
        return []
    vote_parent = rpc("chain_getBlockHash", height-1)
    target = rpc("chain_getBlockHash", height)[2:]
    ids = sorted(roster_at(vote_parent))
    if 2*len(ids)//3 + 1 == len(ids):
        return []
    recorded = recorded_indices(parent)
    if len(recorded) == len(ids):
        return []
    local = args.state/"slots"/setup["Anchor"]["genesis"]/identity(key)/str(height)/"slot.json"
    envelopes = []
    if local.is_file():
        journal = json.loads(local.read_bytes()).get("slot") or {}
        envelopes.extend(journal.get("peerFinal", {}).values())
        if journal.get("last"):
            envelopes.append(journal["last"])
    for kind, item in Inbox(vote_parent).poll():
        if kind == "ballot":
            envelopes.append(item)
    result = set()
    for envelope in envelopes:
        try:
            msg = ballot_id(envelope)
            if (msg["phase"] == "externalize" and msg["slot"] == height
                    and msg["topic"]["C"]["X"] == target
                    and ids.index(msg["sender"]) not in recorded):
                raw = compact_vote(envelope,ids)
                if len(raw) == 3320 and len(result) < 256:
                    result.add(raw)
        except (KeyError, TypeError, ValueError, OverflowError, RecursionError):
            continue
    return sorted(result)


def send(child, event):
    child.stdin.write(json.dumps(event,separators=(",",":")).encode()+b"\n")
    child.stdin.flush()


def run(args,password,anchor):
    public=json.loads(subprocess.check_output([args.wallet,"export-ml-public",args.key],
        input=json.dumps({"password":password}).encode()))["public_key"]
    key=bytes.fromhex(public)
    mine=identity(key)
    args.state.mkdir(mode=0o700,parents=True,exist_ok=True)
    import fcntl
    with (args.state/"service.lock").open("a+b") as lock, sqlite3.connect(args.state/"bonded.sqlite") as db:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        db.execute("PRAGMA synchronous=FULL")
        db.execute("CREATE TABLE IF NOT EXISTS bodies(height INTEGER,hash TEXT,body TEXT,PRIMARY KEY(height,hash))")
        while True:
            try:
                parent=rpc("chain_getFinalizedHead")
                num=int(rpc("chain_getHeader",parent)["number"],16)
                if num<=400000:
                    parent="0x"+anchor["terminal"]
                    num=400000
                if rpc("chain_getBlockHash",0)!="0x"+anchor["genesis"] or rpc("chain_getBlockHash",400000)!="0x"+anchor["terminal"]:
                    raise ValueError("validator chain differs from pinned terminal")
                v=rpc("state_getRuntimeVersion",parent)
                if (v["specName"],v["specVersion"])!=(("silt-pq",MAINNET_SCP_SPEC) if args.production else ("silt-scp-lab",45)):
                    raise ValueError("unexpected validator runtime")
                h=num+1
                keys=anchor["publicKeys"] if h==400001 else roster_at(parent)
                name="founder" if h==400001 else mine
                config=dict(genesis=anchor["genesis"],terminal=parent[2:],threshold=2*len(keys)//3+1,publicKeys=keys)
                setup=dict(Password=password,State=str(args.state/"slots"),Height=h,Anchor=config)
                # Make advance/restart idempotent. Persist all approved bodies before
                # feeding their envelopes into the durable, independently locked engine.
                try:
                    slot(args,db,setup,key,name,parent,keys)
                except RuntimeError:
                    latest = rpc("chain_getFinalizedHead")
                    if latest == parent or int(rpc("chain_getHeader", latest)["number"],16) < h:
                        raise
                with db:
                    db.execute("DELETE FROM bodies WHERE height < ?", (h-2,))
            except (URLError,ConnectionError,TimeoutError):
                time.sleep(.25)


def slot(args,db,setup,key,name,parent,keys):
    h=setup["Height"]
    eligible=keys.get(name)==base64.b64encode(key).decode()
    cmd=[args.engine,"-bonded-validator",args.key]
    inbox=Inbox(parent)
    checks=[]
    # A bonded newcomer advertises its signed attendance on its own peer feed.
    # The candidate builder executes the runtime to check bonding and the signature.
    if not eligible or h==400001:
        check=json.loads(subprocess.check_output(cmd,input=json.dumps(dict(setup,Attendance=True)).encode()+b"\n"))
        if eligible:
            checks.append(check)
        else:
            publish(parent,"checkin",check)
    prior=parent_votes(parent,h)
    extras = []
    def build(receipts, additional=None):
        votes = extras if additional is None else additional
        return rpc("silt_privateScpCandidate",parent,batch(key if h==400001 else None,prior,vector(votes),receipts))
    def at_parent():
        tip=rpc("chain_getFinalizedHead")
        return tip==parent or (h==400001 and int(rpc("chain_getHeader",tip)["number"],16)<=400000)
    child=None
    try:
        if eligible:
            bodies={row[0]:json.loads(row[1]) for row in db.execute("SELECT hash,body FROM bodies WHERE height=? ORDER BY rowid",(h,))}
            if not bodies:
                # Leave time for a directly connected bonded account to check in.
                arrivals = {}
                end = time.monotonic() + .7
                while at_parent():
                    for kind, receipt in inbox.poll():
                        if kind == "checkin" and len(arrivals) < 128:
                            try:
                                pk = unpack(receipt["pk"])
                                if len(pk) == 1952 and len(unpack(receipt["sig"])) == 3309:
                                    arrivals.setdefault((receipt["pk"],receipt["sig"]), receipt)
                            except (TypeError, KeyError, ValueError):
                                continue
                    if time.monotonic() >= end:
                        try:
                            cand = build(checks)
                            break
                        except RuntimeError as exc:
                            if "waiting for next SCP slot" not in str(exc):
                                raise
                    time.sleep(.08)
                else:
                    return
                offers = supplemental_votes(args, setup, key, parent)
                if offers:
                    try:
                        cand = build(checks, offers)
                        extras.extend(offers)
                    except RuntimeError:
                        for vote in offers:
                            try:
                                candidate = build(checks, extras + [vote])
                            except RuntimeError:
                                continue
                            extras.append(vote)
                            cand = candidate
                for receipt in arrivals.values():
                    try:
                        candidate = build(checks + [receipt])
                    except RuntimeError:
                        continue
                    checks.append(receipt)
                    cand = candidate
                if rpc("silt_privateScpValidateCandidate",cand["block"])!=cand["hash"]:
                    raise ValueError("candidate execution mismatch")
                with db:
                    db.execute("INSERT INTO bodies VALUES(?,?,?)",(h,cand["hash"],json.dumps(cand)))
                bodies[cand["hash"]]=cand
            first=next(iter(bodies.values()))
            child=subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
            send(child,setup)
            ready=json.loads(child.stdout.readline())
            if ready.get("event")!="ready":
                raise RuntimeError("validator engine did not open its journal")
            send(child,dict(op="start",height=h,parent=parent[2:],value=first["hash"][2:],collectCertificate=True))
            messages=queue.Queue()
            def reader(out):
                try:
                    for line in out: messages.put(json.loads(line))
                finally: messages.put(None)
            threading.Thread(target=reader,args=(child.stdout,),daemon=True).start()
            for c in bodies.values():
                publish(parent,"proposal",c)
                if c!=first:
                    approve(child,c,parent,h)
        # Start with a fresh cursor: ballots can arrive during check-in collection.
        inbox=Inbox(parent)
        expired = {}
        def accept(item):
            value = item["hash"]
            with db:
                db.execute("INSERT INTO bodies VALUES(?,?,?)",(h,value,json.dumps(item)))
            bodies[value] = item
            approve(child,item,parent,h)
        while at_parent():
            if eligible:
                while not messages.empty():
                    msg=messages.get()
                    if msg is None:
                        raise RuntimeError("validator engine exited during slot")
                    if msg["event"]=="envelope":
                        publish(parent,"ballot",msg["envelope"])
                    elif msg["event"]=="certificate":
                        cert=msg["certificate"]
                        selected=bodies["0x"+cert["value"]]
                        wire=json.dumps(cert).encode() if h==400001 else vector([compact_vote(e,sorted(keys)) for e in cert["envelopes"]])
                        packet={"block":selected["block"],"proof":"0x"+wire.hex()}
                        got=rpc("silt_privateScpImport",packet["block"],packet["proof"])
                        if got!=selected["hash"]:raise ValueError("certified hash mismatch")
                        publish(parent,"commit",packet)
                        print(json.dumps({"height":h,"hash":got,"voters":len(keys),"signatures":len(cert["envelopes"])}),flush=True)
                        return
            for kind,item in inbox.poll():
                if kind=="commit":
                    try:
                        rpc("silt_privateScpImport",item["block"],item["proof"])
                    except (RuntimeError,KeyError,TypeError):continue
                    return
                if not eligible:continue
                if kind=="proposal" and len(bodies)<16:
                    try:
                        value=item["hash"]
                        if (not isinstance(value,str) or value in bodies or item["height"] != h
                                or not isinstance(item["block"], str) or not isinstance(item["header"], str)):
                            continue
                        raw_header = bytes.fromhex(item["header"][2:])
                        if ("0x"+hashlib.blake2b(raw_header,digest_size=32).hexdigest() != value
                                or raw_header[:32].hex() != parent[2:]
                                or not item["block"].startswith(item["header"])):
                            continue
                        try:
                            validated = rpc("silt_privateScpValidateCandidate",item["block"])
                        except RuntimeError as exc:
                            # The SDK checks the parent, height, engine and future clock before
                            # this preparation-age check. A retained vote can resume that slot.
                            if "new proposal has an expired SCP slot" in str(exc) and len(expired)<16:
                                expired[value[2:]] = item
                            continue
                        if validated == value:
                            accept(item)
                    except (KeyError,TypeError,ValueError,RuntimeError):continue
                if kind=="ballot":
                    if expired:
                        proof = subprocess.run([args.engine,"-verify-retained-ballot"],
                            input=json.dumps(dict(Anchor=setup["Anchor"],Height=h,Envelope=item)).encode(),
                            stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
                        if proof.returncode == 0:
                            for value in json.loads(proof.stdout):
                                candidate = expired.pop(value,None)
                                if candidate is None or candidate["hash"] in bodies or len(bodies)>=16:
                                    continue
                                try:
                                    # Execute roots, extrinsics and inherents at the same
                                    # finalized parent. Full block import still needs quorum.
                                    if rpc("state_call","Core_execute_block",candidate["block"],parent)=="0x" and at_parent():
                                        accept(candidate)
                                except RuntimeError:
                                    continue
                    send(child,dict(op="deliver",envelope=item))
            time.sleep(.04)
    finally:
        if child is not None:
            child.stdin.close()
            try: child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                child.kill();child.wait()


def approve(child,cand,parent,height):
    send(child,dict(op="approve",height=height,parent=parent[2:],value=cand["hash"][2:],
        header=base64.b64encode(bytes.fromhex(cand["header"][2:])).decode()))
