#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Build our FreeRDP package into build/repo/.
#
# Alpine's FreeRDP is compiled without FFmpeg, which we want for H.264
# decoding (the host encodes the extended screen as H.264, /gfx:AVC420), and
# without webcam redirection (rdpecam). We take Alpine's own APKBUILD, turn
# those options on with stick/freerdp/APKBUILD.sed, bump pkgrel to 100 so
# apk prefers our package over the stock one, and build it with abuild
# inside a throw-away Alpine VM. The packages are signed with keys/sd-repo.rsa, generated here on
# the first run; the stick's package index is signed with the same key.
set -eu
. "$(dirname "$0")/lib.sh"
# The APKBUILD is taken from a fixed aports commit, not from the tip of the
# 3.25-stable branch: a branch moves, and the next FreeRDP upgrade there
# would silently change what we build (and break make-image.job, which
# checks for freerdp-libs-3.33.1-r100). To upgrade, pick the newer commit of
# community/freerdp on 3.25-stable and update the version in make-image.job.
APORTS_COMMIT=fc2fffaaa6331da5d2e1336472407c7be825e7ff   # freerdp 3.33.1-r0
APORTS="https://gitlab.alpinelinux.org/alpine/aports/-/raw/$APORTS_COMMIT/community/freerdp"
VM_MEM_MB=12288      # LTO linking with $(nproc) jobs, on a RAM-backed root.
VM_TIMEOUT_S=5400
mkdir -p "$KEY_DIR" "$BUILD_DIR"
fetch_iso
[ -f "$KEY_DIR/sd-repo.rsa" ] || { openssl genrsa -out "$KEY_DIR/sd-repo.rsa" 4096 2>/dev/null
    openssl rsa -in "$KEY_DIR/sd-repo.rsa" -pubout -out "$KEY_DIR/sd-repo.rsa.pub" 2>/dev/null; }
in="$BUILD_DIR/job-input"; rm -rf "$in"
# job-input holds the private signing key, and so does the builder's job
# disk until QEMU exits: remove both on any exit, Ctrl-C included.
trap 'rm -rf "$in" "$BUILD_DIR/builder"' EXIT
trap 'exit 130' INT TERM
mkdir -p "$in/freerdp"
curl -fsSL "$APORTS/APKBUILD" -o "$in/freerdp/APKBUILD" || die "APKBUILD download failed"
# The APKBUILD's source= list also names local files (patches) that live
# next to it in aports: fetch those too. URLs are left to abuild, which
# downloads them and checks them against the APKBUILD's sha512sums. The
# list spans several tab-indented lines, hence the whitespace stripping.
for f in $(sed -n '/^source="/,/"/p' "$in/freerdp/APKBUILD" | sed 's/^source=//; s/[[:space:]"]//g' | grep -v '://'); do
    curl -fsSL "$APORTS/$f" -o "$in/freerdp/$f" || die "source $f download failed"
done
cp "$ROOT_DIR/stick/freerdp/APKBUILD.sed" "$in/freerdp/"
cp "$KEY_DIR/sd-repo.rsa" "$KEY_DIR/sd-repo.rsa.pub" "$in/"
rm -f "$BUILD_DIR/freerdp-out.img"
builder_run "$ROOT_DIR/stick/jobs/build-freerdp.job" "$BUILD_DIR/freerdp-out.img" 8G "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "FreeRDP build failed, see $BUILD_DIR/build-freerdp.log"
rm -rf "$BUILD_DIR/repo"
# The job left the repository on an ext4 image. debugfs can copy files out
# of it without mounting, so the host needs no root for this step. Rather
# than trust debugfs' exit status, we judge success by the check below.
debugfs -R "rdump /repo $BUILD_DIR" "$BUILD_DIR/freerdp-out.img" 2>/dev/null || true
[ -n "$(find "$BUILD_DIR/repo" -name '*.apk' 2>/dev/null)" ] || die "no .apk extracted from $BUILD_DIR/freerdp-out.img into $BUILD_DIR/repo"
log "Packages in $BUILD_DIR/repo"
