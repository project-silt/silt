"""Run the protected grading step against the lifecycle's existing Silt participants."""
import hashlib
import json
from pathlib import Path
import secrets
import ssl
import tempfile

from sdk_wallet import local, PQ_SPEC_NAMES, require, supports_runtime
from silt_work import DelegatedGrading, WorkChannel, enrolled_worker_endpoint, worker_endpoint_pin
from subnet_work_link import exchange


def _certificate_digest(path):
    der = ssl.PEM_cert_to_DER_cert(path.read_text(encoding="ascii"))
    return hashlib.sha256(der).hexdigest()


def _enroll_transport(link, *, directory, scope, keys, roster, block, delegation=None):
    # Each side has a dedicated test CA. Bind the actual CA installed on the
    # counterparty and the DNS name to this finalized directory and these UIDs.
    enrollment = {
        "purpose": "Silt worker TLS enrollment v1",
        "genesis": scope["genesis"], "netuid": scope["netuid"], "block": block,
        "miner": {"uid": roster["miner"]["uid"], "account": scope["miner"], "name": "miner.test",
                  "caSha256": _certificate_digest(link / "grader/peer-ca.pem")},
        "grader": {"uid": roster["grader"]["uid"], "account": scope["validator"], "name": "grader.test",
                   "caSha256": _certificate_digest(link / "miner/peer-ca.pem")},
    }
    if delegation:
        del enrollment["grader"]["uid"]
        enrollment["gradingGrant"] = delegation
    statement = json.dumps(enrollment, sort_keys=True, separators=(",", ":")).encode()
    grader = WorkChannel(directory / "enroll-grader.sqlite", **scope)
    miner = WorkChannel(directory / "enroll-miner.sqlite", **scope)
    request = grader.issue(keys["grader"], statement)
    miner.accept_job(request, statement)
    response = miner.answer(keys["miner"], request, statement, statement)
    require(grader.accept_answer(response, statement) == scope["miner"], "miner enrollment was not acknowledged")
    return {"statement": enrollment, "request": request, "acknowledgement": response}


