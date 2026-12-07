"""Test enrolled v37 Stocktensor jobs during real TLS leaf expiry and trust-anchor rotation."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from private_worker_payout import ASSET, run as enroll, save  # noqa: E402
from sdk_docker import docker, wait  # noqa: E402
from sdk_private_peer_tls import credentials  # noqa: E402
from sdk_wallet import require  # noqa: E402
from silt_axon import miner_ca_der, miner_gateway_config  # noqa: E402
from silt_subtensor import SiltSubtensor  # noqa: E402
from silt_work import _request_id  # noqa: E402
from stocktensor_pq import IMAGE, _json, _ro, wait_to_publish  # noqa: E402

# A real POST through the standard grader loopback listener. Record transport
# loss separately from a response produced by Stocktensor's HTTP handler.
POST = """import json,sys,urllib.request,urllib.error,http.client
req=urllib.request.Request('http://127.0.0.1:18080/forecast',sys.stdin.buffer.read(),{'Content-Type':'application/json'})
try:
    with urllib.request.urlopen(req,timeout=75) as r:
        out=dict(status=r.status,body=json.load(r))
except urllib.error.HTTPError as e:
    out=dict(status=e.code,error=e.read().decode()[:120])
except (OSError,http.client.HTTPException) as e:
    out=dict(status=None,error=type(e).__name__)
print(json.dumps(out))"""

STOP = """import os,signal,time
from pathlib import Path
pid=int(Path('/tmp/worker-gateway.pid').read_text())
p=Path('/proc',str(pid))
assert (p/'comm').read_text().strip() == 'haproxy'
os.kill(pid,signal.SIGTERM)
for _ in range(100):
    if not p.exists() or (p/'stat').read_text().split()[2]=='Z': break
    time.sleep(.05)
