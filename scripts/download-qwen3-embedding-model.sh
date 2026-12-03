#!/usr/bin/env bash
# Download the official Qwen3-Embedding-0.6B GGUF (Q8_0) model into Yu OS.
#
# Default target layout:
#   /var/lib/yuos/models/qwen3-embedding-0.6b/v1/Qwen3-Embedding-0.6B-Q8_0.gguf
#
# For image builds, pass --rootfs <path> so the model lands inside the rootfs:
#   scripts/download-qwen3-embedding-model.sh --rootfs build/yuos-rootfs

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

HF_REPO="${YUOS_QWEN3_HF_REPO:-Qwen/Qwen3-Embedding-0.6B-GGUF}"
HF_REVISION="${YUOS_QWEN3_HF_REVISION:-370f27d7550e0def9b39c1f16d3fbaa13aa67728}"
MODEL_NAME="${YUOS_QWEN3_MODEL_NAME:-qwen3-embedding-0.6b}"
MODEL_VERSION="${YUOS_QWEN3_MODEL_VERSION:-v1}"
MODEL_FILE="${YUOS_QWEN3_MODEL_FILE:-Qwen3-Embedding-0.6B-Q8_0.gguf}"
EXPECTED_SHA256="${YUOS_QWEN3_EXPECTED_SHA256:-06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439}"

DEFAULT_LLAMA_CPP_VERSION="$(
    sed -n 's/^pub const LLAMA_CPP_KNOWN_GOOD_VERSION: &str = "\(.*\)";/\1/p' \
        "$PROJECT_DIR/core/src/engine_pkg/mod.rs" 2>/dev/null | head -1
)"
LLAMA_CPP_VERSION="${YUOS_QWEN3_LLAMA_CPP_VERSION:-${DEFAULT_LLAMA_CPP_VERSION:-b12934}}"

ROOTFS=""
DEST_DIR=""
FORCE=0
DRY_RUN=0

usage() {
    cat <<EOF
Usage: $0 [--rootfs <path> | --dest <path>] [--revision <rev>] [--force] [--dry-run]

Downloads Hugging Face model $HF_REPO ($MODEL_FILE) into the Yu OS model registry layout.

Options:
  --rootfs <path>     Install into <path>/var/lib/yuos/models/$MODEL_NAME/$MODEL_VERSION
  --dest <path>       Install directly into an explicit model version directory
  --revision <rev>    Hugging Face revision/commit (default: $HF_REVISION)
  --force             Replace an existing incomplete or complete destination
  --dry-run           Print planned downloads without writing files
  -h, --help          Show this help

Environment overrides:
  YUOS_QWEN3_HF_REPO, YUOS_QWEN3_HF_REVISION, YUOS_QWEN3_MODEL_NAME,
  YUOS_QWEN3_MODEL_VERSION, YUOS_QWEN3_MODEL_FILE, YUOS_QWEN3_EXPECTED_SHA256,
  YUOS_QWEN3_LLAMA_CPP_VERSION
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --rootfs)
            ROOTFS="${2:?--rootfs requires a path}"
            shift 2
            ;;
        --rootfs=*)
            ROOTFS="${1#--rootfs=}"
            shift
            ;;
        --dest)
            DEST_DIR="${2:?--dest requires a path}"
            shift 2
            ;;
        --dest=*)
            DEST_DIR="${1#--dest=}"
            shift
            ;;
        --revision)
            HF_REVISION="${2:?--revision requires a value}"
            shift 2
            ;;
        --revision=*)
            HF_REVISION="${1#--revision=}"
            shift
            ;;
        --force)
            FORCE=1
            shift
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

if [ -n "$ROOTFS" ] && [ -n "$DEST_DIR" ]; then
    echo "error: pass only one of --rootfs or --dest" >&2
    exit 1
fi

if [ -n "$ROOTFS" ]; then
    DEST_DIR="$ROOTFS/var/lib/yuos/models/$MODEL_NAME/$MODEL_VERSION"
elif [ -z "$DEST_DIR" ]; then
    DEST_DIR="/var/lib/yuos/models/$MODEL_NAME/$MODEL_VERSION"
fi

case "$MODEL_FILE" in
    ""|*/*|..|.)
        echo "error: invalid model filename: $MODEL_FILE" >&2
        exit 1
        ;;
esac

url="https://huggingface.co/$HF_REPO/resolve/$HF_REVISION/$MODEL_FILE"

is_complete() {
    local dir="$1"
    [ -f "$dir/manifest.json" ] && [ -s "$dir/$MODEL_FILE" ]
}

if [ "$DRY_RUN" = "1" ]; then
    echo "repo=$HF_REPO"
    echo "revision=$HF_REVISION"
    echo "dest=$DEST_DIR"
    echo "$url"
    exit 0
fi

if is_complete "$DEST_DIR" && [ "$FORCE" != "1" ]; then
    echo ":: Qwen3 embedding model already installed at $DEST_DIR"
    exit 0
fi

if [ -e "$DEST_DIR" ]; then
    if [ "$FORCE" = "1" ]; then
        rm -rf "$DEST_DIR"
    else
        echo "error: destination exists but is incomplete: $DEST_DIR" >&2
        echo "       re-run with --force to replace it" >&2
        exit 1
    fi
fi

parent="$(dirname "$DEST_DIR")"
mkdir -p "$parent"
staging="$parent/.${MODEL_VERSION}.download.$$"
rm -rf "$staging"
mkdir -p "$staging"

cleanup() {
    rm -rf "$staging"
}
trap cleanup EXIT

echo ":: downloading $HF_REPO@$HF_REVISION ($MODEL_FILE)"
echo ":: destination: $DEST_DIR"

curl -fL --retry 5 --retry-delay 2 --connect-timeout 30 \
    --continue-at - \
    --output "$staging/$MODEL_FILE" \
    "$url"

python3 - "$staging" "$MODEL_NAME" "$MODEL_VERSION" "$MODEL_FILE" "$EXPECTED_SHA256" "$LLAMA_CPP_VERSION" <<'PY'
import hashlib
import json
import os
import sys

root, name, version, filename, expected_sha, llama_ver = sys.argv[1:]
path = os.path.join(root, filename)
h = hashlib.sha256()
with open(path, "rb") as fh:
    for chunk in iter(lambda: fh.read(1024 * 1024), b""):
        h.update(chunk)
digest = h.hexdigest()
if expected_sha and digest != expected_sha.lower():
    raise SystemExit(f"error: sha256 mismatch for {filename}: expected {expected_sha}, got {digest}")

size = os.path.getsize(path)
manifest = {
    "name": name,
    "version": version,
    "task": "embed",
    "engine": "llama",
    "format": "gguf",
    "sha256": digest,
    "size": size,
    "files": [filename],
    "default_device": None,
    "params": {},
    "requires_engine": {
        "name": "llama-cpp",
        "version": f">={llama_ver}",
    },
    "gguf_version": 3,
    "arch": "qwen3",
}

with open(os.path.join(root, "manifest.json"), "w", encoding="utf-8") as fh:
    json.dump(manifest, fh, indent=2)
    fh.write("\n")

print(f":: manifest sha256={digest} size={size}")
PY

mv "$staging" "$DEST_DIR"
trap - EXIT
echo ":: installed Qwen3 embedding model at $DEST_DIR"
