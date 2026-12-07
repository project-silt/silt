"""Use two delegated graders on an official disposable Bittensor runtime.

The workers use Silt's enrolled ML-DSA job protocol over mutually authenticated
hybrid TLS. The upstream account keys, extrinsics, permits and payouts are those
of the unmodified reference. All CLI and SDK RPC paths are loopback-only.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import struct
import subprocess
import sys
import tempfile
import time
from urllib.request import Request, urlopen

from bittensor import Subtensor
from bittensor.settings import GLOBAL_MAX_SUBNET_COUNT
from bittensor.sp_core import Keypair
from bittensor.wallet import Wallet

from bittensor_payout import account, first_increase, position
from bittensor_reference import IMAGE, official_node, wait_until

LOCALNET = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(LOCALNET))
sys.path.insert(0, str(LOCALNET.parent / "clients"))
from sdk_wallet import local
from silt_work import WorkChannel
from subnet_work_link import exchange

SPEC = 499
CODE = "0x106878bb6238a8e03ca5fd0394b03d768518486dad8ea3f59361b491fa18b649"


class Reference:
    def __init__(self, port, home, cli):
        self.home, self.cli = home, cli
        endpoint = f"ws://127.0.0.1:{port}"
        self.http = f"http://127.0.0.1:{port}"
        self.base = ["--network", endpoint, "--fallback-endpoints", "none",
                     "--archive-endpoints", "none", "--wallet-path", str(home / "wallets")]
        def initialized():
            try:
                return self.height()
            except (OSError, ValueError, TypeError, KeyError):
                return 0
        wait_until(initialized, lambda n: n > 20, "local chain initialization")
        self.st = Subtensor(endpoint, fallback_endpoints=[])
        self.genesis = self.rpc("chain_getBlockHash", 0)
        version = self.rpc("state_getRuntimeVersion")["specVersion"]
        code = self.rpc("state_getStorageHash", "0x3a636f6465", self.rpc("chain_getFinalizedHead"))
        assert version == SPEC and code == CODE and self.rpc("system_chainType") == "Local", (version, code)
        self.keys = {}
        for name, cold, hot in (("owner", "Alice", "Charlie"), ("miner", "Bob", "PqMiner"),
                                ("validator", "Dave", "PqValidator"), ("first", "Alice//PqA", "PqGraderA"),
                                ("second", "Alice//PqB", "PqGraderB")):
            wallet = Wallet(name, path=str(home / "wallets"))
            ck, hk = (Keypair.create_from_uri("//" + uri) for uri in (cold, hot))
            if not wallet.coldkey_file.exists_on_device():
                wallet.coldkey_file.set_keypair(ck, encrypt=False)
                wallet._set_coldkeypub(ck, False)
                wallet.hotkey_file.set_keypair(hk, encrypt=False)
                wallet._set_hotkeypub(hk, False)
            self.keys[name] = (ck, hk)
        self.checkpoint = home / "checkpoints.json"
        self.report = json.loads(self.checkpoint.read_text()) if self.checkpoint.exists() else dict(
            image=IMAGE, genesis=self.genesis, spec=version, runtimeCodeHash=code,
            cli=subprocess.check_output([cli, "--version"], text=True).strip(),
            accounts={k: {"cold": c.ss58_address, "hot": h.ss58_address} for k, (c, h) in self.keys.items()},
            operations={})
        assert self.report["genesis"] == self.genesis

    def rpc(self, method, *params):
        request = Request(self.http, data=json.dumps(dict(id=1, jsonrpc="2.0", method=method, params=params)).encode(),
                          headers={"Content-Type": "application/json"})
        with urlopen(request, timeout=8) as response:
            data = json.load(response)
            if "error" in data:
                raise RuntimeError((method, data["error"]))
            return data["result"]

    def height(self):
        head = self.rpc("chain_getFinalizedHead")
        return int(self.rpc("chain_getHeader", head)["number"], 16)

    def once(self, label, fn):
        if label not in self.report["operations"]:
            self.report["operations"][label] = fn()
            self.checkpoint.write_text(json.dumps(self.report, indent=2) + "\n")
            print(label, flush=True)
        return self.report["operations"][label]

    def command(self, who, *args, ok=True, sign=True):
        cmd = [self.cli, *map(str, args), *self.base, "--wallet", who, "--json"]
        if sign:
            cmd.append("--yes")
        env = {k: v for k, v in os.environ.items() if not k.startswith("BT_")}
        shielded = args[:2] in {
            ("subnet", "register"), ("subnets", "register"), ("s", "register"),
            ("tx", "burned-register"), ("tx", "burned_register"), ("stake", "add"),
        }
        for attempt in range(10 if shielded else 1):
            if shielded:
                deadline = time.monotonic() + 6
                while time.monotonic() < deadline and int(self.rpc("chain_getHeader")["number"],16) - self.height() > 3:
                    time.sleep(.08)
            result = subprocess.run(cmd, capture_output=True, text=True, timeout=120, env=env)
            try:
                data = json.loads(result.stdout or result.stderr)
            except ValueError as err:
                raise RuntimeError((who, args, result.stderr[-600:])) from err
            error = data.get("error") or {}
            transient = isinstance(error, dict) and error.get("name") in ("BadProof", "AncientBirthBlock")
            if not (shielded and attempt < 9 and result.returncode and transient):
                break
        if ok is not None and (result.returncode == 0) != ok:
            raise RuntimeError((who, args, data))
        return data

    def read(self, field, *params, at=None):
        return self.st.query(("SubtensorModule", field), list(params), block=at)

    def hot(self, who):
        return self.keys[who][1].ss58_address

    def raw(self, who, name, values, *, sudo=False, hot=True, ok=True):
        return self.command(who, "call", name, "--args", json.dumps(values), "--signer", "hotkey" if hot else "coldkey",
                            *(["--sudo"] if sudo else []), ok=ok)

    def config(self, label, method, **params):
        return self.once(label, lambda: self.raw("owner", "AdminUtils." + method, params, sudo=True, hot=False))

    def on_chain(self, tx):
        h = int(tx["extrinsic_id"].split("-")[0])
        wait_until(self.height, lambda tip: tip >= h, "finality of " + tx["extrinsic_id"])
        assert self.rpc("chain_getBlockHash", h) == tx["block_hash"], tx
        return h

    def net(self, name, *args, **kwargs):
        return self.command(name, *args, "--netuid", self.n, **kwargs)

    def delegate(self, lane, at):
        return self.st.at(at).read("mech_weight_delegate", netuid=self.n, mechid=lane,
                                   hotkey_ss58=self.hot("validator"))

    def row(self, lane, at):
        return [list(pair) for pair in self.read("Weights", self.n + GLOBAL_MAX_SUBNET_COUNT * lane, 2, at=at)]

    def sign_grant(self, name, lane, who):
        def change():
            tx = self.net("validator", "weights", "delegate",
                          *(["set", "--delegate", self.hot(who)] if who else ["revoke"]), "--mechid", lane)
            at = self.on_chain(tx)
            assert self.delegate(lane, at) == (self.hot(who) if who else None)
            before = self.delegate(lane, at - 1)
            read = self.net("owner", "weights", "delegate", "show",
                            "--mechid", lane, "--hotkey", self.hot("validator"), sign=False)
            assert read["delegate"] == (self.hot(who) if who else None), read
            return dict(transaction=tx, read=read, height=at, before=before, after=self.delegate(lane, at),
                        block=tx["block_hash"])
        return self.once(name, change)

    def ensure_uid(self, who, expected):
        receipts = []
        for _ in range(5):
            height = self.height()
            uid = self.read("Uids", self.n, self.hot(who), at=height)
            if uid is not None:
                assert uid == expected
                return dict(inclusions=receipts, confirmedAt=height, uid=uid)
            tx = self.net(who, "subnet", "register", ok=None)
            if "success" not in tx:
                receipts.append(tx)
                at = self.height()
            elif not tx["success"]:
                if tx.get("error", {}).get("name") != "Invalid":
                    raise RuntimeError((who, tx))
                receipts.append(tx)
                at = self.height()
            else:
                at = self.on_chain(tx)
                receipts.append(tx)
            deadline = time.monotonic() + 100
            while time.monotonic() < deadline:
                height = self.height()
                uid = self.read("Uids", self.n, self.hot(who), at=height)
                if uid is not None:
                    assert uid == expected
                    return dict(inclusions=receipts, confirmedAt=height, uid=uid)
                if height >= at + 32:
                    break
                time.sleep(0.5)
            assert not tx.get("success") or tx.get("data", {}).get("shielded"), tx
        raise RuntimeError(f"{who} missing from finalized roster")

    def setup(self):
        self.n = self.once("create", lambda: self.command("owner", "subnet", "create"))["data"]["netuid"]
        self.report["netuid"] = self.n
        self.config("freeze", "sudo_set_admin_freeze_window", window=0)
        self.config("publicGrades", "sudo_set_commit_reveal_weights_enabled", netuid=self.n, enabled=False)
        self.config("noRateLimit", "sudo_set_weights_set_rate_limit", netuid=self.n, weights_set_rate_limit=0)
        self.config("maxLanes", "sudo_set_max_mechanism_count", max_mechanism_count=2)
        self.config("capacity", "sudo_set_max_allowed_uids", netuid=self.n, max_allowed_uids=128)
        self.config("twoLanes", "sudo_set_mechanism_count", netuid=self.n, mechanism_count=2)
        self.config("split", "sudo_set_mechanism_emission_split", netuid=self.n, maybe_split=[32768,32767])
        for who, uid in (("miner", 1), ("validator", 2)):
            self.once("fundRegistration-" + who, lambda: self.command("owner", "wallet", "transfer", "--dest",
                      self.keys[who][0].ss58_address, "--amount", "100"))
            self.once(who + "Enrolled", lambda: self.ensure_uid(who, uid))
        self.once("start", lambda: self.net("owner", "sudo", "start"))
        for who in ("validator", "first", "second"):
            self.once("fund-" + who, lambda: self.command("owner", "wallet", "transfer", "--dest", self.hot(who), "--amount", "2"))
        def stake():
            cold = self.keys["validator"][0].ss58_address
            def amount():
                return position(self.rpc, self.n, self.hot("validator"), cold, self.rpc("chain_getFinalizedHead"))
            before = amount()
            if before:
                return dict(confirmedAlphaAtomic=before, confirmedAt=self.height())
            tx = self.net("validator", "stake", "add", "--hotkey", self.hot("validator"),
                          "--amount-tao", "1", "--no-mev-shield")
            observed = wait_until(amount, bool, "finalized validator deposit")
            return dict(transaction=tx, confirmedAlphaAtomic=observed, confirmedAt=self.height())
        self.once("stake", stake)
        def ready():
            h = self.height()
            return h if self.read("ValidatorPermit", self.n, at=h)[2] else None
        def permit():
            at = wait_until(ready, bool, "ordinary validator permit", 300)
            assert self.read("Uids", self.n, self.hot("first"), at=at) is None
            assert self.read("Uids", self.n, self.hot("second"), at=at) is None
            return at
        self.once("validatorPermitAt", permit)


def protected_work(ctx, grader, lane, wallet):
    """Bind disposable PQ work identities to the finalized reference hotkeys."""
    keys = {}
    for role, who in (("grader", grader), ("miner", "miner")):
        key = ctx.home / f"{who}.pq.key"
        if not key.exists():
            local(wallet, "keygen", key)
        keys[role] = key
    roles = {who: local(wallet, "address", key)["account"] for who, key in keys.items()}
    left, right = (secrets.randbelow(100000) for _ in range(2))
    task = f"add {left} and {right}".encode()
    def authority():
        h = ctx.height()
        assert ctx.delegate(lane, h) == ctx.hot(grader)
        assert ctx.read("Uids", ctx.n, ctx.hot("miner"), at=h) == 1
        assert ctx.read("Uids", ctx.n, ctx.hot("validator"), at=h) == 2
        assert ctx.read("ValidatorPermit", ctx.n, at=h)[2]
        return {"height": h, "block": ctx.rpc("chain_getBlockHash", h)}
    start = authority()
    scope = dict(genesis=ctx.genesis, netuid=ctx.n, validator=roles["grader"], miner=roles["miner"], wallet=wallet)
    with tempfile.TemporaryDirectory(prefix="pq-workers-", dir=ctx.home) as workdir:
        home = Path(workdir)
        channel = WorkChannel(home / "grader.sqlite", **scope)
        request = channel.issue(keys["grader"], task, lifetime=600)
        def enroll(link, address, port):
            import ssl
            def digest(path):
                return hashlib.sha256(ssl.PEM_cert_to_DER_cert(path.read_text())).hexdigest()
            binding = dict(domain="bittensor-localnet-pq-worker-enrollment/v1", genesis=ctx.genesis,
                           netuid=ctx.n, lane=lane, grantor=ctx.hot("validator"), finalized=start,
                           minerUid=1, grantorUid=2, upstreamMiner=ctx.hot("miner"), upstreamGrader=ctx.hot(grader),
                           workIdentities=roles, request=request["message"], minerTlsName="miner.test", graderTlsName="grader.test",
                           minerCaSha256=digest(link/"grader/peer-ca.pem"), graderCaSha256=digest(link/"miner/peer-ca.pem"))
            statement = json.dumps(binding, separators=(",", ":"), sort_keys=True).encode()
            sigs = {}
            for role, who in (("miner", "miner"), ("grader", grader)):
                key = ctx.keys[who][1]
                sig = key.sign(statement)
                assert key.verify(statement, sig)
                sigs[role] = sig.hex()
            return dict(statement=binding, upstreamSignatures=sigs, endpoint=[address, port])
        reversed_roles = {**scope, "validator": roles["miner"], "miner": roles["grader"]}
        other = WorkChannel(home / "other.sqlite", **reversed_roles)
        wrong = other.issue(keys["miner"], task, lifetime=600)
        reply, result, tls = exchange(home, ctx.genesis, ctx.n, roles, keys, request, task,
                                      on_enroll=enroll, wrong_request=wrong)
        assert channel.accept_answer(reply, result) == roles["miner"]
        assert result == str(left + right).encode()
        return dict(finalizedGrant=start, grantBeforeScore=authority(), grader=grader, lane=lane,
                    workIdentities=roles, task=task.decode(), result=result.decode(), request=request,
                    answer=reply, transport=tls, weights=[[1, 65535]])


def role_balances(ctx, at):
    block = ctx.rpc("chain_getBlockHash", at)
    values = {who: position(ctx.rpc, ctx.n, ctx.hot(who), ctx.keys[who][0].ss58_address, block)
              for who in ("owner", "miner", "validator", "first", "second")}
    return dict(height=at, block=block, stake=values, rows=[ctx.row(i, at) for i in range(2)],
                epoch=ctx.read("SubnetEpochIndex", ctx.n, at=at),
                incentives=[ctx.read("Incentive", ctx.n + GLOBAL_MAX_SUBNET_COUNT*i, at=at) for i in range(2)],
                dividends=ctx.read("Dividends", ctx.n, at=at))


def wait_reward(ctx, after, require_first):
    def change():
        h = ctx.height()
        if h <= after:
            return None
        return first_increase(ctx.rpc, ctx.n, ctx.hot("miner"), ctx.keys["miner"][0].ss58_address, after, h)
    result = wait_until(change, bool, "delegated miner reward", 180)
    h = result["after"]["height"]
    before, paid = role_balances(ctx, h-1), role_balances(ctx, h)
    deltas = {k: paid["stake"][k] - v for k, v in before["stake"].items()}
    assert deltas["miner"] > 0 and deltas["first"] == deltas["second"] == 0 and paid["rows"][0] == [[1, 65535]]
    assert paid["epoch"] > before["epoch"]
    if require_first:
        assert before["stake"]["miner"] == 0
    return dict(before=before, after=paid, creditedAlphaAtomic=deltas)


def fee_proof(ctx, who, at):
    def balance(k, h):
        record = ctx.st.query(("System", "Account"), [ctx.hot(k)], block=h)
        return dict(nonce=record["nonce"], free=record["data"]["free"])
    before, after = balance(who, at-1), balance(who, at)
    assert after["nonce"] == before["nonce"] + 1
    assert before["free"] > after["free"]
    return dict(signer=ctx.hot(who), before=before, after=after, feeRao=before["free"]-after["free"])


def denied(ctx, label, who, lane):
    def attempt():
        tx = ctx.raw(who, "SubtensorModule.set_mechanism_weights_for",
                     dict(netuid=ctx.n, mecid=lane, hotkey=ctx.hot("validator"), dests=[0],
                          weights=[65535], version_key=0), ok=False)
        assert not tx["success"] and tx["error"]["name"] == "NotMechWeightDelegate", tx
        at = ctx.on_chain(tx)
        before, after = ctx.row(lane, at-1), ctx.row(lane, at)
        assert before == after
        return dict(transaction=tx, rowBefore=before, rowAfter=after, delegate=ctx.delegate(lane, at),
                    fee=fee_proof(ctx, who, at), height=at)
    return ctx.once(label, attempt)


def hidden_commit(ctx, who, lane, grade):
    salt = list(struct.unpack("<16H", secrets.token_bytes(32)))
    idx = ctx.n + lane * GLOBAL_MAX_SUBNET_COUNT
    def vec(numbers):
        assert len(numbers) < 64
        return bytes([len(numbers) << 2]) + b"".join(v.to_bytes(2, "little") for v in numbers)
    uid, value = grade["weights"][0]
    wire = account(ctx.hot("validator")) + idx.to_bytes(2, "little") + vec([uid]) + vec([value]) + vec(salt) + bytes(8)
    digest = "0x" + hashlib.blake2b(wire, digest_size=32).hexdigest()
    tx = ctx.raw(who, "SubtensorModule.commit_mechanism_weights_for",
                 dict(netuid=ctx.n, mecid=lane, hotkey=ctx.hot("validator"), commit_hash=digest))
    at = ctx.on_chain(tx)
    entries = ctx.read("WeightCommits", idx, ctx.hot("validator"), at=at)
    match, = (row for row in entries if row[0] == digest)
    assert at == match[2] and ctx.row(lane, at-1) == ctx.row(lane, at)
    return dict(transaction=tx, row=grade["weights"], salt=salt, commitHash=digest, commitEpoch=match[1], lane=lane,
                fee=fee_proof(ctx, who, at))


def reveal(ctx, who, pending):
    lane = pending["lane"]
    target = pending["commitEpoch"] + ctx.read("RevealPeriodEpochs", ctx.n)
    wait_until(lambda: ctx.read("SubnetEpochIndex", ctx.n), lambda epoch: epoch >= target, "hidden reveal window", 300)
    tx = ctx.net(who, "weights", "reveal", "--for-hotkey", ctx.hot("validator"), "--mechid", lane,
                 "--uids", "1", "--weights", "65535", "--salt", ",".join(map(str, pending["salt"])))
    at = ctx.on_chain(tx)
    assert ctx.row(lane, at) == pending["row"]
    commits = ctx.read("WeightCommits", ctx.n + GLOBAL_MAX_SUBNET_COUNT * lane, ctx.hot("validator"), at=at)
    assert pending["commitHash"] not in [c[0] for c in commits or []]
    return dict(transaction=tx, before=ctx.row(lane, at-1), effectiveRow=ctx.row(lane, at),
                fee=fee_proof(ctx, who, at), height=at)


def run(ctx, wallet):
    ctx.setup()
    ctx.sign_grant("grantPrimary", 0, "first")
    ctx.sign_grant("grantSecondary", 1, "second")
    denied(ctx, "wrongLane", "first", 1)
    a = ctx.once("primaryWork", lambda: protected_work(ctx, "first", 0, wallet))
    b = ctx.once("secondaryWork", lambda: protected_work(ctx, "second", 1, wallet))
    def public_grade():
        uid, weight = a["weights"][0]
        if ctx.row(0, ctx.height()):
            # Recover a completed grade if interrupted after dispatch but before saving its receipt.
            h = ctx.read("LastUpdate", ctx.n, at=ctx.height())[2]
            events = ctx.st.query(("System", "Events"), [], block=h)
            index, = (e["extrinsic_idx"] for e in events if e["event_id"] == "WeightsSet"
                      and list(e["attributes"]) == [ctx.n, 2])
            grade_events = [e["event"] for e in events if e["extrinsic_idx"] == index]
            assert any(e["event_id"] == "TransactionFeePaid" and e["attributes"]["who"] == ctx.hot("first")
                       for e in grade_events)
            assert any(e["event_id"] == "ExtrinsicSuccess" for e in grade_events)
            block = ctx.rpc("chain_getBlockHash", h)
            signed = ctx.rpc("chain_getBlock", block)["block"]["extrinsics"][index]
            tx = dict(extrinsic_id=f"{h}-{index:04d}", block_hash=block, recoveredFinalizedEvents=grade_events,
                      extrinsicHash="0x"+hashlib.blake2b(bytes.fromhex(signed[2:]), digest_size=32).hexdigest())
        else:
            tx = ctx.net("first", "weights", "set", "--mechid", 0, "--for-hotkey", ctx.hot("validator"),
                         "--uids", uid, "--weights", weight)
            h = ctx.on_chain(tx)
        assert ctx.row(0, h-1) == [] and ctx.row(0, h) == a["weights"]
        assert ctx.row(1, h) == []
        return dict(transaction=tx, before=role_balances(ctx, h-1), after=role_balances(ctx, h),
                    height=h, fee=fee_proof(ctx, "first", h))
    public = ctx.once("publicGrade", public_grade)
    ctx.once("firstMinerReward", lambda: wait_reward(ctx, public["height"] - 1, True))
    ctx.config("privateWindowTempo", "sudo_set_tempo", netuid=ctx.n, tempo=100)
    ctx.config("revealDelay", "sudo_set_commit_reveal_weights_interval", netuid=ctx.n, interval=1)
    ctx.config("privateGrades", "sudo_set_commit_reveal_weights_enabled", netuid=ctx.n, enabled=True)
    ca = ctx.once("primaryCommit", lambda: hidden_commit(ctx, "first", 0, a))
    cb = ctx.once("secondaryCommit", lambda: hidden_commit(ctx, "second", 1, b))
    replaced = ctx.sign_grant("replacePrimary", 0, "second")
    assert replaced["before"] == ctx.hot("first")
    # A rejected delegated commit exercises the active private policy; the public
    # call alone would instead be rejected because private grades are required.
    def cannot_commit(who, lane):
        tx = ctx.raw(who, "SubtensorModule.commit_mechanism_weights_for",
                     dict(netuid=ctx.n, mecid=lane, hotkey=ctx.hot("validator"), commit_hash="0x"+"31"*32), ok=False)
        assert tx["error"]["name"] == "NotMechWeightDelegate", tx
        at = ctx.on_chain(tx)
        idx = ctx.n + GLOBAL_MAX_SUBNET_COUNT * lane
        assert ctx.read("WeightCommits", idx, ctx.hot("validator"), at=at-1) == ctx.read("WeightCommits", idx, ctx.hot("validator"), at=at)
        return dict(transaction=tx, height=at, fee=fee_proof(ctx, who, at))
    ctx.once("replacedDelegateDenied", lambda: cannot_commit("first", 0))
    r0 = ctx.once("primaryRevealByReplacement", lambda: reveal(ctx, "second", ca))
    r1 = ctx.once("secondaryReveal", lambda: reveal(ctx, "second", cb))
    for lane in (0,1):
        result = ctx.sign_grant("revokeLane"+str(lane), lane, None)
        assert result["before"] == ctx.hot("second")
        ctx.once("revokedDeniedLane"+str(lane), lambda: cannot_commit("second", lane))
    lower = max(r0["height"], r1["height"], *(ctx.report["operations"]["revokedDeniedLane"+str(i)]["height"] for i in (0,1)))
    final = ctx.once("settlementAfterRevocation", lambda: wait_reward(ctx, lower, False))
    assert final["after"]["rows"] == [a["weights"], b["weights"]]
    def audit_settlement():
        h = final["after"]["height"]
        grants = [ctx.delegate(lane, h) for lane in (0,1)]
        members = [ctx.read("Keys", ctx.n, uid, at=h) for uid in (0,1,2)]
        rows = [[list(map(list, ctx.read("Weights", ctx.n + GLOBAL_MAX_SUBNET_COUNT * lane, uid, at=h)))
                 for uid in (0,1,2)] for lane in (0,1)]
        assert grants == [None, None] and members == [ctx.hot(k) for k in ("owner", "miner", "validator")]
        assert rows == [[[], [], a["weights"]], [[], [], b["weights"]]]
        assert all(final["creditedAlphaAtomic"][who] > 0 for who in ("miner", "owner", "validator"))
        return dict(block=final["after"]["block"], height=h, delegateSlots=grants, roster=members,
                    allPublicWeightRowsByLaneAndUid=rows, validatorPermits=ctx.read("ValidatorPermit", ctx.n, at=h))
    ctx.once("settlementAuthority", audit_settlement)
    ctx.report["scope"] = dict(referenceAccountSignatures="sr25519", referenceRPC="loopback WebSocket",
                               workerEnrollment="reference hotkeys signed each job and both ML-DSA certificate pins",
                               workerProtocol="ML-DSA-65 signed jobs and answers over mutually authenticated hybrid TLS",
                               privateWeights="salted commit and manual reveal",
                               localnet="pinned official disposable Subtensor", mainnet=False)
    return ctx.report


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--work-wallet", type=Path, required=True)
    p.add_argument("--port", type=int)
    p.add_argument("--fixture-dir", type=Path)
    args = p.parse_args()
    if bool(args.port) != bool(args.fixture_dir):
        p.error("--port requires its temporary --fixture-dir")
    if args.port:
        report = run(Reference(args.port, args.fixture_dir, args.btcli), args.work_wallet)
    else:
        with tempfile.TemporaryDirectory(prefix="bt-pq-weights-") as tmp, official_node(Path(tmp).name) as port:
            report = run(Reference(port, Path(tmp), args.btcli), args.work_wallet)
    args.output.write_text(json.dumps(report, indent=2)+"\n")


if __name__ == "__main__":
    main()
