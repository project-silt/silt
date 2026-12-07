"""Run private wallet, participation and operator command paths on the certified v42 fixture."""

import json
import secrets

from sdk_wallet import SCP_ROSTER_STORAGE


def exercise(cli, tx, query, rpc, rows, record, base, n, owner, hot, home, genesis):
    def height():
        return int(rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"], 16)

    def invoke(label, who, words, *, expected=(), password=False):
        try:
            value = cli(who, *words, wallet_password=password)
        except RuntimeError as e:
            reason = str(e)
            assert expected and any(s.lower() in reason.lower() for s in expected), (label, reason)
            rows[label] = dict(
                command=words, kind="refusal", reason=reason, observedAt=rpc("chain_getFinalizedHead")
            )
            record()
            return None
        assert not expected, (label, "expected refusal", expected)
        row = dict(command=words, kind="local")
        if isinstance(value, dict) and "receipt" in value:
            assert value["receipt"]["error"] is None
            row.update(kind="included", height=value["height"], hash=value["block"], txId=value["tx_id"])
        rows[label] = row
        record()
        return value

    new = invoke("wallet-create", "third", ["wallet", "create", "--unencrypted"])
    assert new["scheme"] == "ML-DSA-65"
    rows["wallet-create"].update(publicAccount=new["account"], scheme=new["scheme"])
    password_file = home / "operator-pass"
    password_file.touch(mode=0o600)
    password_file.write_text(secrets.token_urlsafe(32) + "\n")
    try:
        backup = "/home/third.backup"
        invoke("wallet-backup", "third", ["wallet", "encrypt-backup", "--output", backup], password=True)
        proof = invoke("wallet-verify", "third", ["wallet", "verify-backup", backup], password=True)
        assert proof["account"] == new["account"]
        rows["wallet-verify"]["verifiedAccount"] = proof["account"]
    finally:
        password_file.unlink()
    members = sorted(list(bytes.fromhex(w["account"])) for w in (new, owner, hot))
    request = {
        "genesis": genesis,
        "intent": {
            "spec_version": 42,
            "generation": 1,
            "nonce": 7,
            "change": {"Rotate": {"members": members, "earliest_height": height() + 200}},
        },
    }
    (home / "review.json").write_text(json.dumps(request))
    approval = invoke("approval", "third", ["wallet", "approve-release", "/home/review.json"])
    accepted = invoke("acceptance", "third", ["wallet", "accept-steward", "/home/review.json"])
    assert (
        approval["account"] == accepted["account"] == new["account"]
        and approval["proposal_hash"] == accepted["proposal_hash"]
    )
    for label in ("approval", "acceptance"):
        rows[label].update(proposalHash=approval["proposal_hash"], signer=new["account"])
    record()
    for verb, options in (("import-bittensor", []), ("link-bittensor", ["--wallet.name", "fixture"])):
        invoke(verb, "history", ["legacy-wallet", verb, *options], expected=("require a historical",))
    assert not (home / "accounts/history").exists()
    (home / "scp-profile.json").write_text(
        json.dumps({"genesis": {"raw": {"top": {SCP_ROSTER_STORAGE: "0x04"}}}})
    )
    for verb, options in (("mine", ["--as-validator"]), ("validate", [])):
        invoke(
            verb,
            "owner",
            [verb, *options, "--chain", "/home/scp-profile.json", "--base-path", "/home/unstarted"],
            expected=("network uses SCP",),
        )
    invoke("session", "owner", ["rotate-session", "--yes"], expected=("closed on SCP",))
    who = list(bytes.fromhex(new["account"]))
    tx(
        "fund-participant",
        "funder",
        ["wallet", "transfer", "--dest", new["address"], "--amount", "10.01"],
        lambda h, b: query({"Account": {"account": who}}, b)["free"],
    )

    def balance_change(h, b):
        parent = rpc("chain_getHeader", b)["parentHash"]
        before, after = [query({"Account": {"account": who}}, block)["free"] for block in (parent, b)]
        assert before - after == 10_000_100_000
        return dict(before=before, after=after)

    tx("join-attendance", "third", ["participate"], balance_change)
    invoke("already-participating", "third", ["participate", "--yes"], expected=("unenrolled",))
    for group, verb in (
        ("subnet", "serve-axon"),
        ("subnets", "serve-axon"),
        ("tx", "serve-axon"),
        ("tx", "serve_axon"),
    ):
        invoke(
            group + verb,
            "owner" if group == "tx" else "owner/default",
            [
                group,
                verb,
                *(["--netuid", str(n), "-H", "default"] if group == "tx" else ["PARITY"]),
                "--ip",
                "192.0.2.8",
                "--port",
                "8091",
                "--yes",
            ],
            expected=("endpoint pin",),
        )
