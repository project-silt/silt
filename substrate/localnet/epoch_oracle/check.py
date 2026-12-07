#!/usr/bin/env python3
"""Run the Silt subnet-scoring comparison against pinned upstream Rust source."""
import argparse
import hashlib
import io
import re
import shutil
import subprocess
import tarfile
import tempfile
from pathlib import Path

SUBTENSOR = "24e1fc7b12ea7ce9d390925dac602ba961997824"
FIXED = "d5f70362f2e05b5f33fb51cd7baa825323e4e6c5"
FIXED_ARCHIVE_SHA = "4b7b43aa344354f4ec5357648823756370abf9ab38d2f64f9a953aa83cefdfc9"
TYPENUM_SHA = "9cd64d3efe988228b8496698197ee60cfbfcedbf226961300e559870c1a3e8e0"
HERE = Path(__file__).resolve().parent
MATH = """get_safe sum clamp_value exp_safe u16_proportion_to_fixed inplace_normalize
inplace_normalize_64 inplace_row_normalize_sparse weighted_median weighted_median_col_sparse
col_clip_sparse matmul_sparse interpolate_sparse mat_ema_sparse mat_ema_alpha_sparse
inplace_col_normalize_sparse mat_vec_mul_sparse row_sum_sparse vec_mul is_zero
inplace_normalize_using_sum fixed_to_u16 fixed_proportion_to_u16""".split()


def git(checkout, *arguments):
    return subprocess.check_output(["git", "-C", str(checkout), *arguments])


def require_pin(checkout, commit):
    if git(checkout, "rev-parse", "HEAD").decode().strip() != commit:
        raise ValueError(f"{checkout} must be checked out at {commit}")


def function(source, name):
    """Extract one complete definition from these pinned files. Preserve the function body."""
    start = re.search(rf"^[ \t]*(?:pub(?:\(crate\))? )?fn {name}\b", source, re.M)
    if start is None:
        raise ValueError(f"missing function {name}")
    opening = source.index("{", start.end())
    depth = 0
    for i in range(opening, len(source)):
        depth += (source[i] == "{") - (source[i] == "}")
        if depth == 0:
            return source[start.start():i + 1]
    raise ValueError(f"unterminated definition {name}")


def extract_archive(archive, target, strip_root=False):
    # Only regular source files are needed. Omit directories, symlinks and metadata.
    for item in archive:
        if not item.isfile():
            continue
        parts = Path(item.name).parts
        if not parts or Path(item.name).is_absolute() or ".." in parts:
            raise ValueError(f"invalid archive path {item.name}")
        if strip_root:
            parts = parts[1:]
        output = target.joinpath(*parts)
        output.parent.mkdir(exist_ok=True, parents=True)
        with archive.extractfile(item) as source, output.open("wb") as destination:
            shutil.copyfileobj(source, destination)


def checked_tar(path, digest, destination):
    content = path.read_bytes()
    if hashlib.sha256(content).hexdigest() != digest:
        raise ValueError(f"unexpected SHA-256 for {path}")
    with tarfile.open(fileobj=io.BytesIO(content), mode="r:gz") as archive:
        extract_archive(archive, destination, strip_root=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--subtensor", type=Path, required=True, help=f"Subtensor checkout at {SUBTENSOR}")
    parser.add_argument("--fixed", type=Path, required=True,
                        help=f"substrate-fixed checkout at {FIXED}, or its pinned GitHub source tar.gz")
    parser.add_argument("--silt", type=Path, default=HERE.parents[2], help="Silt source checkout")
    parser.add_argument("--typenum-crate", type=Path, help="local, checksum-verified substrate-typenum 1.17.0 crate")
    parser.add_argument("--offline", action="store_true", help="use only already cached Cargo dependencies")
    args = parser.parse_args()

    require_pin(args.subtensor, SUBTENSOR)
    def upstream(path):
        return git(args.subtensor, "show", f"{SUBTENSOR}:pallets/subtensor/src/{path}").decode()
    math = upstream("epoch/math.rs")
    epoch = upstream("epoch/run_epoch.rs")
    null = upstream("epoch/null_epoch.rs")
    commission = (args.silt / "substrate/runtime/src/delegation.rs").read_text()
    with tempfile.TemporaryDirectory(prefix="silt-epoch-oracle.") as directory:
        work = Path(directory)
        if args.fixed.is_dir():
            require_pin(args.fixed, FIXED)
            archive_bytes = git(args.fixed, "archive", "--format=tar", FIXED)
            with tarfile.open(fileobj=io.BytesIO(archive_bytes)) as archive:
                extract_archive(archive, work / "fixed")
        else:
            checked_tar(args.fixed, FIXED_ARCHIVE_SHA, work / "fixed")
        manifest = """[package]
name="silt-epoch-oracle"
version="0.1.0"
edition="2024"
[dependencies]
substrate-fixed={path="fixed"}
substrate-typenum="=1.17.0"
primitive-types="=0.13.1"
log="0.4"
"""
        if args.typenum_crate:
            checked_tar(args.typenum_crate, TYPENUM_SHA, work / "typenum")
            manifest += '\n[patch.crates-io]\nsubstrate-typenum={path="typenum"}\n'
        (work / "Cargo.toml").write_text(manifest)
        src = work / "src"
        src.mkdir()
        shutil.copyfile(HERE / "compare.rs", src / "main.rs")
        shutil.copyfile(args.silt / "substrate/runtime/src/epochs/scoring.rs", src / "scoring.rs")
        (src / "commission.rs").write_text(function(commission, "commission_grains"))
        definitions = [function(math, name) for name in MATH]
        definitions += [function(epoch, name) for name in ("alpha_sigmoid", "apportion_units", "null_validator_winner")]
        definitions.append(function(null, "apportion_equal_units"))
        end = epoch.index("// Displayed proportions never feed back into Null emission amounts.")
        start = epoch.rindex("// Compute normalized emission scores.", 0, end)
        definitions.append("""pub fn display_emission(incentive: Vec<I32F32>, dividends: Vec<I32F32>,
            stake: Vec<I32F32>, active_stake: Vec<I32F32>, rao_emission: u64) -> Vec<u64> {
            """ + epoch[start:end] + "combined_emission\n}")
        (src / "upstream.rs").write_text("\n\n".join(definitions))
        cmd = ["cargo", "run", "--quiet"]
        if args.offline:
            cmd.append("--offline")
        subprocess.run(cmd, cwd=work, check=True)


if __name__ == "__main__":
    main()