else: raise ValueError('old TLS gateway still running')
"""


def leaf(directory, name, seconds):
    """Issue a new ML-DSA key and leaf with an explicit real UTC validity interval."""

    def ssl(*cmd):
        return subprocess.run(["openssl", *cmd], cwd=directory, capture_output=True, check=True).stdout

    key, csr, pem = (name + suffix for suffix in (".key", ".csr", ".crt"))
    ssl("req", "-new", "-newkey", "ML-DSA-65", "-noenc", "-subj", "/CN=" + name, "-keyout", key, "-out", csr)
    now = int(time.time())

    def utc(stamp):
        return datetime.fromtimestamp(stamp, timezone.utc).strftime("%Y%m%d%H%M%SZ")

    ssl(
        "x509",
        "-req",
        "-in",
        csr,
        "-CA",
        name + "-ca.pem",
        "-CAkey",
        name + "-ca.key",
        "-set_serial",
        str(secrets.randbits(128) or 1),
        "-not_before",
        utc(now - 60),
        "-not_after",
        utc(now + seconds),
        "-extfile",
        name + ".ext",
        "-out",
        pem,
    )
    der = ssl("x509", "-in", pem, "-outform", "DER")
    return (directory / pem).read_bytes() + (directory / key).read_bytes(), dict(
        fingerprintSha256=hashlib.sha256(der).hexdigest(), notAfter=now + seconds
    )


def exercise(args, stack, temp):
    network, home, wallet = (p.resolve() for p in (args.network, args.home, args.wallet))
    meta = json.loads((network / "network.json").read_bytes())
    require(
        meta["ready"]
        and meta["chain_id"].startswith("silt_private_")
        and meta["transport"] == "pq-tls-v1"
        and meta["endpoint"].startswith("https://127.0.0.1:"),
        "requires a private loopback launcher",
    )
    participants = enroll(network, home, wallet, True)
    sdk = SiltSubtensor(meta["endpoint"], meta["genesis"], wallet_bin=str(wallet))
    chain = sdk.chain
    code = chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis)
    require(
        code == "0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638", "unexpected v37 build"
    )
    num = participants["netuid"]
    keys = {
        role: home / "wallets/accounts" / role / "hotkeys/default/wallet.key"
        for role in ("miner", "validator")
    }
    scope = dict(
        genesis=chain.genesis,
        netuid=num,
        asset=ASSET,
        miner=participants["hot"]["miner"],
        validator=participants["hot"]["validator"],
        graderUid=2,
        minerUid=1,
        rpc=meta["docker_endpoint"],
    )
    (temp / "scope.json").write_bytes(_json(scope))
    grader = sdk.work_channel(num, validator_uid=2, miner_uid=1, journal=temp / "grader.sqlite")
    require(
        all(grader.scope[k] == scope[k] for k in ("miner", "validator")), "roster differs from enrollment"
    )
    # Use a public canned forecast input from the pinned offline Stocktensor feed.
    task = json.loads((HERE.parent / "verified-v37-private-stocktensor-payout.json").read_bytes())["work"][
        "jobs"
    ][0]["task"]
    tag = "silt-worker-expiry-" + secrets.token_hex(5)
    docker("network", "create", "--internal", tag)
    stack.callback(docker, "network", "rm", tag)
    proxy = meta["transport_image"]
    app_image = docker(
        "image", "inspect", "--format", "{{.Id}}", os.environ.get("SILT_STOCKTENSOR_IMAGE", IMAGE)
    )
    sides = ("miner", "grader")
    names = {role: f"{tag}-{role}" for role in sides}
    paths = {}
    for role in sides:
        paths[role] = temp / role
        paths[role].mkdir(mode=0o700)
        docker(
            "run",
            "--pull=never",
            "-d",
            "--name",
            names[role],
            "--read-only",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--tmpfs",
            "/tmp",
            "--network",
            tag,
            *_ro(paths[role], "/link"),
            proxy,
            "sleep",
            "infinity",
        )
        stack.callback(docker, "rm", "-f", names[role])
    docker("network", "connect", meta["docker_network"], names["miner"])
    ip = json.loads(docker("inspect", names["miner"]))[0]["NetworkSettings"]["Networks"][tag]["IPAddress"]
    authority = temp / "authority-0"
    authority.mkdir(mode=0o700)
    for role in sides:
        (paths[role] / "identity.pem").write_bytes(credentials(authority, role + ".test"))

    def trust(directory):
        for role, peer in (("grader", "miner"), ("miner", "grader")):
            shutil.copyfile(directory / (peer + ".test-ca.pem"), paths[role] / "peer-ca.pem")

    def serve(directory):
        wait_to_publish(chain, ASSET, scope["miner"])
        tx = sdk.serve_axon(
            num,
            SimpleNamespace(external_ip=ip, external_port=8443),
            wallet=keys["miner"],
            version=0,
            protocol=4,
            tls_name="miner.test",
            ca_der=miner_ca_der(directory / "miner.test-ca.pem"),
        )
        require(tx.success and tx.receipt["finalized"], "new axon publication did not finalize")
        return {k: tx.receipt[k] for k in ("block", "height", "extrinsic_hash")}

    def config(directory):
        return sdk.axon_client_config(
            num, 1, tls_name="miner.test", ca_der=miner_ca_der(directory / "miner.test-ca.pem")
        )

    initial = serve(authority)
    trust(authority)
    (paths["miner"] / "gateway.cfg").write_text(miner_gateway_config())
    (paths["grader"] / "gateway.cfg").write_text(config(authority))

    def activate(role, first=False):
        if not first:
            docker("exec", names[role], "python3", "-c", STOP)
        docker("exec", names[role], "haproxy", "-c", "-f", "/link/gateway.cfg")
        docker(
            "exec",
            "-d",
            names[role],
            "sh",
            "-ec",
            "echo $$ > /tmp/worker-gateway.pid; exec haproxy -db -f /link/gateway.cfg",
        )
        port = 8443 if role == "miner" else 18080
        docker(
            "exec",
            names[role],
            "python3",
            "-c",
            """
import socket, sys, time
for _ in range(100):
    with socket.socket() as s:
        if s.connect_ex(('127.0.0.1', int(sys.argv[1]))) == 0:
            break
    time.sleep(.05)
else:
    raise RuntimeError('new gateway listener did not open')