def protected_grade(chain, home, asset, grader_key, miner_key, *, publish_axon, grantor=None, mechanism=0,
                    worker_rpc=None, after_grade=None):
    """Return a row only after authenticating live work from the enrolled miner."""
    keys = {"grader": Path(grader_key), "miner": Path(miner_key)}
    roles = {role: local(chain.wallet, "address", key)["account"] for role, key in keys.items()}
    require(roles["miner"] != roles["grader"], "the miner and grader must use different work keys")
    height, block = chain.head()
    ref = {"asset": list(asset)}
    version = chain.call("state_getRuntimeVersion", block)
    require(version.get("specName") in PQ_SPEC_NAMES and supports_runtime(version, 32),
            "protected work requires the Silt quantum-account runtime")
    netuid = chain.query({"Netuid": ref}, block)
    authority = grantor or roles["grader"]
    def authorized(at):
        directory = chain.query({"Neurons": ref}, at)
        by_hotkey = {bytes(row["hotkey"]).hex(): row for row in directory}
        require(authority in by_hotkey and roles["miner"] in by_hotkey, "work identity absent from the finalized roster")
        validator = by_hotkey[authority]
        lane = chain.query({"MechanismEpoch": {**ref, "mechanism": mechanism}}, at)
        require(lane and lane["members"][validator["uid"]]["permitted"], "validator lacks the finalized lane permit")
        if grantor:
            delegate = chain.query({"MechWeightDelegate": {**ref, "mechanism": mechanism,
                                                           "hotkey": list(bytes.fromhex(grantor))}}, at)
            require(delegate == list(bytes.fromhex(roles["grader"])), "grader lacks the finalized lane grant")
        return {"grader": validator, "miner": by_hotkey[roles["miner"]]}
    roster = authorized(block)
    grader_uid, miner_uid = roster["grader"]["uid"], roster["miner"]["uid"]
    delegation = {"grantorHotkey": grantor, "grantorUid": grader_uid, "mechanism": mechanism,
                  "delegateHotkey": roles["grader"]} if grantor else None
    settings = dict(asset=list(asset), grantor=grantor, mechanism=mechanism, grantor_uid=grader_uid,
                    miner_uid=miner_uid) if grantor else None

    scope = dict(genesis=chain.genesis, netuid=netuid, validator=roles["grader"], miner=roles["miner"],
                 wallet=chain.wallet)
    with tempfile.TemporaryDirectory(prefix="silt-worker-", dir=home) as tmp:
        private = Path(tmp)
        grader_db = private / "grader.sqlite"
        authority_options = {"delegation": DelegatedGrading(chain, **settings)} if grantor else {}
        grader = WorkChannel(grader_db, **scope, **authority_options)
        left, right = (secrets.randbelow(100_000) for _ in range(2))
        task = f"add {left} and {right}".encode("ascii")
        packet = grader.issue(keys["grader"], task, lifetime=600)
        # A legitimate signature from the miner cannot authorize a grader's request.
        reversed_roles = {**scope, "validator": roles["miner"], "miner": roles["grader"]}
        other = WorkChannel(private / "other.sqlite", **reversed_roles)
        wrong_request = other.issue(keys["miner"], task, lifetime=600)
        trust = {}
        def current_endpoint(at):
            view = chain.query({"Serving": {"asset": list(asset), "hotkey": list(bytes.fromhex(roles["miner"]))}}, at)
            return enrolled_worker_endpoint(view, **trust), view

        def enroll(link, host, port):
            ca_der = ssl.PEM_cert_to_DER_cert((link / "grader/peer-ca.pem").read_text())
            trust.update(genesis=chain.genesis, netuid=netuid, miner=roles["miner"], uid=miner_uid,
                         tls_name="miner.test", ca_der=ca_der)
            pin = worker_endpoint_pin(host=host, port=port, **trust)
            published = publish_axon(host, port, pin.hex())
            published_endpoint, _ = current_endpoint(published)
            _, latest = chain.head()
            endpoint, view = current_endpoint(latest)
            require(published_endpoint == endpoint, "worker directory changed before dialing")
            require(endpoint == (host, port), "finalized directory differs from published miner address")
            # A stale pin retained after an address change and an unrelated CA must both fail.
            _, axon = view["axon"]
            changed = {**view, "axon": [view["axon"][0], {**axon, "port": port + 1}]}
            wrong_ca = ssl.PEM_cert_to_DER_cert((link / "miner/peer-ca.pem").read_text())
            for candidate, anchors in ((changed, trust), (view, {**trust, "ca_der": wrong_ca})):
                try:
                    enrolled_worker_endpoint(candidate, **anchors)
                except ValueError as error:
                    require("commitment" in str(error), "unexpected worker identity control failure")
                else:
                    raise ValueError("stale endpoint or wrong worker CA passed verification")
            authorized(latest)
            record = _enroll_transport(link, directory=private, scope=scope, keys=keys, roster=roster,
                                       block=published, delegation=delegation)
            trust_endpoint["enrolled"] = endpoint
            return {**record, "endpoint": list(endpoint), "publishedAt": published, "pinHex": pin.hex(),
                    "staleEndpointAndWrongCaRejected": True}
        def checked(answer, result):
            require(result == str(left + right).encode("ascii"), "worker failed its assigned arithmetic task")
            require(grader.accept_answer(answer, result) == roles["miner"], "answer is from a different miner")

        completion, trust_endpoint = {}, {}
        def verify_before_grade():
            snapshot = chain.head()
            current = authorized(snapshot[1])
            require(current["grader"]["uid"] == grader_uid and current["miner"]["uid"] == miner_uid,
                    "work roster changed before returning the grade")
            endpoint, _ = current_endpoint(snapshot[1])
            require(endpoint == trust_endpoint["enrolled"], "miner endpoint rotated during the job")
            return snapshot

        def revoke_and_retry(reply):
            checked(reply["packet"], reply["result"].encode("ascii"))
            queued = grader.issue(keys["grader"], task, lifetime=600)
            completion["head"] = verify_before_grade()
            after_grade([[miner_uid, 65535]])
            return queued

        answer, result, tls = exchange(private, chain.genesis, netuid, roles, keys, packet, task,
                                        on_enroll=enroll, wrong_request=wrong_request, delegation=settings,
                                        worker_rpc=worker_rpc, after_answer=revoke_and_retry if after_grade else None)
        if not after_grade:
            checked(answer, result)
        try:
            WorkChannel(grader_db, **scope, **authority_options).accept_answer(answer, result)
        except ValueError as error:
            expected = "no current finalized grant" if after_grade else "no outstanding request"
            require(expected in str(error), "unexpected result replay rejection")
        else:
            raise ValueError("validator processed the same answer twice")
        # A UID can be reassigned while the off-chain job is in flight.
        # Check the current finalized target before handing its UID to the signer.
        end_height, end_block = completion["head"] if after_grade else verify_before_grade()
        return dict(genesis=chain.genesis, netuid=netuid, finalizedRoster={"height": height, "block": block},
                    checkedBeforeGrade={"height": end_height, "block": end_block},
                    graderUid=grader_uid, minerUid=miner_uid, workAccounts=roles, transport=tls,
                    task=task.decode(), result=result.decode(), request=packet, response=answer,
                    weights=[[miner_uid, 65535]],
                    **({"staleGrantAnswerRejectedByGrader": True} if after_grade else {"replayRejectedAfterReopen": True}),
                    **({"gradingGrant": delegation} if delegation else {}))
