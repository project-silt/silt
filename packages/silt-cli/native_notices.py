"""Collect notices from the locked macOS wallet build and its Rust standard library."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile

HERE = Path(__file__).resolve().parent
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE_NAME = re.compile(r"^(?:LICEN[CS]E|COPYING|NOTICE|UNLICENSE|AUTHORS|COPYRIGHT|PATENTS|THIRD[-_]?PARTY)(?:$|[^a-z])", re.I)
HEADER = re.compile(r"^(?://[!/]*|/\*+|\*|#|!)?\s*(?:SPDX-FileCopyrightText:|Copyright(?:\s*\(c\)|\s*©|\s+[0-9])).{1,480}$", re.I)
# Exact upstream texts for releases whose crates.io archives omit their repository license.
EXTRA = {
    ("Inflector", "0.11.4"): ("Inflector-0.11.4.txt", "whatisinternet/inflector/blob/a4a95eac75043f4bffb127c7c8ec886b5b106053/LICENSE.md"),
    ("aquamarine", "0.5.0"): ("aquamarine-0.5.0.txt", "mersinvald/aquamarine/blob/df2afd82731aabc0835237e1e57b48d09f986df7/LICENSE"),
    ("blake2b_simd", "1.0.5"): ("blake2b_simd-1.0.5.txt", "oconnor663/blake2_simd/blob/47714dc3c424e82213d7f2eb4a833e3843017be5/LICENSE"),
    ("include_dir", "0.7.4"): ("include_dir-0.7.4.txt", "Michael-F-Bryan/include_dir/blob/d742c6fffce99ee89da91b934e7ce6fb2a82680c/LICENSE"),
    ("include_dir_macros", "0.7.4"): ("include_dir-0.7.4.txt", "Michael-F-Bryan/include_dir/blob/d742c6fffce99ee89da91b934e7ce6fb2a82680c/LICENSE"),
}


def text_digest(data):
    return hashlib.sha256(data).hexdigest()


def lock_checksums(lock):
    result = {}
    for entry in lock.read_text().split("[[package]]")[1:]:
        fields = dict(re.findall(r'^(name|source|version|checksum) = "([^"]+)"$', entry, re.M))
        if fields.get("source") == REGISTRY:
            result[fields["name"], fields["version"]] = fields["checksum"]
    return result


def registry_packages(manifest, target="aarch64-apple-darwin"):
    command = [os.environ.get("CARGO", "cargo"), "metadata", "--offline", "--locked", "--format-version", "1",
               "--filter-platform", target, "--manifest-path", str(manifest)]
    metadata = json.loads(subprocess.check_output(command))
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    pending = [metadata["resolve"]["root"]]
    selected = set()
    while pending:
        ident = pending.pop()
        if ident in selected:
            continue
        selected.add(ident)
        for dep in nodes[ident]["deps"]:
            if any(edge["kind"] in (None, "build") for edge in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    packages = []
    for p in metadata["packages"]:
        if p["id"] not in selected:
            continue
        if p["source"] is None and p["name"] in {"silt-wallet", "silt-runtime", "silt-consensus", "silt-election"}:
            continue
        if p["source"] != REGISTRY:
            raise ValueError(f"Review the source distribution of {p['name']} before packaging")
        packages.append(p)
    return sorted(packages, key=lambda p: (p["name"], p["version"]))


def read_archive(package, checksum):
    directory = Path(package["manifest_path"]).parent
    archive = directory.parents[2] / "cache" / directory.parent.name / (directory.name + ".crate")
    if text_digest(archive.read_bytes()) != checksum:
        raise ValueError(f"Registry archive differs from Cargo.lock for {directory.name}")
    texts, headers = {}, set()
    with tarfile.open(archive, "r:gz") as crate:
        for member in crate:
            if not member.isfile():
                continue
            rel = Path(member.name).relative_to(directory.name)
            if NOTICE_NAME.match(rel.name) or str(rel) == package["license_file"]:
                texts[str(rel)] = crate.extractfile(member).read()
            elif rel.suffix.lower() in (".rs", ".c", ".h", ".s", ".cpp"):
                # Retain source-header credits even where the crate omitted a separate notice.
                header = crate.extractfile(member).read(8192).decode("utf-8", errors="replace")
                for line in header.splitlines():
                    if HEADER.match(line.strip()):
                        headers.add(line.strip())
    return texts, sorted(headers)


def build_native_notices(root, destination, standard_library=None, target="aarch64-apple-darwin"):
    manifest = root / "substrate/clients/wallet/Cargo.toml"
    checksums = lock_checksums(manifest.with_name("Cargo.lock"))
    packages = registry_packages(manifest, target)
    rustc = os.environ.get("RUSTC", "rustc")
    rust_version = subprocess.check_output([rustc, "--version"], text=True).strip()
    if standard_library is None:
        sysroot = Path(subprocess.check_output([rustc, "--print", "sysroot"], text=True).strip())
        standard_library = sysroot / "share/doc/rust/COPYRIGHT-library.html"
    if not standard_library.is_file() or b"Copyright notices for The Rust Standard Library" not in standard_library.read_bytes()[:4096]:
        raise ValueError("Supply --rust-library-notices from the matching Rust compiler's share/doc/rust/COPYRIGHT-library.html")
    destination.mkdir()
    shutil.copyfile(standard_library, destination / "Rust-standard-library.html")
    entries, unique = [], {}
    apache = (root / "LICENSE").read_bytes()
    for p in packages:
        key = (p["name"], p["version"])
        checksum = checksums[key]
        texts, credits = read_archive(p, checksum)
        expression = p["license"] or ""
        if not texts:
            if key in EXTRA:
                filename, url = EXTRA[key]
                texts["https://github.com/" + url] = (HERE / "licenses" / filename).read_bytes()
            elif key == ("getrandom_or_panic", "0.0.3"):
                # This pinned repository and archive declare BSD-3-Clause and contain no copyright line.
                texts["BSD-3-Clause (declared terms, SPDX license-list-data v3.27.0)"] = (HERE / "licenses/BSD-3-Clause-terms.txt").read_bytes()
            elif key == ("bitcoin_hashes", "0.14.101"):
                texts["CC0-1.0 (declared terms)"] = (HERE / "licenses/CC0-1.0.txt").read_bytes()
            elif re.fullmatch(r"[\w.-]+(?:\s*(?:OR|/)\s*[\w.-]+)*", expression) and "Apache-2.0" in re.split(r"\s*(?:OR|/)\s*", expression):
                texts["Apache-2.0 (declared license option)"] = apache
            else:
                raise ValueError(f"Review missing license texts for {key}")
        record = dict(name=p["name"], version=p["version"], cratesIoSHA256=checksum,
                      source=f"https://crates.io/crates/{p['name']}/{p['version']}",
                      declaredLicense=expression, authors=p["authors"], copyrightHeaders=credits, notices={})
        for name, data in sorted(texts.items()):
            digest = text_digest(data)
            record["notices"][name] = "texts/" + digest + ".txt"
            unique[digest] = data
        entries.append(record)
    texts_dir = destination / "texts"
    texts_dir.mkdir()
    for digest, data in unique.items():
        (texts_dir / (digest + ".txt")).write_bytes(data)
    index = dict(scope=f"Locked native wallet dependencies for {target}, including build tools.",
                 rust=rust_version, standardLibrary="Rust-standard-library.html", packages=entries)
    (destination / "index.json").write_text(json.dumps(index, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
