"""Run the wallet TLS gateway and pick up atomically replaced certificates."""
import os
import signal
import subprocess
import threading
from pathlib import Path

CERT = Path("/tls/identity.pem")
CONFIG = Path("/tmp/wallet-tls.cfg")
stopping = threading.Event()


def identity():
    s = CERT.stat()
    return s.st_dev, s.st_ino, s.st_size, s.st_mtime_ns


def main():
    template = Path("/wallet-template").read_text()
    bind = "bind @LISTEN@:443 ssl crt /link/identity.pem"
    if template.count(bind) != 1:
        raise ValueError("Unexpected wallet TLS template")
    config = template.replace(bind, "bind /run/silt-tls/https.sock mode 660 ssl crt /tls/identity.pem")
    CONFIG.write_text(config.replace("@RPC_HOST@", "rpc.siltnetwork.org"))
    command = ["haproxy", "-f", str(CONFIG)]
    current = identity()
    subprocess.run([*command, "-c"], check=True)
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, lambda *_: stopping.set())
    child = subprocess.Popen([*command, "-W", "-db"])
    try:
        while not stopping.wait(1):
            if child.poll() is not None:
                return child.returncode or 1
            try:
                next_identity = identity()
            except FileNotFoundError:
                continue
            if current != next_identity:
                if subprocess.run([*command, "-c"]).returncode == 0:
                    child.send_signal(signal.SIGUSR2)
                    current = next_identity
                else:
                    # A malformed replacement must not displace the serving certificate.
                    stopping.wait(30)
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=8)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
