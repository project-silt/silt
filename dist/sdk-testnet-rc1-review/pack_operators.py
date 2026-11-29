"""Wrap the verified release directory and its quick-start into one portable archive."""
import argparse
import gzip
from pathlib import Path
import tarfile


def package(bundle, output):
    guide = Path(__file__).with_name("START.md")
    payloads = [guide, *bundle.iterdir()]
    names = [p.name for p in payloads]
    if len(names) != len(set(names)) or not all(p.is_file() and not p.is_symlink() for p in payloads):
        raise ValueError("unexpected release members")
    with output.open("xb") as stream:
        with gzip.GzipFile(filename="", mode="wb", fileobj=stream, mtime=0) as zipped:
            with tarfile.open(fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for path in sorted(payloads, key=lambda p: p.name):
                    member = tarfile.TarInfo("silt-sdk-testnet-rc1/" + path.name)
                    member.size = path.stat().st_size
                    member.mode = 0o644
                    with path.open("rb") as data:
                        archive.addfile(member, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    package(options.bundle, options.output)
