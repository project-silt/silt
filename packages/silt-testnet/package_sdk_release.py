"""Bind a clean Git revision, its tested Docker image and completed acceptance run."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from urllib.parse import urlsplit

from build_package import ROOT, build_revision, public_source_name

sys.path.insert(0, str(ROOT / "substrate" / "localnet"))
from sdk_checkpoints import verify_workload_checkpoint


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read(*command):
    return subprocess.check_output(command, cwd=ROOT)


def check(condition, message):
    if not condition:
        raise ValueError(message)


def plain_git_remote(value):
    if not isinstance(value, str) or re.search(r"[\s\\?#\x00-\x1f\x7f]", value):
        return False
    if "://" not in value:
        # Common scp-style Git remotes; exclude file URLs and Windows drives.
        return bool(re.fullmatch(r"(?!(?:file|[a-z]):)(?:git@)?[\w.-]+:[^:]+", value, re.I))
    try:
        url = urlsplit(value)
        return (url.scheme in {"http", "https", "git", "ssh"} and bool(url.hostname)
                and bool(url.path.strip("/")) and url.password is None
                and (url.username is None or (url.scheme == "ssh" and url.username == "git")))
    except ValueError:
        return False


def check_git_origins(node, parent=None):
    if isinstance(node, list):
        for item in node:
            check_git_origins(item)
    elif isinstance(node, dict):
        for key, value in node.items():
            if key in ("vcs:source", "org.opencontainers.image.source") or (parent, key) == ("vcs", "source"):
                check(value in (None, "") or plain_git_remote(value),
                      "unsafe Git origin in exported image metadata; rebuild with the operator instructions")
            else:
                check_git_origins(value, key)


def verify_image_origins(path):
    with tarfile.open(path, "r:") as archive:
        # docker save supplies a legacy manifest and may also include an OCI index
        # pointing at separate BuildKit provenance blobs outside the image layers.
        legacy = json.load(archive.extractfile("manifest.json"))
        pending = [entry["Config"] for entry in legacy]
        if "index.json" in archive.getnames():
            pending.append("index.json")
        seen = set()
        while pending:
            name = pending.pop()
            if name in seen:
                continue
            seen.add(name)
            doc = json.load(archive.extractfile(name))
            check_git_origins(doc)
            for field in ("config", "manifests", "layers", "blobs"):
                entries = doc.get(field, [])
                for item in entries if isinstance(entries, list) else [entries]:
                    if item.get("mediaType", "").endswith(("+json", ".json")):
                        algorithm, digest = item["digest"].split(":", 1)
                        pending.append(f"blobs/{algorithm}/{digest}")


def verify_source(archive, revision):
    with tarfile.open(archive, "r:gz") as tar:
        base = "silt-sdk-testnet/"
        members = tar.getmembers()
        check(all(m.isfile() and m.name.startswith(base) and public_source_name(m.name[len(base):])
                  for m in members), "unexpected source archive member")
        manifest = tar.extractfile(base + "FILES.sha256").read().decode().splitlines()
        expected = {}
        for line in manifest:
            digest, name = line.split("  ", 1)
            check(name not in expected, "duplicate source inventory entry")
            expected[name] = digest
        names = [member.name for member in members]
        check(len(names) == len(set(names)) and
              set(names) == {base + name for name in [*expected, "FILES.sha256"]},
              "unexpected source archive members")
        for name, digest in expected.items():
            check(hashlib.sha256(tar.extractfile(base + name).read()).hexdigest() == digest,
                  "source inventory mismatch: " + name)
        check(tar.extractfile(base + "SOURCE_COMMIT").read().decode().strip() == revision,
              "source archive names a different revision")
        return len(expected)


def read_acceptance(path):
    data = path.read_bytes()
    receipt = json.loads(data)
    check(receipt.get("complete") is True and "diagnostic_workload_sources" not in receipt,
          "a complete run using only the packaged clients is required")
    verify_workload_checkpoint(receipt)
    return data, receipt


def check_paired_runs(primary, live):
    check(primary["partition"].get("mining_during_reconnect") is False and
          live["partition"].get("mining_during_reconnect") is True,
          "one controlled and one live-miner rehearsal are required")
    for key in ("image", "image_binaries", "parameters_sha256", "raw_spec_sha256", "genesis"):
        check(primary[key] == live[key], "rehearsals differ in " + key)
    check(set(primary["accounts"]).isdisjoint(live["accounts"]),
          "the second rehearsal must use independent operator keys")


def package(image, acceptance, output, rebuild=None, live_acceptance=None):
    check(not output.exists(), "select a new release directory")
    acceptance_data, result = read_acceptance(acceptance)
    if live_acceptance:
        live_data, live = read_acceptance(live_acceptance)
        check_paired_runs(result, live)
    check(not read("git", "status", "--porcelain"), "package from a clean checkout")
    commit = read("git", "rev-parse", "HEAD").decode().strip()
    info = json.loads(read("docker", "image", "inspect", image))[0]
    check(info["Id"] == result["image"] and
          info["Config"]["Labels"]["org.opencontainers.image.revision"] == commit,
          "the accepted image or its recorded Git revision differs")
    spec = ROOT / "packages/silt-testnet/sdk-testnet-spec.json"
    check(sha256(spec) == result["parameters_sha256"], "the accepted parameters differ")
    binary_paths = ("/usr/local/bin/silt-sdk-node", "/usr/local/bin/silt-wallet",
                    "/usr/local/bin/silt-custody", "/usr/local/share/silt/runtime.wasm")
    offline = ["docker", "run", "--rm", "--network", "none"]
    digests = read(*offline, info["Id"], "sha256sum", *binary_paths).decode().splitlines()
    check(digests == result["image_binaries"], "executables differ from acceptance evidence")
    spec_command = [*offline, "--mount", f"type=bind,source={spec},target=/parameters,readonly",
                    info["Id"], "silt-sdk-node", "build-spec", "--parameters", "/parameters",
                    "--runtime-wasm", binary_paths[-1]]
    if rebuild:
        rebuilt = json.loads(read("docker", "image", "inspect", rebuild))[0]
        check(rebuilt["Config"]["Labels"]["org.opencontainers.image.revision"] == commit,
              "comparison image was built from another revision")
        check(read(*offline, rebuilt["Id"], "sha256sum", *binary_paths).decode().splitlines() == digests,
              "fresh source build differs from one or more accepted executables or Wasm")
        second_spec = [rebuilt["Id"] if item == info["Id"] else item for item in spec_command]
        check(hashlib.sha256(read(*second_spec)).hexdigest() == result["raw_spec_sha256"],
              "fresh source build generates a different raw genesis")
    output.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=output.parent) as temporary:
        scratch = Path(temporary)
        bundle = scratch / "bundle"
        bundle.mkdir()
        source = bundle / "silt-sdk-testnet-source.tar.gz"
        build_revision(source, commit)
        second = scratch / "repeat.tar.gz"
        build_revision(second, commit)
        check(sha256(source) == sha256(second), "source packages differ")
        files = verify_source(source, commit)
        raw = bundle / "silt-raw.json"
        raw.write_bytes(read(*spec_command))
        check(sha256(raw) == result["raw_spec_sha256"] and raw.read_bytes() == read(*spec_command),
              "generated genesis differs from the accepted raw specification")
        image_file = bundle / f'silt-sdk-testnet-{info["Os"]}-{info["Architecture"]}.docker.tar'
        subprocess.run(["docker", "image", "save", "--output", image_file, image], check=True)
        verify_image_origins(image_file)
        loaded = read("docker", "image", "load", "--input", image_file).decode()
        check(any(line == f"Loaded image: {image}" for line in loaded.splitlines()) and
              json.loads(read("docker", "image", "inspect", image))[0]["Id"] == info["Id"],
              "reloading the exported image did not reproduce the accepted image")
        (bundle / "acceptance.json").write_bytes(acceptance_data)
        release = {"source_commit": commit, "source_inventory_files": files,
                   "source_package_reproduced": True, "raw_spec_reproduced": True,
                   "platform": f'{info["Os"]}/{info["Architecture"]}', "image_tag": image,
                   "image_id": info["Id"], "exported_image_reloaded": True,
                   "binary_sha256": {name: value for value, name in (line.split("  ") for line in digests)},
                   "genesis_hash": result["genesis"], "finalized": result["final"]}
        if rebuild:
            release["rebuild_image_id"] = rebuilt["Id"]
            release["rebuild_payloads_and_raw_spec_identical"] = True
        if live_acceptance:
            (bundle / "live-mining-acceptance.json").write_bytes(live_data)
            release["live_reconnect_finalized"] = live["final"]
            release["live_reconnect_selected_observed_terminal"] = live["handoff"]["selected_observed_terminal"]
        (bundle / "release.json").write_text(json.dumps(release, indent=2) + "\n")
        checks = "".join(f"{sha256(path)}  {path.name}\n" for path in sorted(bundle.iterdir()))
        (bundle / "SHA256SUMS").write_text(checks)
        bundle.rename(output)
    print(output / "SHA256SUMS")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="tested local image tag")
    parser.add_argument("--acceptance", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--rebuild-image", help="compare all payloads with an independent build")
    parser.add_argument("--live-acceptance", type=Path,
                        help="include a separate complete run with mining active through reconnection")
    args = parser.parse_args()
    package(args.image, args.acceptance.resolve(), args.output.resolve(), args.rebuild_image,
            args.live_acceptance)
