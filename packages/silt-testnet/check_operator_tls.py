"""Check the operator's compiled CPython trust table and a verified TLS connection."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import re
import socket
import ssl
import subprocess
import tempfile

import _ssl


def check(patch):
    header = patch.read_text().split("+++ b/Modules/_ssl/distrusted_spki.h\n")[1]
    table = bytes.fromhex("".join(re.findall(r"0x([0-9a-fA-F]{2})", header)))
    table_sha = hashlib.sha256(table).hexdigest()
    module = Path(_ssl.__file__).read_bytes()
    expected = "eb5a37259af0307ca7af7c5ad20d4e6065d40d95685701e4a4fe72c2a00f9a1a"
    if len(table) != 8 * 32 or table_sha != expected or module.count(table) != 1:
        raise RuntimeError("compiled _ssl module does not contain the complete upstream SPKI table")

    with tempfile.TemporaryDirectory() as tmp:
        key, cert = (Path(tmp) / name for name in ("test.key", "test.pem"))
        subprocess.run(["openssl", "req", "-new", "-x509", "-noenc", "-newkey", "ec",
                        "-pkeyopt", "ec_paramgen_curve:P-256", "-days", "1",
                        "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                        "-addext", "basicConstraints=critical,CA:TRUE",
                        "-addext", "keyUsage=critical,keyCertSign,digitalSignature",
                        "-keyout", key, "-out", cert], check=True, capture_output=True)
        server = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.load_cert_chain(cert, key)
        client = ssl.create_default_context(cafile=str(cert))
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            listener.settimeout(5)

            def serve():
                raw, _ = listener.accept()
                with raw, server.wrap_socket(raw, server_side=True) as secure:
                    secure.sendall(b"SILT")

            with ThreadPoolExecutor(1) as pool:
                task = pool.submit(serve)
                with socket.create_connection(listener.getsockname(), timeout=5) as raw:
                    with client.wrap_socket(raw, server_hostname="localhost") as secure:
                        with secure.makefile("rb") as stream:
                            payload = stream.read(4)
                        if payload != b"SILT":
                            raise RuntimeError("local TLS application data mismatch")
                        protocol = secure.version()
                task.result()
                task = pool.submit(serve)
                try:
                    with socket.create_connection(listener.getsockname(), timeout=5) as raw:
                        with client.wrap_socket(raw, server_hostname="different.localhost"):
                            raise RuntimeError("TLS accepted a mismatched hostname")
                except ssl.SSLCertVerificationError as error:
                    if error.verify_code != 62:  # X509_V_ERR_HOSTNAME_MISMATCH
                        raise
                try:
                    task.result()
                except ssl.SSLError:
                    pass  # The client alerted the server when it rejected its certificate.
    return {"moduleSha256": hashlib.sha256(module).hexdigest(), "tableSha256": table_sha,
            "upstreamDeniedIntermediateKeys": len(table) // 32, "verifiedLoopbackTLS": protocol,
            "wrongHostnameRejected": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--patch", type=Path, required=True)
    print(json.dumps(check(parser.parse_args().patch), indent=2))
