"""Exchange actual SCP ballots through private gateway pairs, with one signing key per OS namespace."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from docker_handoff import docker  # noqa: E402
from sdk_private_peer_tls import credentials  # noqa: E402

TEMPLATE = HERE.parents[2] / "packages/silt-testnet/private-peer-tls.cfg.in"
CONTROL = """import json, sys, urllib.request
path, data = sys.argv[1], sys.stdin.buffer.read()
url = 'http://127.0.0.1:30332/' + path
with urllib.request.urlopen(urllib.request.Request(url, data=data or None),timeout=10) as r:
 print(r.read().decode())
"""


def wait(fn, description, seconds=20):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = fn()
        if result:
            return result
        time.sleep(0.12)
    raise RuntimeError("Timed out waiting for " + description)


def check_transport(ids, hosts, ips):
    a, b = ids[:2]
    # Verify negotiation on the same inbound ballot listener used by the networks.
    target = ips[b] + ":" + str(30400 + ids.index(a))

    def handshake(groups, sigalgs, identity=True):
        args = [
            "docker",
            "exec",
            "-i",
            hosts[a] + "-to-" + b,
            "openssl",
            "s_client",
            "-brief",
            "-ign_eof",
            "-connect",
            target,
            "-verify_hostname",
            b,
            "-CAfile",
            "/link/peer-ca.pem",
            "-verify_return_error",
            "-tls1_3",
            "-groups",
            groups,
            "-sigalgs",
            sigalgs,
        ]
        if identity:
            args += ["-cert", "/link/identity.pem", "-key", "/link/identity.pem"]
        return subprocess.run(
            args, input=b"GET / HTTP/1.0\r\n\r\n", capture_output=True, timeout=10
        )

    good = handshake("X25519MLKEM768", "mldsa65")
    good.check_returncode()
    if not all(
        s in good.stderr.decode()
        for s in (
            "TLSv1.3",
            "Signature type: mldsa65",
            "X25519MLKEM768",
            "Verification: OK",
        )
    ):
        raise ValueError("unexpected ballot transport")
    for args, reason in [
        (("X25519", "mldsa65"), "handshake failure"),
        (("X25519MLKEM768", "ecdsa_secp256r1_sha256"), "handshake failure"),
        (("X25519MLKEM768", "mldsa65", False), "certificate required"),
    ]:
        bad = handshake(*args)
        if not bad.returncode or reason not in bad.stderr.decode().lower():
            raise ValueError("unexpected negotiation result")
    probe = "import socket,sys; s=socket.socket();s.settimeout(1);print(s.connect_ex((sys.argv[1],int(sys.argv[2]))))"
    unreachable = []
    for idx, remote in enumerate(ids):
        source = ids[idx - 1]
        for port in (30332, 30333):
            result = docker(
                "exec", hosts[source], "python", "-c", probe, ips[remote], str(port)
            )
            if result == "0":
                raise ValueError("native listener reachable between hosts")
            unreachable.append(
                dict(source=source, remote=remote, port=port, errno=int(result))
            )
    return unreachable


def mesh(opts, work, candidate_stream=None, report_certificate=None, ready=None):
    anchor = json.loads(opts.anchor.read_bytes())
    prior = (
        json.loads(opts.prior_checkpoints.read_bytes())
        if opts.prior_checkpoints
        else []
    )
    generation = anchor
    while "successor" in generation and generation["successor"]["startHeight"] <= 400001 + len(prior):
        generation = generation["successor"]
    threshold = generation["threshold"]
    roster = sorted(generation["publicKeys"])
    if len(set(opts.offline)) != len(opts.offline) or not set(opts.offline) <= set(
        roster
    ):
        raise ValueError("invalid offline set")
    ids = [i for i in roster if i not in opts.offline]
    sdk_links = getattr(opts, "sdk_links", None)
    if not 2 <= len(roster) <= 7 or not 2 <= threshold <= len(ids):
        raise ValueError("requires a multi-validator private roster")
    autonomous = getattr(opts, "autonomous", None)
    paged = getattr(opts, "paged_witness", False)
    if candidate_stream is None and not autonomous:
        candidate_stream = json.loads(opts.candidates.read_bytes())
    candidates = []
    expected_parent = anchor["terminal"]
    for height, checkpoint in enumerate(prior, 400001):
        if checkpoint["certificate"]["slot"] != height:
            raise ValueError("previous checkpoint skipped a height")
        expected_parent = checkpoint["certificate"]["value"]
    if "successor" in anchor and generation["startHeight"] != 400001 + len(prior):
        raise ValueError("verify each predecessor before the successor starts")
    prefix = "silt-ballot-" + secrets.token_hex(4)
    hosts = {i: prefix + "-" + i for i in ids}
    resume = getattr(opts, "resume_grades", False)
    pem = {i: ((work / (i + "-leaf.pem")).read_bytes() + (work / (i + "-leaf.key")).read_bytes()
               if resume else credentials(work, i)) for i in ids}
    configured = {i: work / ("config-" + i) for i in ids}
    state = {i: work / ("state-" + i) for i in ids}
    template = TEMPLATE.read_text()
    for i in ids:
        if resume:
            if ((configured[i] / "anchor.json").read_bytes() != opts.anchor.read_bytes()
                    or not (configured[i] / "witness-id").is_file()
                    or not (work / ("witness-" + i)).is_dir()
                    or not (state[i] / "blocks.sqlite").is_file()):
                raise ValueError("missing or different retained operator credentials")
            continue
        configured[i].mkdir()
        state[i].mkdir()
        shutil.copyfile(opts.anchor, configured[i] / "anchor.json")
        (configured[i] / "seed").write_bytes((opts.seeds / i).read_bytes())
        (configured[i] / "seed").chmod(0o600)
    gateway = docker("image", "inspect", "--format", "{{.Id}}", opts.gateway)
    app = docker("image", "inspect", "--format", "{{.Id}}", opts.app)

    def control(i, path, cmd=None):
        return json.loads(
            docker(
                "exec",
                "-i",
                hosts[i],
                "python",
                "-c",
                CONTROL,
                path,
                input_text=json.dumps(cmd) if cmd is not None else None,
            )
        )

    def status(i):
        return control(i, "status")

    def certificate_for(i, slot):
        info = status(i)
        if info["errors"] or any(e["event"] == "error" for e in info["events"]):
            raise RuntimeError(
                str(info["errors"])
                + str([e for e in info["events"] if e["event"] == "error"])[:1500]
            )
        return next(
            (
                e["certificate"]
                for e in info["events"]
                if e.get("event") == "certificate" and e["height"] == slot
            ),
            None,
        )

    def parallel(fn, inputs):
        with ThreadPoolExecutor(max_workers=len(inputs)) as pool:
            return list(pool.map(fn, inputs))

    def cmd(i, data):
        control(i, "command", data)

    def start(i, c):
        cmd(i, {"op": "start", **c, "collectCertificate": True})

    with ExitStack() as cleanup:
        docker("network", "create", "--internal", prefix)
        cleanup.callback(docker, "network", "rm", prefix)

        def launch(name, *args):
            docker(
                "run",
                "-d",
                "--pull=never",
                "--name",
                name,
                "--cap-drop=ALL",
                "--read-only",
                "--security-opt=no-new-privileges",
                *args,
            )
            cleanup.callback(docker, "rm", "-f", name)
            if getattr(opts, "retain_logs", False):
                from retained_logs import capture_container
                cleanup.callback(capture_container, work, name)

        for k, i in enumerate(ids):
            witness = work / ("witness-" + i)
            if autonomous and not resume:
                witness.mkdir(mode=0o700)
                # Provision the independent witness once. Subsequent boots always
                # receive this pin on the read-only key volume, including disk failover.
                docker("run","--rm","--network","none","--pull=never","--cap-drop=ALL","--read-only",
                       "-v",f"{configured[i]}:/keys:ro","-v",f"{state[i]}:/state","-v",f"{witness}:/witness",
                       "-v",f"{opts.binary.resolve()}:/bin/silt-scp-slots:ro",app,"/bin/silt-scp-slots",
                       "-handoff-config","/keys/anchor.json","-handoff-id",i,"-handoff-seed","/keys/seed",
                       "-handoff-state","/state/signer.json","-handoff-witness-dir","/witness")
                provisioned = json.loads((state[i]/"signer.json").read_bytes())
                if provisioned["height"] != 400000 or len(provisioned["witness"]) != 64:
                    raise ValueError("invalid initial witness")
                (configured[i]/"witness-id").write_text(provisioned["witness"])
            peers = [str(30340 + n) for n in range(len(ids)) if n != k]
            launch(
                hosts[i],
                "--network",
                prefix,
                "-v",
                f"{configured[i]}:/keys:ro",
                "-v",
                f"{state[i]}:/state",
                "-v",
                f"{opts.binary.resolve()}:/bin/silt-scp-slots:ro",
                "-v",
                f"{HERE / 'peer_host.py'}:/host.py:ro",
                *(
                    [
                        "-v",
                        f"{sdk_links[i]}:/ipc:ro",
                        "-v",
                        f"{HERE / 'proposal_relay.py'}:/proposal_relay.py:ro",
                    ]
                    if sdk_links
                    else []
                ),
                *(["-v", f"{witness}:/witness", "-v", f"{HERE / 'operator_service.py'}:/operator_service.py:ro"] if autonomous else []),
                *(["-v",f"{HERE / 'operator_attendance.py'}:/operator_attendance.py:ro"] if paged else []),
                *(["-v", f"{HERE / 'rehearsal_supervisor.py'}:/supervisor.py:ro"] if getattr(opts, "grade_recovery", False) else []),
                app,
                *(["python", "-B", "/supervisor.py"] if getattr(opts, "grade_recovery", False) else []),
                "python",
                "-B",
                "/host.py",
                i,
                *(["--retain-signer-log"] if getattr(opts, "retain_logs", False) else []),
                *(["--paged-witness"] if paged else ["--empty-attendance", opts.empty_attendance] if autonomous else []),
                *(["--sdk-socket", "/ipc/verifier.sock"] if sdk_links else []),
                *[v for p in peers for v in ("--peer-port", p)],
            )
            if paged:
                launch(hosts[i]+"-witness","--network","container:"+hosts[i],
                    "-v",f"{configured[i]}:/keys:ro", "-v",f"{state[i]}:/state", "-v",f"{sdk_links[i]}:/ipc:ro",
                    *[v for file in ("witness_agent.mjs","attendance_witness.mjs","attendance_wire.mjs")
                      for v in ("-v",f"{HERE/file}:/{file}:ro")],
                    *(["-e","ATTENDANCE_INTAKE_MS=10000","-e","ATTENDANCE_CERTIFY_MS=18000"] if getattr(opts,"wallet_cohort",False) else []),
                    "node:24-alpine","node","/witness_agent.mjs")
        ips = {
            i: docker(
                "inspect",
                "--format",
                "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
                hosts[i],
            )
            for i in ids
        }
        for k, i in enumerate(ids):
            for n, j in enumerate(ids):
                if k == n:
                    continue
                edge = work / (i + "-" + j)
                edge.mkdir(exist_ok=resume)
                (edge / "identity.pem").write_bytes(pem[i])
                (edge / "peer-ca.pem").write_bytes(
                    (work / (j + "-ca.pem")).read_bytes()
                )
                cfg = (
                    template.replace("@LISTEN_IP@:30334", f"{ips[i]}:{30400 + n}")
                    .replace("@REMOTE_IP@:30334", f"{ips[j]}:{30400 + k}")
                    .replace("127.0.0.1:30335", f"127.0.0.1:{30340 + n}")
                    .replace("@REMOTE_CERT_NAME@", j)
                )
                (edge / "haproxy.cfg").write_text(cfg)
                launch(
                    hosts[i] + "-to-" + j,
                    "--network",
                    "container:" + hosts[i],
                    "-v",
                    f"{edge}:/link:ro",
                    gateway,
                    "haproxy",
                    "-db",
                    "-f",
                    "/link/haproxy.cfg",
                )
        # Observe below-quorum operation with all egress held. Opening the gateways
        # releases the actual signed nominations the separate signers already emitted.
        def signer_ready(name):
            snapshot = status(name)
            if autonomous:
                # The operator retains its signer checkpoint after the rolling event window advances.
                return bool(snapshot["operator"]["head"])
            return any(e["event"] == "ready" for e in snapshot["events"])

        for i in ids:
            wait(lambda: signer_ready(i), f"{i} ready", 60)
        if autonomous:
            result = autonomous(ids, hosts, state, status)
            result["directListenerChecks"] = check_transport(ids, hosts, ips)
            result["transport"] = "TLSv1.3 / ML-DSA-65 / X25519MLKEM768"
            return result
        for checkpoint in prior:
            height = checkpoint["certificate"]["slot"]
            parallel(lambda i: cmd(i, dict(op="observe", **checkpoint)), ids)
            for i in ids:
                wait(
                    lambda: any(
                        e["event"] == "observed" and e["height"] == height
                        for e in status(i)["events"]
                    ),
                    f"{i} verified checkpoint {height}",
                )
        certs = []
        if ready is not None:
            ready()
        for slot, c in enumerate(candidate_stream, 400001 + len(prior)):
            if (
                c["height"] != slot
                or c["parent"] != expected_parent
                or len(bytes.fromhex(c["value"])) != 32
            ):
                raise ValueError(
                    "candidate does not extend terminal or previous candidate"
                )
            expected_parent = c["value"]
            candidates.append({k: v for k, v in c.items() if k != "block"})
            parallel(lambda i: control(i, "hold", {}), ids)
            slot = c["height"]
            if sdk_links:
                origin = ids[len(certs) % len(ids)]
                control(origin, "proposal", c)
                parallel(
                    lambda i: wait(
                        lambda: any(
                            e["event"] == "started" and e["height"] == slot
                            for e in status(i)["events"]
                        ),
                        f"{i} executed relayed proposal",
                    ),
                    ids,
                )
            else:
                parallel(lambda i: start(i, c), ids)
            if not certs:
                started = time.monotonic()
                time.sleep(0.65)
                isolated = dict(zip(ids, parallel(status, ids)))
                isolation = {}
                for name, node in isolated.items():
                    phases = Counter(
                        event["phase"] for event in node["events"] if "phase" in event
                    )
                    if (
                        not any(e.get("event") == "started" for e in node["events"])
                        or phases["externalize"]
                        or node["received"]
                        or node["sent"]
                        or node["errors"]
                    ):
                        raise ValueError("isolation failed on " + name)
                    isolation[name] = dict(phases)
                if not any(p.get("nominate", 0) for p in isolation.values()):
                    raise ValueError("no live nominations during the isolated interval")
                isolation_ms = int((time.monotonic() - started) * 1000)
            parallel(lambda i: control(i, "enable", {}), ids)
            local_certificates = parallel(
                lambda i: wait(
                    lambda: certificate_for(i, slot), f"{i} quorum certificate"
                ),
                ids,
            )
            if any(
                cert["slot"] != slot
                or cert["value"] != c["value"]
                or len(cert["envelopes"]) != threshold
                for cert in local_certificates
            ):
                raise ValueError("signers reported inconsistent certificates")
            cert = local_certificates[0]
            for i in ids:
                wait(
                    lambda: any(
                        e["event"] == "advanced" and e.get("height") == slot
                        for e in status(i)["events"]
                    ),
                    f"{i} advanced",
                )
            certs.append(cert)
            if report_certificate is not None:
                report_certificate(cert)
        if not certs:
            raise ValueError("empty candidate stream")
        summaries = {}
        for i in ids:
            view = status(i)
            phases = view["phaseCounts"]
            if not view["received"] or not view["sent"] or view["errors"]:
                raise ValueError(f"missing votes on {i}")
            counts = view["approvedProposals"]
            if sdk_links and (
                sum(counts.values()) != len(certs)
                or counts.get("local", 0)
                != sum(ids[k % len(ids)] == i for k in range(len(certs)))
            ):
                raise ValueError(
                    "local SDK validation or authenticated proposal delivery missing"
                )
            summaries[i] = dict(
                phases=phases,
                received=view["received"],
                sent=view["sent"],
                approvedProposals=counts,
            )
        unreachable = check_transport(ids,hosts,ips)
    return dict(
        anchor=anchor,
        offline=opts.offline,
        threshold=threshold,
        previousCheckpoints=prior,
        hosts=summaries,
        candidates=candidates,
        certificates=certs,
        isolatedSignersStalled=True,
        certificatesAssembledIndependently=ids,
        isolationPhaseCounts=isolation,
        isolationObservationMs=isolation_ms,
        directListenerChecks=unreachable,
        tls="TLS 1.3 / ML-DSA-65 / X25519MLKEM768",
        refusals=[
            "classical exchange",
            "classical signature",
            "missing client certificate",
            "direct native ballot port",
        ],
        gateway=gateway,
        app=app,
        binarySha256=hashlib.sha256(opts.binary.read_bytes()).hexdigest(),
        topology="one signer and seed per Linux network namespace on a single internal Docker bridge",
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "anchor", "seeds", "candidates", "output"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument("--prior-checkpoints", type=Path)
    p.add_argument("--offline", nargs="*", default=[])
    p.add_argument("--gateway", default="silt-test:transport")
    p.add_argument("--app", default="python:3.12-slim-bookworm")
    opts = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-ballot-mesh-") as work:
        result = mesh(opts, Path(work))
    opts.output.write_text(json.dumps(result, indent=2) + "\n")
