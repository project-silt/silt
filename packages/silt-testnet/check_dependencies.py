"""Inventory advisories against the locked candidate and its actual dependency graphs."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess


ROOT = Path(__file__).resolve().parents[2]
LINUX = "aarch64-unknown-linux-gnu"
BUILDS = (
    ("node", "substrate/sdk-node", LINUX, ["--features", "steward-wire"]),
    ("node-linux-x86_64", "substrate/sdk-node", "x86_64-unknown-linux-gnu", ["--features", "steward-wire"]),
    ("wallet", "substrate/clients/wallet", LINUX, []),
    ("wallet-macos-arm64", "substrate/clients/wallet", "aarch64-apple-darwin", []),
    ("runtime", "substrate/runtime", "wasm32v1-none", ["--no-default-features", "--features", "aligned-slots-v33"]),
    ("browser-wallet-crypto", "substrate/clients/browser-wallet-crypto", "wasm32v1-none", []),
)


def read(*argv):
    return subprocess.check_output(argv, cwd=ROOT, text=True).strip()


def graph_parents(manifest, target, flags):
    graph = read("cargo", "tree", "--locked", "--offline", "--manifest-path", manifest,
                 "--target", target, *flags, "-e", "normal", "--prefix", "depth")
    parents = {}
    stack = []
    for line in graph.splitlines():
        match = re.match(r"^(\d+)([^ ]+) v([^ ]+)(?: |$)", line)
        if not match:
            raise ValueError("unrecognized cargo tree entry: " + line)
        depth = int(match[1])
        package = f"{match[2]}@{match[3]}"
        if depth > len(stack):
            raise ValueError("missing parent in cargo tree")
        del stack[depth:]
        users = parents.setdefault(package, set())
        if stack:
            users.add(stack[-1])
        stack.append(package)
    return parents


def inspect(name, crate, target, flags, audit, database):
    lock = ROOT / crate / "Cargo.lock"
    parents = graph_parents(lock.with_name("Cargo.toml"), target, flags)
    command = [audit, "audit", "--no-fetch", "--no-yanked", "--db", database, "--json", "--file", lock]
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    report = json.loads(result.stdout)
    if result.returncode and (result.returncode != 1 or not report["vulnerabilities"]["found"]):
        raise RuntimeError(result.stderr or f"cargo-audit exited {result.returncode}")
    groups = {"vulnerability": report["vulnerabilities"]["list"], **report["warnings"]}
    entries = []
    for kind, matches in groups.items():
        for item in matches:
            package = "{name}@{version}".format(**item["package"])
            entries.append({
                "advisory": item["advisory"]["id"], "package": package, "kind": kind,
                "normal_dependency": package in parents, "direct_users": sorted(parents.get(package, ())),
            })
    return {
        "name": name, "manifest": crate + "/Cargo.toml", "target": target, "features": flags,
        "lock_sha256": hashlib.sha256(lock.read_bytes()).hexdigest(),
        "matches": sorted(entries, key=lambda entry: (entry["package"], entry["advisory"])),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, required=True, help="local Git checkout of RustSec advisory-db")
    parser.add_argument("--audit", default="cargo-audit", help="cargo-audit executable")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    db = args.db.resolve()
    if read("git", "-C", db, "status", "--porcelain"):
        raise ValueError("advisory database must be an unmodified checkout")
    result = {
        "advisory_db": read("git", "-C", db, "rev-parse", "HEAD"),
        "audit_tool": read(args.audit, "audit", "--version"),
        "cargo": read("cargo", "--version"),
        "scope": "RustSec lockfile checks and normal target dependency edges. Crate yanks excluded.",
        "builds": [inspect(*build, args.audit, db) for build in BUILDS],
    }
    args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
