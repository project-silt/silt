"""Wrap the verified release directory and its quick-start into one portable archive."""
import argparse
import gzip
import hashlib
import os
from pathlib import Path
import re
import tarfile
from tempfile import TemporaryDirectory


def package(bundle, output):
    guide = Path(__file__).with_name("START.md")
    manifest = bundle / "SHA256SUMS"
    if not manifest.is_file() or manifest.is_symlink():
        raise ValueError("expected a release manifest")
    inventory = manifest.read_bytes()
    expected = {}
    for line in inventory.decode("ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9][A-Za-z0-9._-]*)", line)
        if not match:
            raise ValueError("invalid release manifest entry")
        digest, name = match.groups()
        if name in expected or name in (guide.name, manifest.name):
            raise ValueError("duplicate or reserved release member: " + name)
        expected[name] = digest
    if not expected:
        raise ValueError("empty release manifest")
    expected[manifest.name] = hashlib.sha256(inventory).hexdigest()
    payloads = [guide, *(bundle / name for name in expected)]
    if not all(path.is_file() and not path.is_symlink() for path in payloads):
        raise ValueError("missing or non-regular release member")

    with TemporaryDirectory(dir=output.parent) as directory:
        staged = Path(directory) / "operators.tar.gz"
        with staged.open("xb") as stream:
            with gzip.GzipFile(filename="", mode="wb", fileobj=stream, mtime=0) as zipped:
                with tarfile.open(fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                    for path in sorted(payloads, key=lambda p: p.name):
                        member = tarfile.TarInfo("silt-sdk-testnet-rc1/" + path.name)
                        member.size = path.stat().st_size
                        member.mode = 0o644
                        with path.open("rb") as data:
                            archive.addfile(member, data)
        # Check the bytes a recipient would extract before exposing the finished kit.
        with tarfile.open(staged, "r|gz") as archive:
            for member in archive:
                name = Path(member.name).name
                if name in expected:
                    digest = hashlib.sha256()
                    with archive.extractfile(member) as data:
                        for chunk in iter(lambda: data.read(1024 * 1024), b""):
                            digest.update(chunk)
                    if digest.hexdigest() != expected[name]:
                        raise ValueError("release checksum mismatch: " + name)
        os.link(staged, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    package(options.bundle, options.output)
