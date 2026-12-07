"""Run a registered Stocktensor miner and validator over the default Silt SDK axon."""
from contextlib import ExitStack
import fcntl
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import secrets
import shutil
import ssl
import subprocess
import tempfile
import time
from types import SimpleNamespace

from docker_handoff import docker
from sdk_docker import wait
from sdk_private_peer_tls import credentials
from sdk_wallet import extrinsic_bytes, local, MAX_BLOCK_ITEM_BYTES, PQ_SPEC_NAMES, require, supports_runtime
from silt_subtensor import SiltSubtensor

IMAGE = "silt-stocktensor-worker:pq-v38-0bd6b69"


def _ro(source, target):
    return ("--mount", f"type=bind,source={Path(source).resolve()},target={target},readonly")


def _json(doc):
    return json.dumps(doc, sort_keys=True, separators=(",",":"), allow_nan=False).encode()


def _save_round_file(path, value):
    temporary = path.with_suffix(".tmp")
    with temporary.open("wb") as stream:
        stream.write(_json(value))
        stream.flush()
        os.fsync(stream.fileno())
    temporary.replace(path)
    directory = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def wait_to_publish(chain, asset, miner):
    """Observe the miner's endpoint cooldown before signing a replacement publication."""
    query = {"Serving": {"asset": list(asset), "hotkey": list(bytes.fromhex(miner))}}
    def remaining():
        height, block = chain.head()
        serving = chain.query(query, block)
        if not serving or not serving["axon"]:
            return 0
        last, _ = serving["axon"]
        return max(0, last + serving["rate_limit"] - (height + 1))
    blocks = remaining()
    if blocks:
        wait("miner eligible to publish its replacement Stocktensor endpoint", lambda: remaining() == 0,
             timeout=max(240, 60 + 6 * blocks))


def verify_archive(work, image=IMAGE):
    """Replay all Silt signatures and upstream Stocktensor scores in the pinned offline fixture."""
    with tempfile.TemporaryDirectory(prefix="stocktensor-public-replay-") as tmp:
        scope = Path(tmp, "scope.json")
        scope.write_bytes(_json(work["scope"]))
        return docker("run", "--pull=never", "--rm", "--network", "none", "-i", "--read-only",
                      "--cap-drop", "ALL", *_ro(scope, "/work.json"), image, "verify", "--scope", "/work.json",
                      input_text=json.dumps({k:work[k] for k in ("jobs","bundle")}), timeout=60)


def verify_restart(work, wallet):
    """Check the public messages used to distinguish an expired job from a replay."""
    probe = work["restartedMiner"]
    if "priorRequest" in probe:
        prior = probe["priorRequest"]
        accepted, = (job for job in work["jobs"]
                     if job["request"]["message"]["job_sha256"] == prior["message"]["job_sha256"])
        archived = accepted["request"]["message"]
        original = prior["message"]
        require(all(archived[k] == original[k] for k in archived if k not in ("expires","challenge"))
                and local(wallet, "work-verify", data=prior)["account"] == work["scope"]["validator"]
                and probe["priorAnswer"]["message"] == dict(original,
                    result_sha256=hashlib.sha256(_json(probe["priorResponse"])).hexdigest())
                and local(wallet, "work-verify", data=probe["priorAnswer"])["account"] == work["scope"]["miner"]
                and all(probe["priorResponse"][k] == accepted["response"][k] for k in ("task_id","miner","forecast")),
                "fresh pre-restart control differs from archived job")
    else:
        accepted, = (job for job in work["jobs"] if job["request"]["message"]["challenge"] == probe["rejectedChallenge"])
        original = accepted["request"]["message"]
    require(probe["rejectedChallenge"] == original["challenge"], "unrelated restart challenge")
    fresh, expired, answer = probe["freshRequest"], probe["expiredRequest"], probe["freshAnswer"]
    require(probe["expires"] == original["expires"] and expired["message"]["expires"] < probe["checkedAt"]
            < min(original["expires"], fresh["message"]["expires"]), "restart challenges do not have the claimed validity")
    require(len({packet["challenge"] for packet in (original, fresh["message"], expired["message"])}) == 3,
            "restart challenges must differ")
    for packet in (fresh, expired):
        require(all(packet["message"][k] == original[k] for k in original if k not in ("challenge","expires"))
                and local(wallet,"work-verify",data=packet)["account"] == work["scope"]["validator"],
                "different or unauthorized restart request")
    response = probe["response"]
    require(all(response[k] == accepted["response"][k] for k in ("task_id","miner","forecast"))
            and answer["message"] == dict(fresh["message"], result_sha256=hashlib.sha256(_json(response)).hexdigest())
            and local(wallet,"work-verify",data=answer)["account"] == work["scope"]["miner"], "incorrect restart answer")
    require([probe[k] for k in ("replayHttpStatus","unsignedHttpStatus","expiredHttpStatus","freshHttpStatus")] ==
            [401,401,401,200], "restart probe status mismatch")


