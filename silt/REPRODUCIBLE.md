# Reproducible runtime builds

Status: recipe in `silt/repro/`, proven on Dec 11, 2026 (section 4). The canonical build
platform is **linux/amd64**, native or emulated on Apple silicon, as with srtool. The recipe is
binding from now on. Every runtime release (testnet rc and mainnet) is built with this recipe. The next testnet
`set_code` puts a reproducible `:code` on the testnet as the rehearsal.

The v2 migration asks every verifier to build the runtime from source and compare the hash of
`:code` (`verify_v2.py --expected-code-sha256`, V2-MIGRATION.md section 10). That only works
if the runtime wasm builds bit-for-bit the same on any machine. This file says how, and why
an ordinary `cargo build` does not.

## 1. Build it

```
git checkout <the tagged commit>
silt/repro/build.sh --clean linux/amd64 ~/silt-out/  # the canonical platform (also the default)
cat ~/silt-out/SHA256SUMS
```

- The checkout must be clean: `build.sh` refuses to run if `git status --porcelain` shows
  anything, because an uncommitted or untracked file could change the wasm (RB-1).
- `build.sh` builds `git archive HEAD`, unpacked into a new directory outside the checkout, and
  never the working tree itself (RB-7). An ignored file, such as a `.cargo/config.toml`, is in
  no `git status` and could still change the wasm; the archive leaves out everything that isn't
  in the commit. The output directory defaults to `$TMPDIR/silt-runtime-out-<commit>`, and one
  inside the checkout is refused.
- `--clean` builds on new volumes named for the run (`silt-repro-cargo-<arch>-<run>`, and the
  same for `git` and `target`) and deletes them after a successful build, so nothing from an
  earlier build is reused (RB-2). Releases are always built with `--clean`.
  - If the run is killed part-way, for example by the memory cap, rerun with the
    `REPRO_RUN=<run>` that `build.sh` printed. It resumes on the same volumes.
  - Without `--clean`, `build.sh` reuses the fixed volumes `silt-repro-{cargo,git,target}-<arch>`.
    That's faster for development, but not a release build.

- You need Docker. That's all: the toolchain is in the image.
- Build on **linux/amd64**. On an Apple Silicon Mac, Docker Desktop runs it under emulation,
  with the x86_64 rustc and binaryen. It's slower (about 35 min from scratch) but gives the same
  bytes as a native x86_64 machine.
- linux/arm64 is **not** reproducible against amd64 (section 4, known limitation). An arm64
  build gives a hash that can't be compared with the published one.
