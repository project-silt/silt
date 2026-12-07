"""Render HAProxy configurations for Silt's authenticated public network."""
import argparse
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
TLS = "ssl-min-ver TLSv1.3 ssl-max-ver TLSv1.3 curves X25519MLKEM768 sigalgs mldsa65"
IDENTITY = "ssl crt ./identity.pem"
VERIFY = "ca-file ./remote.pem verify required"
ROLES = ("rpc-origin", "wallet", "peer-origin", "peer", "relay", "tunnel",
         "validator-listen", "validator-dial", "enrolled-peer-origin", "enrolled-peer-dial", "node-peer-dial")
DEFAULTS = """global
    maxconn 512
defaults
    mode tcp
    timeout connect 5s
    timeout client 1h
    timeout server 1h
"""


def config(role, host=None, extension=None, local_port=None):
    dial = role in ("wallet", "peer", "tunnel", "validator-dial", "enrolled-peer-dial")
    if dial or role == "rpc-origin":
        if not host or len(host) > 253 or not all(
            re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
            for label in host.split(".")
        ):
            raise ValueError("Supply the DNS name in the authenticated endpoint record")
    elif host is not None:
        raise ValueError("--host applies to a client or the RPC origin")
    if local_port is not None and (role not in ("validator-dial", "node-peer-dial") or not 1 <= local_port <= 65535):
        raise ValueError("--local-port selects a validator dialer's loopback port")
    if extension is not None and role != "wallet":
        raise ValueError("--extension-id applies to the wallet connector")

    if role == "rpc-origin":
        template = (HERE.parent / "silt-testnet/wallet-rpc-tls.cfg.in").read_text()
        original = "bind @LISTEN@:443 ssl crt /link/identity.pem ssl-min-ver TLSv1.3 ssl-max-ver TLSv1.3 curves X25519MLKEM768"
        if template.count(original) != 1:
            raise ValueError("Review the changed wallet HTTPS listener")
        return template.replace(original, f"bind /run/silt-link/rpc.sock mode 660 {IDENTITY} {TLS}").replace("@RPC_HOST@", host)

    if role == "node-peer-dial":
        # The node has only loopback. Each remote uses its own private volume
        # shared with its authenticated dialer and a distinct local TCP port.
        return DEFAULTS + f"""
listen node_peer_dial
    bind 127.0.0.1:{local_port or 30335}
    server authenticated_dialer /run/silt-dial/peer.sock
"""
    if dial:
        local, remote = {"wallet": (19946, 443), "peer": (30335, 30333),
                         "enrolled-peer-dial": (None, 30333), "tunnel": (12222, 30443), "validator-dial": (local_port or 31301, 30334)}[role]
        credential = IDENTITY if role in ("tunnel", "validator-dial", "enrolled-peer-dial") else "ssl"
        upstream = f"server endpoint {host}:{remote} {credential} {VERIFY} verifyhost {host} sni str({host}) {TLS}"
        if role == "wallet":
            if not extension or not re.fullmatch("[a-p]{32}", extension):
                raise ValueError("Supply the installed wallet's Chrome extension ID")
            return DEFAULTS + f"""
listen wallet
    mode http
    timeout http-request 10s
    bind 127.0.0.1:{local}
    http-request deny unless {{ hdr_cnt(host) eq 1 }} {{ hdr(host) -i 127.0.0.1:{local} }}
    http-request deny unless {{ path -m str / }} {{ method POST OPTIONS }}
    http-request deny if {{ hdr_cnt(origin) gt 0 }} !{{ hdr(origin) -m str chrome-extension://{extension} }}
    http-request deny if {{ hdr_cnt(origin) gt 1 }}
    http-request deny if {{ method POST }} !{{ hdr(content-type) -m beg application/json }}
    http-request set-header Host {host}
    {upstream}
"""
        bind = "/run/silt-dial/peer.sock mode 660" if role == "enrolled-peer-dial" else f"127.0.0.1:{local}"
        return DEFAULTS + f"\nlisten {role}\n    bind {bind}\n    {upstream}\n"

    listen, destination = {
        "enrolled-peer-origin": ("/run/silt-link/peer.sock mode 660", "127.0.0.1:30333"),
        "peer-origin": ("/run/silt-link/peer.sock mode 660", "127.0.0.1:30333"),
        "relay": ("0.0.0.0:30443", "127.0.0.1:22"),
        "validator-listen": ("0.0.0.0:30334", "127.0.0.1:30333"),
    }[role]
    client_auth = f" {VERIFY} client-sigalgs mldsa65" if role != "peer-origin" else ""
    return DEFAULTS + f"\nlisten {role}\n    bind {listen} {IDENTITY} {TLS}{client_auth}\n    server local {destination}\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=ROLES)
    parser.add_argument("--host", help="remote DNS name, or public RPC name for rpc-origin")
    parser.add_argument("--extension-id", help="Chrome Silt Wallet extension ID")
    parser.add_argument("--local-port", type=int, help="unique port per validator dialer")
    args = parser.parse_args()
    try:
        print(config(args.role, args.host, args.extension_id, args.local_port), end="")
    except ValueError as error:
        parser.exit(2, f"{error}\n")
