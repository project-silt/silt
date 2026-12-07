"""Compare the installed Debian source versions with a saved Debian Security Tracker feed.

Run inside the operator image. For its smaller peer image, pass --peer-paths
with the absolute runtime library paths from the peer build (one per line).
"""
import argparse
import hashlib
import json
import os
import subprocess
from collections import Counter, defaultdict
from functools import lru_cache
from pathlib import Path


def output(*args):
    return subprocess.check_output(args, text=True).strip()


@lru_cache(maxsize=None)
def older(installed, fixed):
    result = subprocess.run(["dpkg", "--compare-versions", installed, "lt", fixed])
    if result.returncode not in (0, 1):
        raise ValueError(f"Invalid Debian version comparison: {installed}, {fixed}")
    return result.returncode == 0


def inventory(paths):
    fmt = r"-f=${binary:Package}\t${source:Package}\t${source:Version}\n"
    packages = output("dpkg-query", "-W", fmt).splitlines()
    include = None
    if paths:
        include = {"ca-certificates"}
        for path in paths.read_text().splitlines():
            if not path.startswith("/"):
                raise ValueError(f"Expected an absolute library path: {path}")
            owner = output("dpkg-query", "-S", os.path.realpath(path)).split(": ", 1)[0]
            include.add(owner)
    sources = defaultdict(list)
    for entry in packages:
        binary, source, version = entry.split("\t")
        if include is None or binary in include:
            sources[(source, version)].append(binary)
    if include and include != {b for group in sources.values() for b in group}:
        raise ValueError("Library owner missing from the installed inventory")
    return sources


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("database", type=Path)
    parser.add_argument("--peer-paths", type=Path)
    args = parser.parse_args()
    release = next(line.split("=", 1)[1].strip('"') for line in
                   Path("/etc/os-release").read_text().splitlines() if line.startswith("VERSION_CODENAME="))
    data = args.database.read_bytes()
    tracker = json.loads(data)
    if not all(tracker.get(key) for key in ("glibc", "openssl", "python3.13")):
        raise ValueError("Expected complete Debian source tracker data")
    sources = inventory(args.peer_paths)
    counts = Counter()
    findings = []
    for (package, installed), _ in sorted(sources.items()):
        for cve, item in sorted(tracker.get(package, {}).items()):
            row = item.get("releases", {}).get(release)
            if row is None:
                continue
            status = row["status"]
            if status == "resolved":
                fixed = row["fixed_version"]
                if fixed != "0" and older(installed, fixed):
                    status = "upgrade-available"
            elif status not in ("open", "undetermined"):
                raise ValueError(f"Unrecognized tracker status for {package} {cve}: {status}")
            counts[status] += 1
            if status != "resolved":
                findings.append({"source": package, "id": cve, "status": status,
                                 **{key: row[key] for key in ("urgency", "fixed_version", "nodsa", "nodsa_reason")
                                    if row.get(key)}})
    print(json.dumps({"distribution": release, "feedSha256": hashlib.sha256(data).hexdigest(),
                      "installedSources": [{"name": p, "version": v, "binaries": sorted(b)}
                                           for (p, v), b in sorted(sources.items())],
                      "counts": counts, "remaining": findings}, indent=2))


if __name__ == "__main__":
    main()
