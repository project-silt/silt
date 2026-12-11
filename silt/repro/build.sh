#!/bin/sh
# Build the Silt runtime wasm reproducibly from the checkout this script is in.
#   silt/repro/build.sh [--clean] [--vendor] [linux/amd64] [out-dir] [node]
#   --clean   use new, per-run cargo and target volumes (required for releases; RB-2) and
#             delete them after a successful build. REPRO_RUN=<id> resumes a run killed
#             part-way (for example by the memory cap) on the same volumes.
#   --vendor  also write the release's source archive: every crate as `cargo vendor` sees it,
#             plus a saved copy of the build image (RB-5). See silt/REPRODUCIBLE.md 5.
#   node      also build the node binary in the same environment (it embeds this runtime).
# The build reads `git archive HEAD`, unpacked outside the checkout, never the working tree
# (RB-7): an ignored file such as a `.cargo/config.toml` could change the wasm and would not
# be in the published commit.
# Prints the SHA-256 of node_subtensor_runtime.compact.compressed.wasm: the bytes stored
# under :code, which verify_v2.py --expected-code-sha256 compares.
set -eu
CLEAN=; VENDOR=
while [ $# -gt 0 ]; do
  case "$1" in
    --clean) CLEAN=1; shift ;;
    --vendor) VENDOR=1; shift ;;
    *) break ;;
  esac
done
# linux/amd64 is the canonical platform; linux/arm64 builds differ (silt/REPRODUCIBLE.md 4).
PLATFORM="${1:-linux/amd64}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAG="silt-repro:1.89.0-$(echo "$PLATFORM" | tr / -)"
ARCH="$(echo "$PLATFORM" | cut -d/ -f2)"

# RB-1: the build must be of a commit, not of a working tree. An uncommitted or untracked file
# could change the wasm, and nobody could rebuild it from the published commit.
if [ -n "$(git -C "$ROOT" status --porcelain)" ]; then
  echo "build.sh: the checkout has uncommitted or untracked changes; commit or stash them" >&2
  git -C "$ROOT" status --short >&2
  exit 1
fi
COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
# RB-6: the node's --version and its binary embed the commit. Inside the container the source
# is a plain read-only directory (a worktree's .git points outside it), so pass it in.
SHORT="$(git -C "$ROOT" rev-parse --short=11 HEAD)"
# Outside the checkout by default, so the output can never become part of a later build.
OUT="${2:-${TMPDIR:-/tmp}/silt-runtime-out-$SHORT}"
case "$(cd "$(dirname "$OUT")" 2>/dev/null && pwd)/" in
  "$ROOT"/*) echo "build.sh: put the output directory outside the checkout" >&2; exit 1 ;;
esac
# RB-7: build exactly the commit. Unpack `git archive HEAD` into a fresh directory outside the
# checkout; nothing untracked or ignored (target/, .cargo/, local caches) can reach the build.
SRC="$(mktemp -d "${TMPDIR:-/tmp}/silt-repro-src.XXXXXX")"
trap 'rm -rf "$SRC"' EXIT
git -C "$ROOT" archive --format=tar HEAD | tar -x -C "$SRC"

if [ -n "$CLEAN" ]; then
  RUN="${REPRO_RUN:-$(date -u +%Y%m%dT%H%M%SZ)-$SHORT}"
  SUFFIX="$ARCH-$RUN"
  echo "build.sh: clean run $RUN (resume with REPRO_RUN=$RUN)"
else
  SUFFIX="$ARCH"
fi

docker build --platform "$PLATFORM" -t "$TAG" "$SRC/silt/repro"
mkdir -p "$OUT"
run() {
  docker run --rm --platform "$PLATFORM" ${REPRO_MEM:+-m "$REPRO_MEM"} \
    -e CARGO_BUILD_JOBS="${JOBS:-2}" \
    -e SUBSTRATE_CLI_GIT_COMMIT_HASH="$SHORT" \
    -e SILT_COMMIT="$COMMIT" \
    ${WASM_BUILD_TYPE:+-e WASM_BUILD_TYPE="$WASM_BUILD_TYPE"} \
    -v "$SRC:/build:ro" \
    -v "silt-repro-cargo-$SUFFIX:/cargo/registry" -v "silt-repro-git-$SUFFIX:/cargo/git" \
    -v "silt-repro-target-$SUFFIX:/target" \
    -v "$OUT:/out" \
    "$@"
}
run "$TAG" ${3:-}
if [ -n "$VENDOR" ]; then
  run --entrypoint /usr/local/bin/vendor-sources "$TAG"
  IMAGE_ID="$(docker image inspect -f '{{.Id}}' "$TAG")"
  # The image is not bit-reproducible (layer timestamps; RB-4), so keep the exact one used.
  docker save "$TAG" | gzip -n > "$OUT/silt-repro-image.tar.gz"
  (cd "$OUT" && shasum -a 256 silt-repro-image.tar.gz >> SHA256SUMS)
  echo "# image $TAG $IMAGE_ID" >> "$OUT/SHA256SUMS"
fi
if [ -n "$CLEAN" ]; then
  docker volume rm "silt-repro-cargo-$SUFFIX" "silt-repro-git-$SUFFIX" "silt-repro-target-$SUFFIX" >/dev/null
fi
cat "$OUT/SHA256SUMS"
