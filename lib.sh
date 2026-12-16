# Shared settings for host-side scripts (sourced).
ROOT_DIR=$(cd "$(dirname "$0")" && pwd)
CACHE_DIR="$ROOT_DIR/cache"
BUILD_DIR="$ROOT_DIR/build"
KEY_DIR="$ROOT_DIR/keys"
ALPINE_VERSION=3.25
ALPINE_MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
ALPINE_ISO="$CACHE_DIR/alpine-standard-3.25.0-x86_64.iso"
log() { echo "==> $*"; }
die() { echo "ERROR: $*" >&2; exit 1; }