""",
            port,
        )

    for role in sides:
        activate(role, True)
    worker = names["miner"] + "-app"
    state = temp / "state"
    state.mkdir(mode=0o700)
    docker(
        "run",
        "--pull=never",
        "-d",
        "--name",
        worker,
        "--network",
        "container:" + names["miner"],
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        *_ro(HERE / "miner.py", "/test/miner.py"),
        *_ro(temp / "scope.json", "/scope.json"),
        *_ro(keys["miner"], "/miner.key"),
        *_ro(network / meta["rpc_certificate"], "/rpc.pem"),
        "-e",
        "SILT_RPC_CERT=/rpc.pem",
        "--mount",
        f"type=bind,source={state},target=/state",
        "--entrypoint",
        "python",
        app_image,
        "/test/miner.py",
    )
    stack.callback(docker, "rm", "-f", worker)
    try:
        wait("Stocktensor forecast server", lambda: (state / "ready").is_file(), 50)
    except TimeoutError:
        raise RuntimeError(docker("logs", "--tail", "18", worker))

    def post(packet):
        return json.loads(
            docker(
                "exec",
                "-i",
                names["grader"],
                "python3",
                "-c",
                POST,
                input_text=json.dumps({"task": task, "packet": packet}),
                timeout=85,
            )
        )

    def tls(rejection=None):
        result = subprocess.run(
            [
                "docker",
                "exec",
                "-i",
                names["grader"],
                "openssl",
                "s_client",
                "-tls1_3",
                "-brief",
                "-connect",
                f"{ip}:8443",
                "-CAfile",
                "/link/peer-ca.pem",
                "-cert",
                "/link/identity.pem",
                "-key",
                "/link/identity.pem",
                "-verify_hostname",
                "miner.test",
                "-verify_return_error",
                "-groups",
                "X25519MLKEM768",
                "-sigalgs",
                "mldsa65",
                *(["-ign_eof"] if rejection else []),
            ],
            capture_output=True,
            text=True,
            input="",
            timeout=10,
        )
        out = (result.stderr + result.stdout).lower()
        if rejection:
            choices = (
                ("certificate has expired", "certificate expired")
                if rejection == "certificate expired"
                else (rejection,)
            )
            matched = next((reason for reason in choices if reason in out), None)
            require(result.returncode and matched, "expected a TLS certificate alert: " + out)
            return matched
        require(
            result.returncode == 0
            and all(s in out for s in ("mldsa65", "verification: ok", "x25519mlkem768", "tlsv1.3")),
            "missing hybrid TLS negotiation: " + out,
        )
        return "TLS 1.3 / X25519MLKEM768 / ML-DSA-65"

    require(post({})["status"] == 401, "expected signed-job enforcement")
    negotiated = tls()
    counter = 0
    pool = stack.enter_context(ThreadPoolExecutor(max_workers=2))

    def issue(lifetime=180):
        return grader.issue(keys["validator"], _json(task), lifetime=lifetime)

    def held(lifetime=180):
        nonlocal counter
        packet = issue(lifetime)
        counter += 1
        seq = counter
        stack.callback(release, seq)
        future = pool.submit(post, packet)

        def accepted():
            if future.done():
                raise AssertionError(f"job ended before entering price history: {future.result()}")
            marker = state / f"accepted-{seq}"
            if marker.exists() and marker.read_text().strip():
                return float(marker.read_text())

        accepted_at = wait("miner accepted and journaled signed forecast", accepted, 15)
        return seq, packet, future, accepted_at

    def release(seq):
        (state / f"release-{seq}").touch()

    def exactly_once(packet, reply):
        require(reply["status"] == 200, "expected signed forecast: " + str(reply.get("error")))
        answer, body = reply["body"]["packet"], reply["body"]["response"]
        require(
            answer["message"]["challenge"] == packet["message"]["challenge"]
            and body["task_id"] == task["task_id"]
            and body["miner"] == scope["miner"]
            and grader.accept_answer(answer, _json(body)) == scope["miner"],
            "incorrect authenticated reply",
        )
        try:
            grader.accept_answer(answer, _json(body))
        except ValueError as exc:
            require("no outstanding" in str(exc), "unexpected duplicate refusal")
        else:
            raise ValueError("duplicate result accepted")
        return dict(
            challenge=packet["message"]["challenge"],
            http=200,
            workSigner=scope["miner"],
            resultSha256=answer["message"]["result_sha256"],
            duplicateAnswerRefused=True,
        )

    def ordinary_denied():
        # A real issued challenge never reaches history when TLS refuses it.
        attempt = issue()
        future = pool.submit(post, attempt)
        marker = state / f"accepted-{counter + 1}"
        wait("fresh request refused after expiry", lambda: future.done() or marker.exists(), 12)
        if marker.exists():
            release(counter + 1)
            release(counter)
            raise ValueError("fresh SDK gateway request reached the miner after certificate expiry")
        reply = future.result()
        require(reply["status"] is None, "unexpected HTTP response on expired credentials")
        return reply["error"]

    def renew(directory, role, seconds):
        value, cert = leaf(directory, role + ".test", seconds)
        (paths[role] / "identity.pem").write_bytes(value)
        activate(role)
        return cert

    cases = {}
    for role in sides:
        # Each side expires independently while the other credential remains valid.
        short = renew(authority, role, 18)
        tls()
        seq, packet, future, accepted = held()
        require(accepted < short["notAfter"], "certificate expired before the job started")
        wait("real certificate notAfter", lambda: time.time() >= short["notAfter"] + 1, 25)
        denied = tls("certificate expired")
        # Probe the standard gateway while the prior job is still pending. This also
        # exercises connection resumption settings on the actual production config.
        transport_error = ordinary_denied()
        release(seq)
        result = exactly_once(packet, future.result(20))
        delivered_at = time.time()
        require(post(packet)["status"] is None, "expired gateway reopened for a retry")
        fresh = renew(authority, role, 86400)
        tls()
        require(post(packet)["status"] == 401, "accepted challenge was processed again after renewal")
        s, p, f, a = held()
        release(s)
        after = exactly_once(p, f.result(20))
        cases[role + "LeafExpiry"] = dict(
            shortLeaf=short,
            renewedLeaf=fresh,
            acceptedAt=accepted,
            deliveredAt=delivered_at,
            freshHandshakeRejected=denied,
            ordinaryNewConnectionError=transport_error,
            outstandingJob=result,
            replayAfterRenewalStatus=401,
            freshJob=after,
        )
        print(role, "real expiry and renewal passed", flush=True)
    # Rotate both dedicated CAs while a real HTTP request is blocked in the miner.
    new = temp / "authority-1"
    new.mkdir(mode=0o700)
    replacements = {role: credentials(new, role + ".test") for role in sides}

    def refuse_anchor(directory):
        try:
            config(directory)
        except ValueError as exc:
            require("commitment" in str(exc), "unexpected directory error: " + str(exc))
            return str(exc)
        raise ValueError("wrong CA accepted by finalized directory")

    before_rejection = refuse_anchor(new)
    wait_to_publish(chain, ASSET, scope["miner"])
    seq, packet, future, accepted = held()
    updated = serve(new)
    after_rejection = refuse_anchor(authority)
    new_config = config(new)
    # Update the miner first. The still-running grader retains its old credentials.
    (paths["miner"] / "identity.pem").write_bytes(replacements["miner"])
    shutil.copyfile(new / "grader.test-ca.pem", paths["miner"] / "peer-ca.pem")
    activate("miner")
    lost = future.result(15)
    require(lost["status"] is None, "in-flight HTTP delivery unexpectedly survived the hard rotation")
    tls("certificate verify failed")
    # Isolate the retired client certificate: pin the new miner trust root.
    shutil.copyfile(new / "miner.test-ca.pem", paths["grader"] / "peer-ca.pem")
    client_refusal = tls("unknown ca")
    release(seq)
    # A disconnected requester may never receive an answer that the miner signed.
    rid = _request_id(packet["message"], grader.context)

    def worker_recorded():
        with sqlite3.connect(state / "jobs.sqlite") as db:
            return db.execute(
                "SELECT result FROM work_jobs WHERE role='miner' AND id=? AND result IS NOT NULL", (rid,)
            ).fetchone()

    recorded = wait("miner completed work after the wire was cut", worker_recorded, 25)[0]
    with sqlite3.connect(temp / "grader.sqlite") as db:
        require(
            db.execute("SELECT result FROM work_jobs WHERE role='validator' AND id=?", (rid,)).fetchone()
            == (None,),
            "lost response was credited",
        )
    (paths["grader"] / "identity.pem").write_bytes(replacements["grader"])
    (paths["grader"] / "gateway.cfg").write_text(new_config)
    activate("grader")
    tls()
    require(post(packet)["status"] == 401, "hard rotation allowed duplicate work")
    s, p, f, _ = held()
    release(s)
    new_result = exactly_once(p, f.result(20))
    cases["trustAnchorRotation"] = dict(
        initialPublication=initial,
        replacementPublication=updated,
        freshAnchorBeforePublication=before_rejection,
        retiredAnchorAfterPublication=after_rejection,
        retiredServerTrustControl="certificate verify failed",
        retiredClientControl=client_refusal,
        startedAt=accepted,
        challenge=packet["message"]["challenge"],
        interruptedDelivery=lost["error"],
        minerSignedResultSha256=recorded,
        graderRecordedResult=False,
        originalRetryStatus=401,
        freshJob=new_result,
        minerCaSha384=[
            hashlib.sha384(miner_ca_der(d / "miner.test-ca.pem")).hexdigest() for d in (authority, new)
        ],
    )
    # Independent deadline: valid TLS cannot turn an expired issued challenge into a usable answer.
    seq, p, f, accepted = held(8)
    wait("application deadline", lambda: time.time() >= p["message"]["expires"] + 1, 12)
    release(seq)
    deadline = f.result(15)
    require(deadline["status"] == 400, "expired job returned a signed answer")
    cases["jobDeadline"] = dict(
        challenge=p["message"]["challenge"],
        acceptedAt=accepted,
        expires=p["message"]["expires"],
        http=deadline["status"],
        freshTls=tls(),
    )
    return dict(
        scenario="Registered Stocktensor forecast held in flight across expiry and rotation",
        genesis=chain.genesis,
        runtime=37,
        runtimeCode=code,
        operatorImage=meta["image"],
        workerImage=app_image,
        gatewayImage=proxy,
        roleAccounts={k: scope[k] for k in ("miner", "validator")},
        netuid=num,
        negotiated=negotiated,
        historyCalls=counter,
        cases=cases,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("network", "home", "wallet", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-worker-credentials-") as tmp, ExitStack() as cleanup:
        record = exercise(args, cleanup, Path(tmp).resolve())
    save(args.output.resolve(), record)
    print("Verified worker certificate lifecycle", flush=True)
