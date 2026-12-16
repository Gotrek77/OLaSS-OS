#!/bin/sh
# Build the custom FreeRDP APK (FFmpeg + rdpecam) in a throw-away Alpine VM -> build/repo/.
set -eu
. "$(dirname "$0")/lib.sh"
APORTS="https://gitlab.alpinelinux.org/alpine/aports/-/raw/3.25-stable/community/freerdp"
VM_MEM_MB=12288      # LTO link with $(nproc) jobs + RAM-backed root
VM_TIMEOUT_S=5400
mkdir -p "$KEY_DIR" "$BUILD_DIR"
fetch_iso
[ -f "$KEY_DIR/sd-repo.rsa" ] || { openssl genrsa -out "$KEY_DIR/sd-repo.rsa" 4096 2>/dev/null
    openssl rsa -in "$KEY_DIR/sd-repo.rsa" -pubout -out "$KEY_DIR/sd-repo.rsa.pub" 2>/dev/null; }
in="$BUILD_DIR/job-input"; rm -rf "$in"
# job-input holds the private key: remove it on any exit, Ctrl-C included
trap 'rm -rf "$in" "$BUILD_DIR/builder"' EXIT  # builder/job.img too, if QEMU was interrupted
trap 'exit 130' INT TERM
mkdir -p "$in/freerdp"
curl -fsSL "$APORTS/APKBUILD" -o "$in/freerdp/APKBUILD" || die "APKBUILD download failed"
# every non-URL source file listed in the APKBUILD (patches) must be fetched too;
# source= spans lines indented with tabs, so strip all whitespace and quotes
for f in $(sed -n '/^source="/,/"/p' "$in/freerdp/APKBUILD" | sed 's/^source=//; s/[[:space:]"]//g' | grep -v '://'); do
    curl -fsSL "$APORTS/$f" -o "$in/freerdp/$f" || die "source $f download failed"
done
cp "$ROOT_DIR/stick/freerdp/APKBUILD.sed" "$in/freerdp/"
cp "$KEY_DIR/sd-repo.rsa" "$KEY_DIR/sd-repo.rsa.pub" "$in/"
rm -f "$BUILD_DIR/freerdp-out.img"
builder_run "$ROOT_DIR/stick/jobs/build-freerdp.job" "$BUILD_DIR/freerdp-out.img" 8G "$VM_MEM_MB" "$VM_TIMEOUT_S" ||
    die "FreeRDP build failed, see $BUILD_DIR/build-freerdp.log"
rm -rf "$BUILD_DIR/repo"
# ext4 image -> host without root: debugfs rdump (creates build/repo)
debugfs -R "rdump /repo $BUILD_DIR" "$BUILD_DIR/freerdp-out.img" 2>/dev/null || true  # checked below
[ -n "$(find "$BUILD_DIR/repo" -name '*.apk' 2>/dev/null)" ] || die "no .apk extracted from $BUILD_DIR/freerdp-out.img into $BUILD_DIR/repo"
log "Packages in $BUILD_DIR/repo"
