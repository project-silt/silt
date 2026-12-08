"""Unlock a validator locally and supervise its encrypted signer without writing the passphrase."""
import argparse
import fcntl
import getpass
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from urllib.error import URLError

from bonded_native_peer import rpc
from terminal_checkpoint import resolve


def supervise(args):
    from mainnet_activation import load_founding_roster
    config = load_founding_roster(args.roster)
    args.state.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (args.state/"launcher.lock").open("a+b") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        password = None
        if not getattr(args, "observer", False):
            if getattr(args,"password_fd",None) is None:
                password = getpass.getpass("Validator wallet encryption password: ")
            else:
                with os.fdopen(args.password_fd,"r") as pipe:
                    password = pipe.readline(4098).removesuffix("\n")
            if not password or len(password)>4096:
                raise ValueError("expected a wallet passphrase")
            verified = subprocess.run([args.wallet,"export-ml-public",args.key],input=json.dumps({"password":password}),
                                      text=True,capture_output=True,check=True)
            import base64
            public = json.loads(verified.stdout)["public_key"]
            if base64.b64encode(bytes.fromhex(public)).decode() != config["publicKeys"]["founder"] and not getattr(args,"join",False):
                raise ValueError("encrypted key does not match the approved founding identity")
        (args.state/"roster.json").write_text(json.dumps(config))
        anchor = args.state/"anchor.json"
        node = None
        def start_node(scp=False):
            return start_node_from_args(args, scp) if args.node_command is not None else None
        if args.node_command is not None:
            if not args.production:
                raise ValueError("automatic node transition requires the production profile")
            started_with_anchor = anchor.exists()
            node = start_node(started_with_anchor)
        node_restart_delay = 1
        try:
            while True:
                if node is not None and node.poll() is not None:
                    time.sleep(node_restart_delay)
                    node = start_node_from_args(args, anchor.exists())
                    node_restart_delay = min(node_restart_delay * 2, 30)
                try:
                    if getattr(args, "checkpoint", None):
                        height, expected = args.checkpoint
                        if int(rpc("chain_getHeader")["number"], 16) >= height:
                            if rpc("chain_getBlockHash", height) != expected:
                                raise ValueError("archive disagrees with the signed checkpoint")
                            args.checkpoint = None
                    if resolve(rpc,args.genesis,config,anchor,require_mainnet_transition=args.production) is not None:
                        break
                except (URLError,ConnectionError):
                    pass
                time.sleep(3)
            if node is not None and not started_with_anchor:
                node.terminate()
                try:
                    node.wait(timeout=45)
                except subprocess.TimeoutExpired:
                    raise RuntimeError("node did not stop cleanly; database left untouched")
                node = start_node(True)
            node_ref = [node]
            supervise_signer(args,password,anchor,node_ref)
        finally:
            if "node_ref" in locals():
                node = node_ref[0]
            if node is not None and node.poll() is None:
                node.terminate()
                node.wait(timeout=45)


def supervise_signer(args,password,anchor,node_ref):
    process = None
    node_restart_delay = 1
    try:
        while True:
            node = node_ref[0]
            if node is not None and node.poll() is not None:
                # The node owns the archive. Reopen the same database and attach
                # the already-verified terminal roster; the signer can then
                # resume from its durable per-height journal.
                time.sleep(node_restart_delay)
                node_ref[0] = start_node_from_args(args, True)
                node_restart_delay = min(node_restart_delay * 2, 30)
            if getattr(args, "observer", False):
                time.sleep(.25)
                continue
            if process is None:
                read_fd, write_fd = os.pipe()
                try:
                    command=[sys.executable,Path(__file__).with_name("founder_service.py"),
                             "--anchor",anchor,"--state",args.state/"signer","--key",args.key,
                             "--engine",args.engine,"--wallet",args.wallet,"--password-fd",str(read_fd)]
                    if args.production:
                        command.append("--production")
                    process=subprocess.Popen(command,pass_fds=(read_fd,))
                    os.close(read_fd)
                    read_fd = -1
                    pass_write_fd, write_fd = write_fd, -1
                    with os.fdopen(pass_write_fd,"w") as pipe:
                        pipe.write(password+"\n")
                finally:
                    for fd in (read_fd,write_fd):
                        if fd>=0:
                            os.close(fd)
            code = process.poll()
            if code is not None:
                process = None
                if code == 0:
                    return
                if code < 0:
                    # A process crash may occur after a signature was journaled.
                    # Restart against that journal; it refuses a conflicting vote.
                    time.sleep(1)
                    continue
                raise RuntimeError(f"validator exited with status {code}; inspect the signing journal before restarting")
            time.sleep(.25)
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def start_node_from_args(args, scp=False):
    """Restart the node on its existing database after a process failure."""
    command = list(args.node_command) if isinstance(args.node_command, list) else json.loads(args.node_command.read_bytes())
    if not isinstance(command,list) or not command or not all(isinstance(item,str) for item in command):
        raise ValueError("node command must be an array of strings")
    if any(item.startswith(("--private-scp-anchor","--mainnet-scp-roster","--validator-key","--election-anchor")) for item in command):
        raise ValueError("launcher owns the node consensus arguments")
    if scp:
        command += ["--mainnet-scp-roster", str(args.state/"roster.json")]
    return subprocess.Popen(command)


if __name__=="__main__":
    import signal
    def stop(_number, _frame):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("key","roster","wallet","engine","state"):
        p.add_argument("--"+name,required=name in ("roster","state"),type=lambda s:Path(s).expanduser().resolve())
    p.add_argument("--genesis",required=True)
    p.add_argument("--password-fd", type=int, help="read one passphrase from an inherited private descriptor")
    p.add_argument("--join", action="store_true", help="participate with your own bonded key")
    p.add_argument("--production",action="store_true")
    p.add_argument("--node-command",type=Path,help="JSON array with the approved node command, including chain and database paths")
    p.add_argument("--observer", action="store_true", help="supervise a non-voting full node through the cutover")
    args = p.parse_args()
    if args.observer and (not args.production or not args.node_command or args.key or args.join):
        p.error("observer mode requires the production node command and no voting key")
    if not args.observer and not all((args.key,args.wallet,args.engine)):
        p.error("validators require a key, wallet and consensus engine")
    supervise(args)