- Memory: **3 GB is the minimum** for the build container, and **4 GB or more is
  recommended**.
  - **At 3 GB with `JOBS=1`, both rc11 release builds ran out of memory twice** (signal 9):
    first in the wasm build at `staging-xcm-executor`, then in the node step at
    `node-subtensor-runtime-blob` (the node's embedded runtime). Each finished after two
    resumes, with the published hashes.
  - **How to resume.** `build.sh` prints `clean run <RUN> (resume with REPRO_RUN=<RUN>)`
    at the start. If the build stops with exit 101 and `signal: 9, SIGKILL` in the log, run
    the same command again with that value, from the same clean checkout:
    ```
    REPRO_RUN=<RUN> REPRO_MEM=3g JOBS=1 silt/repro/build.sh --clean --vendor linux/amd64 ~/silt-out/ node
    ```
    It reuses that run's volumes (`silt-repro-{cargo,git,target}-<arch>-<RUN>`) and goes on
    from the crate that was killed. Repeat until it ends with exit 0. On success, `--clean`
    deletes those volumes. A resume doesn't change the output: the rc11 hashes came from
    resumed runs and match a separate build.
  - With more memory you avoid the resumes. Docker Desktop's own memory limit must be above
    `REPRO_MEM`.
- `JOBS` (default 2) sets cargo's parallelism. It does not change the output.
- Set `REPRO_MEM` to cap the container's memory.
- `SHA256SUMS` in the output directory lists two files:
  - `node_subtensor_runtime.compact.compressed.wasm`: the bytes stored under `:code`. Its
    sha256 is `--expected-code-sha256` and `params.runtime_code_sha256`.
  - `node_subtensor_runtime.compact.wasm`: the same before zstd compression.
- It also records what was built, on lines starting with `#` (`sha256sum -c` skips them):
  - the full commit;
  - the sha256 of `Cargo.lock`;
  - the wasm profile;
  - the architecture.
- `silt/repro/build.sh linux/amd64 ~/silt-out/ node` also builds `node-subtensor` in the same container.
  - The node embeds the runtime and writes it into a new chain's genesis `:code`.
  - `genesis.py build --node` therefore needs a node built this way. A node built elsewhere
    embeds a wasm built with other paths, and `genesis.py` refuses its `:code` against the
    pinned `runtime_code_sha256`.
  - The build checks that the node's runtime is byte-identical to the runtime-only build.
  - The node's `--version` shows the commit: `build.sh` passes it in as
    `SUBSTRATE_CLI_GIT_COMMIT_HASH` (11 characters), so it doesn't depend on whether the
    source is a clone, a worktree or an unpacked archive (RB-6).

## 2. Why ordinary builds differ

The runtime is built for `wasm32v1-none`. For that target, `core` and `alloc` are compiled
from the toolchain's `rust-src`, so their absolute source paths end up in the wasm as panic
locations. Our own crates and every dependency are compiled from absolute paths too:
- the checkout;
- `$CARGO_HOME/registry/src/…`;
- `$CARGO_HOME/git/checkouts/…`.

The wasm builder builds outside the workspace, so these paths are absolute, not relative.

Two of our own builds of the same commit gave different wasm:

| Build | Toolchain directory in the wasm | compressed wasm sha256 |
|---|---|---|
| rc9c amd64 (cross build, `RUSTUP_TOOLCHAIN=1.89.0`) | `/usr/local/rustup/toolchains/1.89.0-aarch64-unknown-linux-gnu` | `c056f4f1…` |
| rc9d arm64 (native, `rust-toolchain.toml` channel `1.89`) | `/usr/local/rustup/toolchains/1.89-aarch64-unknown-linux-gnu` | `6d443a6e…` |

- **Same in both:**
  - the rustc (1.89.0 29483883e);
  - the custom sections (`runtime_version`, `producers`, `target_features`);
  - every other embedded path.
- **Different:** only that directory name, in 22 strings. The changed lengths shift the data
  layout, so the code (about 30 KB) and every hash differ.
- **Also ruled out:**
  - the target directory: the wasm project path is not embedded;
  - features: both builds have `metadata-hash` on, and that hash is computed from the blob;
  - wasm-opt: its version is pinned by `Cargo.lock`;
  - C code: none is compiled into the wasm.
- **The same mechanism breaks any two machines** with:
  - a different host triple: the sysroot is `…-x86_64-…` vs `…-aarch64-…`;
  - a different checkout path;
  - a different `CARGO_HOME`;
  - a different toolchain name.

## 3. What the recipe pins

`silt/repro/Dockerfile` and `silt/repro/build-runtime.sh`:

| Input | Pinned to |
|---|---|
| Base image | `docker.io/library/rust:1.89.0-slim-bookworm@sha256:d7fc7de78bb8c1469933aeecbf801314d30d7d6e9f0578bba4cfa285bfa37fe6` (multi-arch index) |
| … linux/amd64 manifest | `sha256:294917190b5a3fed18d3303213943f40ec9b644b3cd6e5cdc8cd029334a770b3` |
| … linux/arm64/v8 manifest | `sha256:86e85c823cebcb7b63777a67441d4cf4e7b082738bf36962e21d13596177ee3b` |
| Rust toolchain | exactly `1.89.0` (rustc 1.89.0 29483883e 2025-08-04), `rust-src`, target `wasm32v1-none`; `RUSTUP_TOOLCHAIN=1.89.0` overrides the `1.89` channel in `rust-toolchain.toml` |
| C++ compiler for binaryen (wasm-opt) | g++ 12.2.0-14+deb12u1 from `snapshot.debian.org/archive/debian/20250908T000000Z` (the base image's date) |
| wasm-opt / binaryen | `wasm-opt` 0.116.1, `wasm-opt-sys` and `wasm-opt-cxx-sys` 0.116.0 (Cargo.lock) |
| zstd (compression of `:code`) | `zstd-sys` 2.0.16+zstd.1.5.7 (git `gztensor/zstd-sys` 01e299b6), `zstd-safe` 7.2.4 (git `gztensor/zstd-safe` 42cc34ef) and the crates.io `zstd` 0.12.4 / 0.11.2 lines (Cargo.lock) |
| Wasm builder | `substrate-wasm-builder` 27.0.0 from `RaoFoundation/polkadot-sdk` rev `cacb4310f20c7cac83eb3ccd8ed5a5ad4212608a` (Cargo.lock) |
| Every Rust dependency | `Cargo.lock`, built with `--locked`. At the proof commit its sha256 is `5edfd2faed83f53d4fa44069bd1a40b4dcc373f5dda84fcd18c4e29301dcf2d5` |
| Paths | source at `/build` (read-only), `CARGO_HOME=/cargo`, target `/target` |
| Path remapping | `WASM_BUILD_RUSTFLAGS="--remap-path-prefix=/build=/silt --remap-path-prefix=/cargo=/cargo --remap-path-prefix=<sysroot>=/rustc/1.89.0"`. The sysroot is `rustc --print sysroot`, which names the host triple, so both architectures write `/rustc/1.89.0`. The wasm builder appends `WASM_BUILD_RUSTFLAGS` to its own RUSTFLAGS (checked in its source at `cacb431`). |
| Wasm profile | `production` (`lto = true`, `codegen-units = 1`, from the workspace `Cargo.toml`), via `WASM_BUILD_TYPE=production`, as srtool does |
| Environment | `SOURCE_DATE_EPOCH=0`, `TZ=UTC`, `LC_ALL=C.UTF-8` |
| Features | the runtime's defaults: `std`, `metadata-hash` (CheckMetadataHash, chain `SILT`, 9 decimals) |

Volumes:
- Each platform has its own volumes, so an amd64 and an arm64 build never share files.
- Without `--clean`, the volumes of one platform (`silt-repro-cargo-<arch>`,
  `silt-repro-git-<arch>`, `silt-repro-target-<arch>`) are reused from build to build.
- With `--clean` (releases), every run gets new volumes, named for the run, and deletes them
  afterwards.

What a verifier matches (RB-4):
- The `silt-repro` image that `docker build` produces is **not** bit-reproducible: its layers
  carry the time they were built, so its digest differs on every machine.
- Verifiers therefore match the **inputs** in the table above: the base image digest, the
  Debian snapshot date, the toolchain version, `Cargo.lock` and the commit. They don't match
  the built image's digest.
- The release archive (section 5) keeps the exact image that built the release, in case one
  of the inputs stops being downloadable.

## 4. Proof (Dec 11, 2026)

The runtime source was the same in every run: commit `0ff55ca6b`, with the runtime unchanged
since rc9 (spec 502). "Clean" means the cargo and target volumes were deleted first.

| Run | Platform | Wasm profile | compressed wasm sha256 (`:code`) | compact wasm sha256 |
|---|---|---|---|---|
| P1 | linux/amd64 (emulated) | production | `b45d927eeed43ab689c1731650f27ec58ef219e779b20fa16a95b7b49e75fb4f` | `a659b9ec1efb8430e0fc3f421e0783d4327b738790c6390d2ab1492e0eb31b60` |
| P2, clean | linux/amd64 (emulated) | production | `b45d927eeed43ab689c1731650f27ec58ef219e779b20fa16a95b7b49e75fb4f` | `a659b9ec1efb8430e0fc3f421e0783d4327b738790c6390d2ab1492e0eb31b60` |
| P3 | linux/arm64 (native) | production | `e9d5114e939a6f0cc30e091103ae44ea4537e919d9528d085b1f4e97530505af` | `c58e0b2196915550a011e539a2e0c77c7b85816e29b18e5d11604c25d950c8a3` |
| R1 | linux/arm64 (native) | release | `7915c4b0a40a4dee1fd8fc4790661df251754eb0c06c5ffd5228b4e97cca06f1` | `f2df11c5eaf9df4b0c9842bb2a326dc91a9f686ba9a786d842f70a7291e66061` |
| R2, clean | linux/arm64 (native) | release | `7915c4b0a40a4dee1fd8fc4790661df251754eb0c06c5ffd5228b4e97cca06f1` | `f2df11c5eaf9df4b0c9842bb2a326dc91a9f686ba9a786d842f70a7291e66061` |
| R3 | linux/amd64 (emulated) | release | `b0f0e63cbd0cb191af98a16311001f1a121b7cd01f838ac69ceb7f3b83306bb3` | `647b3fc301a0c62bbdbfb17140810d4d7d4d34063af779b56e53490015251846` |

- **Proven:** two linux/amd64 production builds, one from clean volumes, give the same
  `:code` (`b45d927e…`). This is the recipe.
- **Stable but not portable:** builds on one architecture repeat exactly (R1 = R2), but arm64
  and amd64 differ, with both the release and the production profile.
  - All of these are identical: the paths (only `/silt/…` and `/rustc/1.89.0/…`, with no host
    triple), the custom sections (`runtime_version`, `runtime_apis`, `producers`,
    `target_features`), the imports and the exports.
  - The code, data, function and name sections differ. The same storage-doc strings are
    placed in a different order.
  - So the compiler's output depends on the host architecture, through the host-built
    proc-macros or LLVM.
- **Known limitation:** arm64 hosts can't reproduce the published hash natively. They must
  build `linux/amd64` under emulation. Finding the arm64 cause is not required for the
  launch: srtool also fixes one platform.
- The testnet's current `:code` (`c056f4f1…`, built by the rc9 cross path without remapping)
  can't be reproduced with this recipe. The next testnet runtime, rc10, is the first
  reproducible `:code`: the rehearsal.

## 5. For releases

- Build the runtime with `silt/repro/build.sh --clean --vendor linux/amd64 ~/silt-out/`. For a new
  chain, also build the node by adding `node` at the end. Publish the commit and `SHA256SUMS`.
- `--vendor` writes two archives, so the release can be rebuilt even after a source it
  depends on goes offline (RB-5):
  - `silt-cargo-sources.tar.gz`: the build's cargo home, i.e. the registry cache and index
    and the git databases.
    - This includes the git forks: RaoFoundation/polkadot-sdk, and gztensor/zstd-sys and
      zstd-safe.
    - The tar is deterministic: sorted names, fixed times and owners, and gzip without a
      timestamp.
    - `cargo vendor` can't be used. This workspace takes `sp-crypto-hashing 0.1.0` from
      both crates.io and the polkadot-sdk git source, and cargo vendor can't hold both
      (found on rc10).
  - `silt-repro-image.tar.gz`: the exact build image, from `docker save`. It holds the
    toolchain from rustup and g++ from the Debian snapshot.
  - Both sha256s go into `SHA256SUMS`.
  - **Only the wasm and node hashes are reproducible. These two archive hashes are not.**
    The two rc11 builds gave different archive hashes from the same commit:
    - The sources archive: all 2,723 entries, including every `.crate`, were identical.
      But git packed polkadot-sdk differently (the same 451,029 objects in a different pack),
      and two crates.io index cache files changed (new versions were published between the
      builds).
    - The image archive: `--clean` rebuilds the image. The base image is pinned by digest,
      but the new image's creation and file times differ.
  - **So a release publishes ONE fixed sources archive and ONE image archive, each with its
    sha256**: the pair from the build that produced the release. They are the inputs for an
    offline rebuild, not something a second build should match. A second build compares only
    the wasm and the node.
  - For now the archives stay local. Publishing them waits for Lee.
- To rebuild offline:
  - `docker load` the image.
  - Unpack `silt-cargo-sources.tar.gz` into empty cargo volumes, mounted at `/cargo`.
  - Set `CARGO_NET_OFFLINE=true`. The wasm builder's inner cargo uses the same `CARGO_HOME`.
- Have a second machine build the same commit on linux/amd64 (any host) and compare the hash
  before the release is signed. Whether a native x86_64 Linux machine may do this (RB-3) waits
  for Lee, because the fork's source must not leave this Mac.
- Testnet `set_code`: the call hex is `0x0c000002 ++ SCALE-compact(len) ++ wasm`, for
  `Sudo::sudo(System::set_code)`. Build it from the reproducible wasm, not from a node's
  build directory.
- Changing the toolchain, the base image or the snapshot date is a recipe change. Update
  section 3, bump the image tag, and redo the two-run amd64 proof.
