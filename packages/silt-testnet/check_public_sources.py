"""Check prospective Git files and reachable history before publishing Silt.

Set SILT_PRIVACY_TERMS to extra newline-separated private strings if needed.
Reports identify a file or object and the class of match, never the matched text.
Ignored local state is outside this check. Supply finished public build artifacts
with --distribution to check them in addition to Git.
"""
import argparse
import collections
import getpass
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import zipfile

from build_package import ROOT, public_source_name

LIMIT = 128 * 1024 * 1024
PATTERNS = {
    "private key PEM": re.compile(rb"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----\s+[A-Za-z0-9+/=]{16}"),
    "hosted credential": re.compile(rb"(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,}|xox[baprs]-[0-9]{8,}-[A-Za-z0-9-]{20,})"),
}


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def private_terms():
    values = [str(Path.home()), getpass.getuser(), *os.environ.get("SILT_PRIVACY_TERMS", "").splitlines()]
    try:
        import pwd
        values.append(pwd.getpwuid(os.getuid()).pw_gecos.split(",")[0])
    except (ImportError, KeyError):
        pass
    return [s.strip().lower().encode() for s in values if len(s.strip()) >= 5]


class Review:
    def __init__(self):
        self.terms = private_terms()
        self.findings = []
        self.seen = set()
        self.counts = collections.Counter()

    def check_bytes(self, data, where):
        lowered = data.lower()
        if any(needle in lowered for needle in self.terms):
            self.finding(where, "operator identity marker")
        for category, pattern in PATTERNS.items():
            if pattern.search(data):
                self.finding(where, category)

    def check_member_name(self, name, where):
        if not public_source_name(name.rstrip("/")):
            self.finding(where, "operator-only or invalid archive filename")

    def check_tree(self, data, where):
        # cat-file returns raw SHA bytes after each NUL-terminated tree entry.
        width = len(where.removeprefix("git:")) // 2
        position = 0
        while position < len(data):
            end = data.index(b"\0", position)
            _, name = data[position:end].split(b" ", 1)
            if not public_source_name(os.fsdecode(name)):
                self.finding(where, "operator-only or invalid historical filename")
            position = end + 1 + width

    def finding(self, where, category):
        # The location itself may contain the private marker.
        label = where
        if any(term in where.lower().encode() for term in self.terms) or any(
            pattern.search(where.encode()) for pattern in PATTERNS.values()
        ):
            label = "redacted location " + hashlib.sha256(where.encode()).hexdigest()[:12]
        self.findings.append({"location": label, "category": category})

    def inspect(self, data, where, depth=0):
        digest = hashlib.sha256(data).digest()
        if digest in self.seen:
            return
        self.seen.add(digest)
        self.check_bytes(data, where)
        if not (data.startswith((b"\x1f\x8b", b"PK\x03\x04")) or data[257:262] == b"ustar"):
            return
        if depth >= 6:
            self.finding(where, "nested archive needs manual inspection")
            return
        self.counts["distinct_archives"] += 1
        reader = io.BytesIO(data)
        try:
            if data.startswith(b"\x1f\x8b"):
                with gzip.GzipFile(fileobj=reader) as stream:
                    self.read_member(stream, where + " [gzip contents]", depth)
                return
            if data.startswith(b"PK\x03\x04"):
                with zipfile.ZipFile(reader) as archive:
                    self.check_bytes(archive.comment, where)
                    if sum(x.file_size for x in archive.infolist()) > LIMIT:
                        self.finding(where, "large zip needs manual inspection")
                        return
                    for item in archive.infolist():
                        self.check_bytes(item.filename.encode() + item.comment, where)
                        self.check_member_name(item.filename, where)
                        if not item.is_dir():
                            with archive.open(item) as stream:
                                self.read_member(stream, where + " :: " + item.filename, depth)
                return
            with tarfile.open(fileobj=reader, mode="r:") as archive:
                for item in archive:
                    meta = [item.name, item.linkname, item.uname, item.gname, *item.pax_headers.values()]
                    self.check_bytes("\n".join(meta).encode(), where)
                    if not (item.isdir() and item.name in (".", "./")):
                        self.check_member_name(item.name.removeprefix("./"), where)
                    if item.isfile():
                        with archive.extractfile(item) as stream:
                            self.read_member(stream, where + " :: " + item.name, depth)
        except (EOFError, OSError, ValueError, tarfile.TarError, zipfile.BadZipFile, RuntimeError):
            self.finding(where, "unreadable archive needs manual inspection")

    def read_member(self, reader, where, depth):
        data = reader.read(LIMIT + 1)
        if len(data) > LIMIT:
            self.finding(where, "large archive member needs manual inspection")
            return
        self.inspect(data, where, depth + 1)

    def distribution(self, entry):
        if entry.is_symlink() or not entry.exists():
            raise ValueError("Choose an existing release file or distribution directory")
        paths = sorted(entry.rglob("*")) if entry.is_dir() else [entry]
        for path in paths:
            name = path.relative_to(entry.parent).as_posix()
            if path.is_symlink():
                self.finding(name, "distribution contains symlink")
                continue
            if path.is_file():
                self.check_member_name(name, name)
                self.check_bytes(os.fsencode(name), name)
                self.counts["distribution_files"] += 1
                if path.stat().st_size > LIMIT:
                    self.finding(name, "large distribution file needs manual inspection")
                else:
                    self.inspect(path.read_bytes(), name)

    def run(self, distributions=()):
        names = set(git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split(b"\0")) - {b""}
        for entry in sorted(names):
            name = os.fsdecode(entry)
            self.check_bytes(entry, name)
            if not public_source_name(name):
                self.finding(name, "operator-only or invalid filename")
                continue
            path = ROOT / name
            if path.is_symlink():
                self.inspect(os.fsencode(os.readlink(path)), name)
            elif path.is_file():
                self.counts["working_files"] += 1
                if path.stat().st_size > LIMIT:
                    self.finding(name, "large working file needs manual inspection")
                else:
                    self.inspect(path.read_bytes(), name)

        objects = git("rev-list", "--objects", "--all", "--no-object-names").splitlines()
        with subprocess.Popen(["git", "cat-file", "--batch"], cwd=ROOT, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as process:
            for oid in objects:
                process.stdin.write(oid + b"\n")
                process.stdin.flush()
                _, kind, size = process.stdout.readline().split()
                length = int(size)
                if length > LIMIT:
                    self.finding(oid.decode(), "large Git object needs manual inspection")
                    remaining = length
                    while remaining:
                        chunk = process.stdout.read(min(remaining, 1024 * 1024))
                        if not chunk:
                            raise ValueError("Incomplete large Git object")
                        remaining -= len(chunk)
                else:
                    data = process.stdout.read(length)
                    self.counts["git_" + kind.decode()] += 1
                    label = "git:" + oid.decode()
                    if kind == b"tree":
                        self.check_tree(data, label)
                    self.inspect(data, label)
                if process.stdout.read(1) != b"\n":
                    raise ValueError("Incomplete Git object")
            process.stdin.close()
        if process.returncode:
            raise ValueError("Incomplete Git inventory")
        for path in distributions:
            self.distribution(path)
        return {"scope": "prospective working files, objects reachable from all local Git refs and requested distributions",
                "counts": dict(self.counts), "findings": self.findings}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--distribution", type=Path, action="append", default=[],
                        help="also scan this public build file or directory (repeatable)")
    result = Review().run(parser.parse_args().distribution)
    print(json.dumps(result, indent=2))
    raise SystemExit(bool(result["findings"]))
