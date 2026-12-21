#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Build our FreeRDP and olass-client packages into build/repo/.
#
# Alpine's FreeRDP is compiled without FFmpeg, which we want for H.264
# decoding (the host encodes the extended screen as H.264, /gfx:AVC420), and
# without webcam redirection (rdpecam). We take Alpine's own APKBUILD, turn
# those options on with stick/freerdp/APKBUILD.sed, bump pkgrel to 100 so
# apk prefers our package over the stock one, and build it with abuild
# inside a throw-away Alpine VM. The packages are signed with keys/sd-repo.rsa, generated here on
# the first run; the stick's package index is signed with the same key.
#
# olass-client (client/, Rust) is packaged with stick/olass-client/APKBUILD
# from the tracked files of client/ and VERSION. The job vendors its crates
# (build/repo/olass-client-vendor.tar.gz, the source for the GPL) and lists
# them (build/repo/olass-client-crates.txt, for SOURCES.txt), then builds
# offline from the vendored copy.
set -eu
. "$(dirname "$0")/lib.sh"
require_tools $BUILD_TOOLS git
require_kvm
# The APKBUILD comes from APORTS_COMMIT (lib.sh), a fixed aports commit.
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
# olass-client: tracked files only (no local recordings or build output),
# in one tarball with fixed order, owner and dates.
ver=$(cat "$ROOT_DIR/VERSION")
mkdir -p "$in/olass-client"
sed "s/^pkgver=0 .*/pkgver=$ver/" "$ROOT_DIR/stick/olass-client/APKBUILD" > "$in/olass-client/APKBUILD"
grep -qx "pkgver=$ver" "$in/olass-client/APKBUILD" || die "pkgver not set in the olass-client APKBUILD"
cp "$ROOT_DIR/stick/olass-client/vendor.sh" "$in/olass-client/"
files=$(git -C "$ROOT_DIR" ls-files client VERSION) && [ -n "$files" ] || die "olass-client sources: build from a git checkout"
git -C "$ROOT_DIR" ls-files -z client VERSION |
    tar -C "$ROOT_DIR" --null -T - --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
        --transform "s,^,olass-client-$ver/," -cf - | gzip -n > "$in/olass-client/olass-client-$ver.tar.gz" ||
    die "olass-client source tarball failed"
rm -f "$BUILD_DIR/freerdp-out.img"
builder_run "$ROOT_DIR/stick/jobs/build-freerdp.job" "$BUILD_DIR/freerdp-out.img" 8G "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "package build failed, see $BUILD_DIR/build-freerdp.log"
rm -rf "$BUILD_DIR/repo"
# The job left the repository on an ext4 image. debugfs can copy files out
# of it without mounting, so the host needs no root for this step. Rather
# than trust debugfs' exit status, we judge success by the check below.
debugfs -R "rdump /repo $BUILD_DIR" "$BUILD_DIR/freerdp-out.img" 2>/dev/null || true
for p in 'freerdp-libs-*.apk' "olass-client-$ver-r*.apk"; do
    [ -n "$(find "$BUILD_DIR/repo" -name "$p" 2>/dev/null)" ] || die "no $p extracted from $BUILD_DIR/freerdp-out.img into $BUILD_DIR/repo"
done
for f in olass-client-vendor.tar.gz olass-client-crates.txt; do
    [ -s "$BUILD_DIR/repo/$f" ] || die "no $f extracted from $BUILD_DIR/freerdp-out.img into $BUILD_DIR/repo"
done
log "Packages in $BUILD_DIR/repo"
