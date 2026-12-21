#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Build build/olass-os.img, the image write-stick.sh puts on the stick:
# a diskless Alpine with a local package repository (our FreeRDP included)
# and the OLaSS-OS apkovl. The image is assembled inside a VM against a
# plain file, so this script never touches a real disk.
set -eu
. "$(dirname "$0")/lib.sh"
IMG_SIZE=1G
VM_MEM_MB=4096       # The VM root is in RAM and holds the fetched packages.
VM_TIMEOUT_S=1200
[ -d "$BUILD_DIR/repo" ] || die "run ./build-freerdp.sh first"
fetch_iso
sh "$ROOT_DIR/stick/make-apkovl.sh"
in="$BUILD_DIR/job-input"; rm -rf "$in"
# job-input holds the repository's private signing key, and so does the
# builder's job disk until QEMU exits: remove both on any exit, Ctrl-C
# included.
trap 'rm -rf "$in" "$BUILD_DIR/builder"' EXIT
trap 'exit 130' INT TERM
mkdir -p "$in"
cp -r "$BUILD_DIR/repo" "$in/"
cp "$KEY_DIR/sd-repo.rsa" "$KEY_DIR/sd-repo.rsa.pub" "$ROOT_DIR/stick/overlay/etc/apk/world" \
   "$BUILD_DIR/olass.apkovl.tar.gz" "$ROOT_DIR/stick/jobs/boot-entries.sh" "$in/"
rm -f "$BUILD_DIR/olass-os.img"
builder_run "$ROOT_DIR/stick/jobs/make-image.job" "$BUILD_DIR/olass-os.img" "$IMG_SIZE" "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "image build failed, see $BUILD_DIR/make-image.log"
log "Image: $BUILD_DIR/olass-os.img (OLaSS-OS $(cat "$ROOT_DIR/VERSION"))"
