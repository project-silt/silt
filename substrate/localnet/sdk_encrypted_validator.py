"""Test an encrypted custody wallet and independent founder signer through the public CLI."""
import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import urllib.request

from personal_rehearsal import LAUNCHER, wait_for

CLI = LAUNCHER.with_name("siltcli")


def rehearse(home):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port),
               SILT_LOCALNET_IMAGE="silt-sdk:key-migration-v31")
    env.pop("SILT_WALLET_PASSWORD_FD", None)
    password = secrets.token_urlsafe(32)

    def run(*args, unlock=None, read=False, failure=False):
        command = [str(CLI), "localnet", *args, *(["--json"] if read else [])]
        if unlock is not None:
            reader, writer = os.pipe()
            with os.fdopen(writer, "w") as secret:
                secret.write(unlock + "\n")
            with os.fdopen(reader) as source:
                out = subprocess.run(command, env={**env,"SILT_WALLET_PASSWORD_FD":str(source.fileno())},
                                     pass_fds=(source.fileno(),), capture_output=True, text=True, timeout=180)
        else:
            out = subprocess.run(command, env=env, capture_output=True, text=True, timeout=180)
        if failure:
            assert out.returncode and "incorrect wallet password" in out.stderr, out.stderr
            return
        if out.returncode:
            raise ValueError(f"failed {' '.join(args)}: {out.stderr}")
        return json.loads(out.stdout) if read else out.stdout.strip()

    def rpc(method, *params):
        req = urllib.request.Request(f"http://127.0.0.1:{port}", json.dumps(
            dict(jsonrpc="2.0",id=1,method=method,params=params)).encode(),{"Content-Type":"application/json"})
        with urllib.request.urlopen(req,timeout=5) as reply:
            return json.load(reply)["result"]

    container = run("container")
    try:
        run("up")
        legacy = run("--account","legacy","wallet","create","--unencrypted",read=True)
        legacy_dir = home / "wallets/accounts/legacy"
        legacy_file = legacy_dir / "wallet.key"
        source_bytes = legacy_file.read_bytes()
        copied = run("--account","legacy","wallet","encrypt-backup",unlock=password,read=True)
        assert copied["account"] == legacy["account"] and legacy_file.read_bytes()==source_bytes
        assert (legacy_dir/"wallet.encrypted-backup").stat().st_size==116
        verified = run("--account","legacy","wallet","verify-backup","/wallets/accounts/legacy/wallet.encrypted-backup",unlock=password,read=True)
        assert verified["address"]==legacy["address"]
        run("--account","legacy","wallet","verify-backup","/wallets/accounts/legacy/wallet.encrypted-backup",
            unlock="incorrect backup password",failure=True)
        owner = run("wallet","create",unlock=password,read=True)
        key_dir = home / "wallets/accounts/operator"
        custody = key_dir / "wallet.key"
        assert custody.stat().st_size == 116 and custody.stat().st_mode & 0o077 == 0
        assert custody.read_bytes().startswith(b"SILTML31")
        spec = rpc("state_getRuntimeVersion")["specVersion"]
        assert spec == 31
        run("mine","--until","8")
        mined = wait_for(lambda: run("status",read=True), lambda r:r["best"]["height"] == 8,"eight PoW blocks")
        run("bond","0.15",unlock="wrong fixture password",failure=True)
        assert not rpc("author_pendingExtrinsics")
        assert run("status",read=True)["account"]["bondedGrains"] == 0
        run("mine")
        bond = run("bond","0.15",unlock=password,read=True)
        assert bond["receipt"]["error"] is None and bond["state"] == "mined"
        election = wait_for(lambda: run("election",read=True),lambda r:r.get("anchor"),"founder election")
        session = bytes(election["committee"][0][0]).hex()
        assert len(election["committee"]) == 1 and session != owner["account"]
        hot_file = key_dir / "validator-session.key"
        assert hot_file.stat().st_size == 32 and hot_file.stat().st_mode & 0o077 == 0
        # Remove the spending key from the wallet tree before starting or restarting the node.
        custody.rename(home / "offline-custody-backup")
        run("validate")
        info = json.loads(subprocess.check_output(["docker","inspect",container]))[0]
        sign_mounts = [m for m in info["Mounts"] if m["Destination"].startswith("/signer")]
        assert len(sign_mounts) == 1 and not sign_mounts[0]["RW"]
        assert Path(sign_mounts[0]["Source"]).resolve() == hot_file.resolve()
        assert len(info["Mounts"]) == 3
        def signing():
            return run("status",read=True)
        pos = wait_for(signing,lambda r:r["phase"]=="PoS" and r["signing"]["observed"]
                       and r["finalized"]["height"] >= r["terminalMiningHeight"] + 3, "NPoS rewards")
        assert pos["account"]["signingKey"] == session and pos["account"]["elected"]
        terminal = pos["terminalMiningHeight"]
        first = rpc("chain_getBlockHash", terminal + 1)
        assert rpc("chain_getHeader",first)["parentHash"] == rpc("chain_getBlockHash",terminal)
        reward_at = rpc("chain_getBlockHash",terminal+3)
        def credit(who):
            amount = rpc("state_call","SiltApi_staking_reward","0x"+who,reward_at)
            return int.from_bytes(bytes.fromhex(amount[2:]),"little")
        owner_reward, session_reward = credit(owner["account"]), credit(session)
        assert owner_reward == 250_000_000 and session_reward == 0
        run("stop")
        run("up")
        resumed=wait_for(signing,lambda r:r["signing"]["observed"] and r["finalized"]["height"]>pos["finalized"]["height"],
                         "signing after restart with custody offline")
        assert rpc("chain_getBlockHash",pos["finalized"]["height"]) == pos["finalized"]["hash"]
        # The old file and safety journal stay in place through the entire handover.
        offline_custody = home / "offline-custody-backup"
        offline_custody.rename(custody)
        rotation = run("rotate-session",unlock=password,read=True)
        custody.rename(offline_custody)
        replacement = rotation["requestedSigningKey"]
        assert replacement not in (owner["account"],session)
        replacement_file = key_dir / "sessions" / (replacement + ".key")
        assert replacement_file.stat().st_size == 32 and hot_file.is_file()
        installed = wait_for(signing, lambda r:r["account"]["signingKey"]==replacement
                             and r["account"]["elected"],"replacement validator key activation")
        run("validate")
        changed = wait_for(signing, lambda r:r["account"]["signingKey"]==replacement
                           and r["signing"]["observed"] and r["finalized"]["height"]>installed["finalized"]["height"],
                           "certified replacement key")
        info_after=json.loads(subprocess.check_output(["docker","inspect",container]))[0]
        assert any(Path(m["Source"]).resolve()==replacement_file.resolve() and not m["RW"]
                   for m in info_after["Mounts"] if m["Destination"].startswith("/signer"))
        assert hot_file.is_file() and not custody.exists()
        return dict(scope="One local Docker validator using the public siltcli localnet commands",version=spec,
                    image=info["Image"],genesis=mined["genesis"],stash=owner["account"],signer=session,
                    protectedKeyFormat="SILTML31",protectedKeyBytes=116,sessionKeyBytes=32,
                    wrongPasswordSubmitted=False,encryptedLegacyBackupVerified=True,legacySourcePreserved=True,offlineCustodyAtValidatorStart=True,
                    validatorKeyMountReadOnly=True,bondBlock=bond["height"],election=election["anchor"],
                    lastPow=terminal,firstPos=terminal+1,firstPosHash=first,
                    payoutBlock=terminal+3,stashRewardGrains=owner_reward,signerRewardGrains=session_reward,
                    signingAfterRestart=resumed["signing"],resumedFinalized=resumed["finalized"],
                    replacementSigner=replacement,rotationSubmitted=rotation["height"],
                    replacementActivated=installed["finalized"],replacementSigning=changed["signing"],
                    oldSessionRetained=hot_file.exists())
    finally:
        owned = subprocess.run(["docker","inspect","--format",'{{index .Config.Labels "org.silt.personal.home"}}',container],
                               capture_output=True,text=True)
        if owned.returncode == 0 and owned.stdout.strip() == str(home):
            subprocess.run(["docker","stop","--time","45",container],check=True,stdout=subprocess.DEVNULL)
            subprocess.run(["docker","rm",container],check=True,stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output",type=Path,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-encrypted-validator-") as directory:
        result = rehearse(Path(directory).resolve())
    args.output.write_text(json.dumps(result,indent=2)+"\n")
    print(json.dumps(result,indent=2))
