#!/bin/sh
# Build build/seconddisplay.img: diskless Alpine + local repo + apkovl. Never writes a real disk.
set -eu
. "$(dirname "$0")/lib.sh"
IMG_SIZE=1G
VM_MEM_MB=4096       # RAM-backed root holds the fetched packages before they are copied
VM_TIMEOUT_S=1200
[ -d "$BUILD_DIR/repo" ] || die "run ./build-freerdp.sh first"
fetch_iso
sh "$ROOT_DIR/stick/make-apkovl.sh"
in="$BUILD_DIR/job-input"; rm -rf "$in"
# job-input holds the private key: remove it on any exit, Ctrl-C included
trap 'rm -rf "$in" "$BUILD_DIR/builder"' EXIT  # builder/job.img too, if QEMU was interrupted
trap 'exit 130' INT TERM
mkdir -p "$in"
cp -r "$BUILD_DIR/repo" "$in/"
cp "$KEY_DIR/sd-repo.rsa" "$KEY_DIR/sd-repo.rsa.pub" "$ROOT_DIR/stick/overlay/etc/apk/world" \
   "$BUILD_DIR/seconddisplay.apkovl.tar.gz" "$ROOT_DIR/stick/jobs/boot-entries.sh" "$in/"
rm -f "$BUILD_DIR/seconddisplay.img"
builder_run "$ROOT_DIR/stick/jobs/make-image.job" "$BUILD_DIR/seconddisplay.img" "$IMG_SIZE" "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "image build failed, see $BUILD_DIR/make-image.log"
log "Image: $BUILD_DIR/seconddisplay.img"
