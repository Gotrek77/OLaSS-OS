#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Build build/olass-os.img, the image write-stick.sh puts on the stick:
# a diskless Alpine with a local package repository (our FreeRDP and
# olass-client included) and the OLaSS-OS apkovl. The image is assembled inside a VM against a
# plain file, so this script never touches a real disk.
set -eu
. "$(dirname "$0")/lib.sh"
require_tools $BUILD_TOOLS
require_kvm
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
# The crates' source stays in build/repo: the image needs only their list.
rm -f "$in/repo/olass-client-vendor.tar.gz"
[ -s "$in/repo/olass-client-crates.txt" ] || die "no olass-client crate list in $BUILD_DIR/repo: run ./build-freerdp.sh again"
# The vendor tarball's sha256, for SOURCES.txt (the tarball itself is the release asset).
vendor_sha=$(cut -d' ' -f1 "$BUILD_DIR/repo/olass-client-vendor.tar.gz.sha256" 2>/dev/null) && [ -n "$vendor_sha" ] ||
    die "no olass-client-vendor.tar.gz.sha256 in $BUILD_DIR/repo: run ./build-freerdp.sh again"
cp "$KEY_DIR/sd-repo.rsa" "$KEY_DIR/sd-repo.rsa.pub" "$ROOT_DIR/stick/overlay/etc/apk/world" \
   "$BUILD_DIR/olass.apkovl.tar.gz" "$ROOT_DIR/stick/jobs/boot-entries.sh" \
   "$ROOT_DIR/stick/jobs/sources-list.sh" "$ROOT_DIR/stick/art/boot-menu.png" "$in/"
printf 'ALPINE_RELEASE=%s\nOLASS_VERSION=%s\nAPORTS_COMMIT=%s\nVENDOR_SHA256=%s\n' \
    "$ALPINE_RELEASE" "$(cat "$ROOT_DIR/VERSION")" "$APORTS_COMMIT" "$vendor_sha" > "$in/build-info"
rm -f "$BUILD_DIR/olass-os.img" "$BUILD_DIR/SOURCES.txt"
builder_run "$ROOT_DIR/stick/jobs/make-image.job" "$BUILD_DIR/olass-os.img" "$IMG_SIZE" "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "image build failed, see $BUILD_DIR/make-image.log"
# A copy next to the image, for whoever hands the image out (GPL).
mcopy -o -i "$BUILD_DIR/olass-os.img@@1M" ::SOURCES.txt "$BUILD_DIR/SOURCES.txt" ||
    die "SOURCES.txt missing from the image"
log "Image: $BUILD_DIR/olass-os.img (OLaSS-OS $(cat "$ROOT_DIR/VERSION"))"
log "Release assets: the image, SOURCES.txt and $BUILD_DIR/repo/olass-client-vendor.tar.gz"