def attest_grade(chain, grader_key, work, grade_receipt):
    """Bind the public signed bundle to the finalized grade and signer through the native work context."""
    scope = work["scope"]
    require(scope["genesis"] == chain.genesis and scope["validator"] == local(chain.wallet, "address", grader_key)["account"],
            "wrong Stocktensor grade signer or chain")
    block, height = grade_receipt["block"], grade_receipt["height"]
    tip, _ = chain.head()
    require(tip >= height and chain.call("chain_getBlockHash", height) == block, "grade block is not finalized")
    body = chain.call("chain_getBlock", block)["block"]["extrinsics"]
    hashes = {"0x" + hashlib.blake2b(extrinsic_bytes(item, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest() for item in body}
    require(grade_receipt["extrinsic_hash"] in hashes, "grade transaction is missing from the finalized block")
    base = {"asset": scope["asset"]}
    require(chain.query({"Netuid":base}, block) == scope["netuid"], "wrong subnet for grade")
    neurons = {n["uid"]:bytes(n["hotkey"]).hex() for n in chain.query({"Neurons":base}, block) if n and n.get("hotkey")}
    require(neurons.get(scope["graderUid"]) == scope["validator"] and neurons.get(scope["minerUid"]) == scope["miner"],
            "work identities changed at grade finality")
    row = chain.query({"MechanismEpoch":dict(**base,mechanism=0)}, block)["members"][scope["graderUid"]]
    require(row and row["permitted"] and row["weights"] == work["weights"], "finalized grade differs from the work")
    require(work["verification"] == verify_archive(work, work["workerImage"]), "Stocktensor bundle digest mismatch")
    if "restartedMiner" in work:
        verify_restart(work,chain.wallet)
    statement = dict(domain="silt/stocktensor/finalized-grade/v1", genesis=chain.genesis, netuid=scope["netuid"],
                     validator=scope["validator"], miner=scope["miner"], weights=work["weights"],
                     bundleHash=work["verification"], height=height, block=block, extrinsic=grade_receipt["extrinsic_hash"])
    message = dict(genesis=chain.genesis.removeprefix("0x"), netuid=scope["netuid"], validator=scope["validator"],
                   miner=scope["miner"], challenge=hashlib.sha256(statement["domain"].encode()).hexdigest(),
                   expires=1, job_sha256=hashlib.sha256(_json(statement)).hexdigest(), result_sha256=None)
    proof = local(chain.wallet, "work-sign", grader_key, data={"message":message})
    packet = dict(message=message,proof=proof)
    require(local(chain.wallet,"work-verify",data=packet)["account"] == scope["validator"], "invalid finalized grade proof")
    return dict(statement=statement, packet=packet)


def _transport_controls(miner, grader, host):
    def probe(group="X25519MLKEM768", sigalgs="mldsa65", client=True):
        cmd = ["docker","exec","-i",grader,"openssl","s_client","-tls1_3","-connect",f"{host}:8443",
               "-CAfile","/link/peer-ca.pem","-verify_return_error","-verify_hostname","miner.test",
               "-groups", group,"-sigalgs",sigalgs,"-brief","-ign_eof"]
        if client:
            cmd += ["-cert","/link/identity.pem","-key","/link/identity.pem"]
        run = subprocess.run(cmd,input="GET / HTTP/1.0\r\n\r\n",text=True,capture_output=True,timeout=15)
        return run.stdout + run.stderr
    ok = probe()
    require("TLSv1.3" in ok and "X25519MLKEM768" in ok and "mldsa65" in ok.lower().replace("-","")
            and "HTTP/" in ok and " 404 " in ok, "Stocktensor mTLS probe did not reach the real application: " + ok)
    for label, transcript, expected in (("classical key agreement",probe(group="X25519"),"handshake failure"),
                                        ("classical signatures",probe(sigalgs="ecdsa_secp256r1_sha256"),"handshake failure"),
                                        ("missing client certificate",probe(client=False),"certificate required")):
        require("HTTP/" not in transcript and expected in transcript.lower(), f"unexpected {label} result: {transcript}")
    code = "import socket,sys; s=socket.socket(); s.settimeout(2); print(s.connect_ex((sys.argv[1],8080)))"
    require(int(docker("exec",grader,"python3","-c",code,host)) != 0, "raw miner backend is reachable")
    return dict(protocol="TLS 1.3", keyAgreement="X25519MLKEM768", peerCertificates="ML-DSA-65",
                classicalKeyAgreementRejected=True,classicalOnlySignatureAlgorithmsRejected=True,missingClientCertificateRejected=True,
                plaintextBackendBlocked=True, hostPublishedPorts=0)


def restart_replay_check(restart, gateway, transport, scope, key, home, accepted, ready):
    """Restart the miner, then send the same live signed request and a newly signed one."""
    post = ("import sys,json,urllib.request,urllib.error\n"
            "r=urllib.request.Request('http://127.0.0.1:18080/forecast',data=sys.stdin.buffer.read(),"
            "headers={'Content-Type':'application/json'})\n"
            "try:\n with urllib.request.urlopen(r,timeout=75) as resp: print(json.dumps([resp.status,json.load(resp)]))\n"
            "except urllib.error.HTTPError as e: print(json.dumps([e.code,None]))")
    def send(packet):
        payload = {"task": accepted["task"], "packet": packet}
        return json.loads(docker("exec","-i",gateway,"python3","-c",post,input_text=json.dumps(payload),timeout=85))
    channel = transport.work_channel(scope["netuid"], validator_uid=scope["graderUid"], miner_uid=scope["minerUid"],
                                     journal=home/"restart-probe.sqlite")
    task = _json(accepted["task"])
    original = accepted["request"]
    prior = {}
    if original["message"]["expires"] <= time.time() + 30:
        # An older outbox result still earns its original grade. Use a live
        # copy of that task solely to establish the separate miner replay probe.
        original = channel.issue(key, task, lifetime=120)
        status, observed = send(original)
        require(status == 200 and channel.accept_answer(observed["packet"], _json(observed["response"])) == scope["miner"],
                "could not establish live pre-restart control")
        prior = dict(priorRequest=original, priorResponse=observed["response"], priorAnswer=observed["packet"])
    restart()
    wait("restarted Stocktensor miner",ready,50)
    status, _ = send(original)
    checked = int(time.time())
    require(status == 401 and checked < original["message"]["expires"], "live replay survived the miner restart or expired")
    replacement = channel.issue(key, task, lifetime=120)
    unsigned_status, _ = send({"message":dict(replacement["message"],challenge=secrets.token_hex(32))})
    expired_message = dict(replacement["message"], challenge=secrets.token_hex(32), expires=checked-1)
    expired_proof = local(transport.chain.wallet,"work-sign",key,data={"message":expired_message})
    expired = dict(message=expired_message,proof=expired_proof)
    expired_status, _ = send(expired)
    require(unsigned_status == 401 and expired_status == 401, "restarted miner accepted unsigned or expired work")
    status, record = send(replacement)
    require(status == 200 and all(record["response"][k] == accepted["response"][k] for k in ("task_id","miner","forecast"))
            and channel.accept_answer(record["packet"], _json(record["response"])) == scope["miner"],
            "fresh signed forecast failed after the miner restart")
    return dict(**prior, rejectedChallenge=original["message"]["challenge"], expires=original["message"]["expires"],
                checkedAt=checked,replayHttpStatus=401,unsignedHttpStatus=unsigned_status,
                expiredRequest=expired,expiredHttpStatus=expired_status,freshHttpStatus=status,
                freshRequest=replacement,freshAnswer=record["packet"], response=record["response"])


def run_round(chain, home, asset, grader_key, miner_key, *, worker_rpc):
    """Return the upstream grade after PQ worker exchange and independent finalized directory checks."""
    Path(home).mkdir(mode=0o700, parents=True, exist_ok=True)
    with (Path(home)/"round.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        return _run_round(chain, home, asset, grader_key, miner_key, worker_rpc=worker_rpc)


def _run_round(chain, home, asset, grader_key, miner_key, *, worker_rpc):
    from silt_axon import miner_gateway_config
    from urllib.parse import urlsplit
    require(urlsplit(worker_rpc["endpoint"]).scheme == "https", "Stocktensor requires authenticated Silt RPC")
    transport = SiltSubtensor(chain.endpoint, chain.genesis, chain.wallet)
    version = chain.call("state_getRuntimeVersion", chain.head()[1])
    require(version.get("specName") in PQ_SPEC_NAMES and supports_runtime(version, 36),
            "Stocktensor requires the encrypted-axon runtime")
    keys = {"validator": Path(grader_key), "miner":Path(miner_key)}
    accounts = {k:local(chain.wallet,"address",path)["account"] for k,path in keys.items()}
    base = dict(asset=list(asset))
    def roster():
        height, block = chain.head()
        nodes = {bytes(n["hotkey"]).hex():n["uid"] for n in chain.query({"Neurons":base}, block) if n and n.get("hotkey")}
        require(all(k in nodes for k in accounts.values()), "Stocktensor work key is absent from finalized roster")
        permits = chain.query({"MechanismEpoch":dict(**base,mechanism=0)},block)["members"]
        require(permits[nodes[accounts["validator"]]]["permitted"], "Stocktensor validator lacks a permit")
        return (height,block), {k:nodes[address] for k,address in accounts.items()}
    directory, uids = roster()
    netuid = chain.query({"Netuid":base},directory[1])
    image = docker("image","inspect","--format","{{.Id}}",os.environ.get("SILT_STOCKTENSOR_IMAGE",IMAGE))
    root_journal = Path(home)/"journals"/chain.genesis.removeprefix("0x")/str(netuid)
    validator_state = root_journal/f"validator-{uids['validator']}-{accounts['validator']}"/"forecasts"
    validator_state.mkdir(mode=0o700, parents=True, exist_ok=True)
    ready_path = validator_state / "verified-worker-result.json"
    if ready_path.is_file():
        work = json.loads(ready_path.read_bytes())
        expected_scope = dict(genesis=chain.genesis, netuid=netuid, asset=list(asset), **accounts,
                              graderUid=uids["validator"], minerUid=uids["miner"])
        require(work["workerImage"] == image and all(work["scope"][k] == v for k,v in expected_scope.items()) and
                verify_archive(work, image) == work["verification"], "cached Stocktensor publication is invalid")
        verify_restart(work, chain.wallet)
        return work
    wait_to_publish(chain, asset, accounts["miner"])
    proxy = docker("image","inspect","--format","{{.Id}}",worker_rpc["gateway_image"])
    name = "silt-pq-stock-" + secrets.token_hex(5)
    with tempfile.TemporaryDirectory(prefix="forecasts-",dir=home) as tmp, ExitStack() as stack:
        root = Path(tmp).resolve()
        scope = dict(genesis=chain.genesis,netuid=netuid,asset=list(asset),**accounts,graderUid=uids["validator"],minerUid=uids["miner"],
                     rpc=worker_rpc["endpoint"])
        (root/"scope.json").write_bytes(_json(scope))
        docker("network","create","--internal",name)
        stack.callback(docker,"network","rm",name)
        dirs = {}
        for role, peer_name in (("miner","miner.test"), ("validator","grader.test")):
            role_dir = root/role
            dirs[role] = role_dir
            role_dir.mkdir(mode=0o700)
            (role_dir/"identity.pem").write_bytes(credentials(root,peer_name))
            (role_dir/"identity.pem").chmod(0o600)
        shutil.copyfile(root/"miner.test-ca.pem",dirs["validator"]/"peer-ca.pem")
        shutil.copyfile(root/"grader.test-ca.pem",dirs["miner"]/"peer-ca.pem")
        ca_der = ssl.PEM_cert_to_DER_cert((root/"miner.test-ca.pem").read_text())
        def gateway(role, config):
            container = f"{name}-{role}"
            directory = dirs[role]
            (directory/"haproxy.cfg").write_text(config)
            docker("run","-d","--pull=never","--read-only","--cap-drop","ALL","--network",name,"--name",container,
                   *_ro(directory,"/link"),proxy,"haproxy","-W","-db","-f","/link/haproxy.cfg")
            stack.callback(docker,"rm","-f",container)
            docker("network","connect",worker_rpc["network"],container)
            return container
        miner = gateway("miner", miner_gateway_config())
        host = json.loads(docker("inspect",miner))[0]["NetworkSettings"]["Networks"][name]["IPAddress"]
        require(ipaddress.ip_address(host).is_private,"private worker network expected")
        axon = SimpleNamespace(external_ip=host, external_port=8443)
        served = transport.serve_axon(netuid,axon,wallet=miner_key,version=0,protocol=4,tls_name="miner.test",ca_der=ca_der)
        require(served.success and served.receipt["finalized"],"secure axon was not finalized")
        resolved = transport.resolve_axon(netuid,uids["miner"],tls_name="miner.test",ca_der=ca_der)
        require(resolved == (host,8443),"published worker endpoint mismatch")
        validator = gateway("validator", transport.axon_client_config(netuid, uids["miner"], tls_name="miner.test", ca_der=ca_der))
        options = ["--read-only", "--cap-drop","ALL","--security-opt","no-new-privileges",
                   *_ro(root/"scope.json","/work.json"),*_ro(worker_rpc["certificate"],"/rpc.pem"),
                   "-e","SILT_RPC_CERT=/rpc.pem"]
        if worker_rpc.get("client"):
            options.extend([*_ro(worker_rpc["client"],"/pq-rpc"),"-e","SILT_PQ_RPC_BIN=/pq-rpc"])
        def worker_argv(role, instance="first"):
            state = validator_state if role == "validator" else root/f"{role}-{instance}-state"
            state.mkdir(mode=0o700, exist_ok=True)
            journal = root_journal/f"{role}-{uids[role]}-{accounts[role]}"
            journal.mkdir(parents=True,exist_ok=True,mode=0o700)
            return ["--network","container:"+ (miner if role=="miner" else validator),*options,
                    *_ro(keys[role],"/work.key"),"--mount",f"type=bind,source={state},target=/state",
                    "--mount",f"type=bind,source={journal.resolve()},target=/journal",image,
                    "mine" if role=="miner" else "grade","--scope","/work.json","--key","/work.key","--state","/state",
                    "--journal-dir","/journal"]
        server = name+"-worker"
        docker("run","-d","--pull=never","--name",server,*worker_argv("miner"))
        stack.callback(docker,"rm","-f",server)
        def restart_miner():
            # Recreate the process with a different empty application data
            # directory. Only the enrolled identity's journal survives.
            docker("rm","-f",server)
            docker("run","-d","--pull=never","--name",server,*worker_argv("miner","restarted"))
        # Even an authorized TLS client must present a signed job before the model executes.
        unsigned = ("import sys,urllib.request,urllib.error; "
                    "r=urllib.request.Request('http://127.0.0.1:18080/forecast',data=sys.argv[1].encode(),headers={'Content-Type':'application/json'});"
                    "\ntry: print(urllib.request.urlopen(r,timeout=3).status)"
                    "\nexcept urllib.error.HTTPError as ex: print(ex.code)")
        def ready():
            probe = subprocess.run(["docker","exec",validator,"python3","-c",unsigned,"{}"],capture_output=True,text=True,timeout=7)
            return probe.stdout.strip() == "401"
        try:
            wait("Stocktensor rejects unsigned jobs through the authenticated link",ready,80)
        except BaseException as error:
            log = subprocess.run(["docker","logs","--tail","50",server],capture_output=True,text=True)
            raise RuntimeError(f"Stocktensor worker startup failed: {log.stdout}{log.stderr}") from error
        tls = _transport_controls(miner,validator,host)
        current, current_uids = roster()
        require(current_uids == uids,"worker UIDs changed")
        origin = validator_state/"round-origin.json"
        if not origin.exists():
            require(not (validator_state/"forecast.sqlite").exists(), "recover the original finalized round checkpoint")
            _save_round_file(origin, current)
        original = json.loads(origin.read_bytes())
        require(0 <= original[0] <= current[0] and chain.call("chain_getBlockHash", original[0]) == original[1],
                "stored round checkpoint is outside finalized history")
        result = json.loads(docker("run","--rm","--pull=never",*worker_argv("validator"),timeout=240))
        sample = result["jobs"][0]
        unsigned_task = {"task": sample["task"], "packet": {"message": dict(sample["request"]["message"], challenge=secrets.token_hex(32))}}
        require(docker("exec",validator,"python3","-c",unsigned,json.dumps(unsigned_task)) == "401",
                "forecast with a stripped job signature was accepted")
        restarted = restart_replay_check(restart_miner,validator,transport,scope,grader_key,root,result["jobs"][-1],ready)
        digest = verify_archive(dict(scope=scope,bundle=result["bundle"],jobs=result["jobs"]),image)
        require(digest == result["verification"] and result["weights"] == [[uids["miner"],1.0]],"incorrect signed Stocktensor score")
        latest, final_uids = roster()
        require(final_uids == uids and resolved == transport.resolve_axon(netuid,uids["miner"],tls_name="miner.test",ca_der=ca_der),
                "worker identities or endpoint changed; discard scores")
        work = dict(**{k:v for k,v in result.items() if k!="weights"}, scope=scope, graderUid=uids["validator"],minerUid=uids["miner"],
                    weights=[[uids["miner"],65535]], upstreamWeights=result["weights"], unsignedJobRejected=True,
                    transport=tls, restartedMiner=restarted, entered=directory, finalizedBeforeRound=original, checkedBeforeGrade=latest,
                    serve={k:served.receipt[k] for k in ("height","block","extrinsic_hash","finalized")},
                    workerImage=image,gatewayImage=proxy)
        _save_round_file(ready_path, work)
        return work
