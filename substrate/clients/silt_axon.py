"""Authenticated subnet worker discovery and the miner and grader gateways."""
import base64
import ipaddress
import os
from pathlib import Path
import re
import subprocess

from sdk_wallet import require


def _dns(name):
    require(isinstance(name, str) and len(name) <= 253 and all(
        re.fullmatch(r"[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?", label)
        for label in name.split(".")), "expected a certificate DNS name")
    return name


def _port(number):
    require(type(number) is int and 1 <= number <= 65535, "invalid TCP port")
    return number


def miner_ca_der(path):
    """Load exactly one dedicated CA from the PEM file also mounted into the grader gateway."""
    with Path(path).open("rb") as source:
        pem = source.read(131073)
    match = re.fullmatch(rb"\s*-----BEGIN CERTIFICATE-----\s+([A-Za-z0-9+/=\s]+?)\s*-----END CERTIFICATE-----\s*", pem)
    require(match and len(pem) <= 131072, "supply exactly one PEM miner CA certificate")
    return base64.b64decode(b"".join(match[1].split()), validate=True)


def worker_trust(tls_name, ca_der):
    if tls_name is None and ca_der is None:
        tls_name = os.environ.get("SILT_AXON_TLS_NAME")
        ca_file = os.environ.get("SILT_AXON_CA_FILE")
        if ca_file:
            ca_der = miner_ca_der(ca_file)
    require(tls_name is not None and ca_der is not None,
            "authenticated axons require tls_name and ca_der or SILT_AXON_TLS_NAME and SILT_AXON_CA_FILE")
    verify_worker_ca(tls_name, ca_der)
    return tls_name, ca_der


def worker_ip(host):
    ip = ipaddress.ip_address(host)
    require(not ip.is_unspecified and not ip.is_multicast and not getattr(ip, "scope_id", None),
            "invalid miner endpoint")
    return ip


def verify_worker_ca(tls_name, ca_der):
    """Require a CA with an ML-DSA-65 public key before committing to its DER."""
    _dns(tls_name)
    require(isinstance(ca_der, bytes) and 0 < len(ca_der) <= 65536,
            "provide the enrolled miner CA certificate as DER bytes")
    proc = subprocess.run(["openssl", "x509", "-inform", "DER", "-noout", "-pubkey", "-ext", "basicConstraints"],
                          input=ca_der, capture_output=True, timeout=5)
    key = re.search(rb"-----BEGIN PUBLIC KEY-----\n([A-Za-z0-9+/=\n]+)-----END PUBLIC KEY-----", proc.stdout)
    der = base64.b64decode(key[1].replace(b"\n", b""), validate=True) if key else b""
    # RFC 9881 SubjectPublicKeyInfo, id-ml-dsa-65 and a 1952-byte public key.
    spki = bytes.fromhex("308207b2300b0609608648016503040312038207a100")
    require(proc.returncode == 0 and len(der) == len(spki) + 1952 and der.startswith(spki)
            and re.search(rb"(?m)^\s*CA:TRUE(?:[,\s]|$)", proc.stdout),
        "worker trust requires an ML-DSA-65 CA certificate")


_DEFAULTS = """global
    maxconn 64
    tune.ssl.cachesize 0
defaults
    mode tcp
    timeout connect 3s
    timeout client 90s
    timeout server 90s
"""
_TLS = "ssl-min-ver TLSv1.3 ssl-max-ver TLSv1.3 curves X25519MLKEM768 sigalgs mldsa65"
_IDENTITIES = "ssl crt /link/identity.pem ca-file /link/peer-ca.pem verify required"


def miner_gateway_config(*, port=8443, backend_port=8080):
    """Expose the signed loopback worker exclusively through mutually authenticated TLS."""
    return (_DEFAULTS + "frontend private_jobs\n"
            f"    bind :{_port(port)} {_IDENTITIES} {_TLS} client-sigalgs mldsa65 no-tls-tickets\n"
            "    tcp-request session reject if { ssl_fc_is_resumed }\n"
            "    default_backend worker\nbackend worker\n"
            f"    server worker 127.0.0.1:{_port(backend_port)}\n")


def grader_gateway_config(host, port, *, tls_name, local_port=18080):
    """Connect to the finalized worker IP using the corresponding enrolled CA and DNS name."""
    ip = worker_ip(host)
    remote = f"[{ip}]" if ip.version == 6 else str(ip)
    return (_DEFAULTS + "frontend local_jobs\n"
            f"    bind 127.0.0.1:{_port(local_port)}\n    default_backend enrolled_miner\n"
            "backend enrolled_miner\n"
            f"    server miner {remote}:{_port(port)} {_IDENTITIES} verifyhost {_dns(tls_name)} {_TLS} no-ssl-reuse\n")
