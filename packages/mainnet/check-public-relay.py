#!/usr/bin/env python3
"""Check a new Silt relay through two temporary test sockets before attaching a node."""
import argparse
import http.client
import ipaddress
import secrets
import socket
import socketserver
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import ExitStack
from pathlib import Path


class Marker(socketserver.BaseRequestHandler):
    def handle(self):
        try:
            self.request.sendall(self.server.marker)
        except OSError:
            pass


RPC_NAME = "rpc.siltnetwork.org"


class HttpsMarker(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(2)
        try:
            with self.server.tls.wrap_socket(self.request, server_side=True) as conn:
                with conn.makefile("rb") as request:
                    if request.readline(512) != b"GET /silt-relay-check HTTP/1.1\r\n":
                        return
                    for _ in range(16):
                        if request.readline(1024) == b"\r\n":
                            break
                    else:
                        return
                body = self.server.marker
                conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n"
                             + f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
        except OSError:
            # Ordinary browsers and other callers will reject this temporary certificate.
            pass


def temporary_tls(directory):
    cert, key = Path(directory) / "cert.pem", Path(directory) / "key.pem"
    config = Path(directory) / "openssl.cnf"
    config.write_text("[req]\ndistinguished_name=dn\n[dn]\n")
    result = subprocess.run(["openssl", "req", "-x509", "-config", str(config), "-newkey", "ec",
                             "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "1", "-subj",
                             f"/CN={RPC_NAME}", "-addext", f"subjectAltName=DNS:{RPC_NAME}", "-keyout",
                             str(key), "-out", str(cert)], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                            text=True)
    if result.returncode:
        raise RuntimeError(f"OpenSSL could not generate the disposable test certificate: {result.stderr.strip()}")
    server = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    server.load_cert_chain(cert, key)
    client = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    client.load_verify_locations(cafile=str(cert))
    return server, client


def probe(host, port, expected, tls):
    try:
        with socket.create_connection((host, port), timeout=2) as peer:
            peer.settimeout(2)
            if port == 443:
                with tls.wrap_socket(peer, server_hostname=RPC_NAME) as conn:
                    conn.sendall(f"GET /silt-relay-check HTTP/1.1\r\nHost: {RPC_NAME}\r\n"
                                 "Connection: close\r\n\r\n".encode())
                    with http.client.HTTPResponse(conn) as response:
                        response.begin()
                        return response.status == 200 and response.read(len(expected) + 1) == expected
            with peer.makefile("rb") as stream:
                return stream.readline(len(expected) + 1) == expected
    except (OSError, http.client.HTTPException):
        return False


def check(host, identity, known_hosts):
    # The socket directory must fit Darwin's 104-byte Unix socket path limit.
    with tempfile.TemporaryDirectory(prefix="silt-check-", dir="/tmp") as directory, ExitStack() as stack:
        forwards = []
        markers = {}
        server_tls, client_tls = temporary_tls(directory)
        for public, backend in ((443, 18443), (30333, 13033)):
            path = Path(directory) / f"{public}.sock"
            server = socketserver.UnixStreamServer(str(path), HttpsMarker if public == 443 else Marker)
            server.tls = server_tls
            stack.callback(server.server_close)
            server.marker = f"Silt relay {public} {secrets.token_hex(16)}\n".encode()
            threading.Thread(target=server.serve_forever, daemon=True).start()
            stack.callback(server.shutdown)
            markers[public] = server.marker
            forwards.extend(["-R", f"127.0.0.1:{backend}:{path}"])

        # Ignore user SSH config to avoid inheriting extra forwards, proxies, or a
        # shared admin ControlMaster. Authenticate only with the restricted key.
        options = ["BatchMode=yes", "IdentitiesOnly=yes", "IdentityAgent=none",
                   "ForwardAgent=no", "StrictHostKeyChecking=yes", "UpdateHostKeys=no",
                   "HostKeyAlgorithms=ssh-ed25519", "ExitOnForwardFailure=yes", "ConnectTimeout=8"]
        if known_hosts:
            options.append(f"UserKnownHostsFile={known_hosts}")
        command = ["ssh", "-F", "/dev/null", "-nNT", "-i", str(identity)]
        for option in options:
            command.extend(["-o", option])
        command.extend([*forwards, "-l", "silt-tunnel", host])
        with tempfile.TemporaryFile() as errors:
            tunnel = subprocess.Popen(command, stdin=subprocess.DEVNULL,
                                      stdout=subprocess.DEVNULL, stderr=errors)
            try:
                pending = dict(markers)
                deadline = time.monotonic() + 20
                while pending and time.monotonic() < deadline:
                    if tunnel.poll() is not None:
                        errors.seek(0)
                        detail = errors.read().decode(errors="replace").strip()
                        raise RuntimeError(f"Restricted SSH tunnel did not start: {detail}")
                    for port, marker in list(pending.items()):
                        if probe(host, port, marker, client_tls):
                            del pending[port]
                            protocol = "HTTPS" if port == 443 else "TCP"
                            print(f"{protocol} {port} reached its private test socket.", flush=True)
                    if pending:
                        time.sleep(.25)
                if pending:
                    ports = ", ".join(map(str, pending))
                    raise RuntimeError(f"No expected response on TCP {ports}. Check the public listener, "
                                       "cloud and host firewall rules, and its loopback backend.")
            finally:
                if tunnel.poll() is None:
                    tunnel.terminate()
                try:
                    tunnel.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    tunnel.kill()
                    tunnel.wait()
        for port, marker in markers.items():
            if probe(host, port, marker, client_tls):
                raise RuntimeError(f"TCP {port} still returned its private marker after disconnect.")
        print("Both test routes went away when the temporary SSH tunnel closed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, type=ipaddress.IPv4Address,
                        help="Droplet IPv4 with a previously verified ED25519 SSH host key")
    parser.add_argument("--identity", required=True, type=Path, help="local silt-tunnel identity file")
    parser.add_argument("--known-hosts", type=Path, help="optional verified SSH known_hosts file")
    args = parser.parse_args()
    try:
        check(str(args.host), args.identity.expanduser(),
              args.known_hosts.expanduser() if args.known_hosts else None)
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
