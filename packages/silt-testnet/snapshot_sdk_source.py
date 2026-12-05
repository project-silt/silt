"""Freeze the SDK operator build inputs from a working tree without exporting operator state."""
import argparse
import gzip
import hashlib
from pathlib import Path
import tarfile
import tempfile

from build_package import ROOT, add_member


def source_files(root):
    names = {
        "LICENSE", "NOTICE", "siltcli", "silt-localnet", "silt-testnet", "test/fixtures/market-payments.csv",
        "substrate/clients/siltcli", "substrate/runtime/src/epochs/UPSTREAM.md",
        "substrate/sdk-node/chain-specs/mainnet-candidate.json",
    }
    for name in ("build_package.py", "package_sdk_release.py", "snapshot_sdk_source.py",
                 "SDK-OPERATORS.md", "SDK-HOLDERS.md", "PERSONAL-LOCALNET.md", "PRIVATE-NETWORK.md", "REVIEW.md",
                 "V20-OPERATOR-CANDIDATE.md", "sdk-testnet-spec.json", "check_dependencies.py",
                 "SEPARATE-HOSTS.md", "sdk-invite-preview.json", "INVITATION-PILOT.md",
                 "docker/SDK.Dockerfile", "docker/SDK.Dockerfile.dockerignore", "docker/TimedRelay.Dockerfile",
                 "patches/cpython-http-client.patch", "patches/LICENSE-Python", "check_debian.py"):
        names.add("packages/silt-testnet/" + name)
    for name in ("cli_container.py", "persistent_node.py", "sdk_docker.py", "sdk_peer_dns.py", "sdk_checkpoints.py", "sdk_subnet_workload.py",
                 "docker_handoff.py", "checkpoint_partition.py", "handoff.py",
                 "sdk_signer_rewards.py", "sdk_signer_rewards_observer.py", "sdk_cli_nominator.py",
                 "sdk_cli_rehearsal.py", "sdk_delayed_commit.py", "sdk_peer_compatibility.py",
                 "sdk_launch_quorum.py"):
        names.add("substrate/localnet/" + name)
    for name in ("runtime", "election", "consensus", "sdk-node", "clients/wallet"):
        crate = Path("substrate") / name
        names.update(str(crate / file) for file in ("Cargo.toml", "Cargo.lock"))
        for directory in ("src", "examples", "tests"):
            names.update(str(path.relative_to(root))
                         for path in (root / crate / directory).rglob("*.rs"))
    names.update(str(path.relative_to(root)) for path in (root / "substrate/clients").glob("*.py"))
    vendor = root / "substrate/sdk-node/vendor"
    for crate in ("libp2p-dns", "libp2p-mdns"):
        names.add(str((vendor / crate / "Cargo.toml").relative_to(root)))
        for directory in ("src", "tests"):
            names.update(str(path.relative_to(root)) for path in (vendor / crate / directory).rglob("*.rs"))
    names.update(str((vendor / name).relative_to(root)) for name in ("UPSTREAM.md", "LICENSE-libp2p"))
    return sorted(names)


def write_archive(output, root):
    records = []
    with output.open("xb") as stream, gzip.GzipFile(filename="", mode="wb", fileobj=stream, mtime=0) as zipped:
        with tarfile.open(fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for name in source_files(root):
                file = root / name
                if file.resolve() != file or not file.is_file():
                    raise ValueError("Expected a regular source file: " + name)
                content = file.read_bytes()
                digest = hashlib.sha256(content).hexdigest()
                records.append(f"{digest}  {name}\n")
                add_member(archive, name, content, bool(file.stat().st_mode & 0o111), prefix="silt-sdk")
            add_member(archive, "FILES.sha256", "".join(records).encode(), prefix="silt-sdk")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    destination = args.output.resolve()
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        a, b = [Path(temp) / name for name in ("first.tar.gz", "second.tar.gz")]
        write_archive(a, ROOT)
        write_archive(b, ROOT)
        data = a.read_bytes()
        if data != b.read_bytes():
            raise ValueError("The source inputs changed while building the archive")
        with destination.open("xb") as archive:
            archive.write(data)
    print(hashlib.sha256(data).hexdigest(), destination.name)


if __name__ == "__main__":
    main()
