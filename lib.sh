# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Shared settings and helpers for the host-side build scripts (sourced).
#
# Everything that needs root or a network on the build side happens inside a
# throw-away QEMU VM booted from the Alpine ISO (see builder_run): the host
# never needs root, never runs apk and never mounts anything.

# Callers that live outside the repository root set ROOT_DIR themselves.
ROOT_DIR="${ROOT_DIR:-$(cd "$(dirname "$0")" && pwd)}"
CACHE_DIR="$ROOT_DIR/cache"
BUILD_DIR="$ROOT_DIR/build"
KEY_DIR="$ROOT_DIR/keys"
ALPINE_VERSION=3.25
# The aports commit our FreeRDP APKBUILD comes from (freerdp 3.33.1-r0). A
# fixed commit, not the tip of 3.25-stable: a branch moves, and the next
# FreeRDP upgrade there would silently change what we build (and break
# make-image.job, which checks for freerdp-libs-3.33.1-r100). To upgrade,
# pick the newer commit of community/freerdp on 3.25-stable and update the
# version in make-image.job. build-stick.sh also writes it in SOURCES.txt.
APORTS_COMMIT=fc2fffaaa6331da5d2e1336472407c7be825e7ff
ALPINE_MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
# The ISO release the builds start from; its boot files (kernel, modloop,
# initramfs, GRUB) go on the stick as they are.
ALPINE_RELEASE=3.25.0
ALPINE_ISO="$CACHE_DIR/alpine-standard-$ALPINE_RELEASE-x86_64.iso"
# Alpine's release signing key (Natanael Copa), fingerprint
# 0482 D840 22F5 2DF1 C4E7 CD43 293A CD09 07D9 495A, as published on
# https://alpinelinux.org/downloads/ and https://alpinelinux.org/keys/ncopa.asc.
ALPINE_KEY="$ROOT_DIR/alpine/ncopa.asc"
log() { echo "==> $*"; }
die() { echo "ERROR: $*" >&2; exit 1; }

# Stop before doing anything if a program among $@ is missing, and say
# which packages to install on this distribution.
require_tools() {
    . "$ROOT_DIR/pkg-hint.sh"   # here, not at the top: tests source lib.sh with a fake ROOT_DIR
    _miss=$(missing_tools "$@" | tr '\n' ' '); _miss=${_miss% }
    [ -z "$_miss" ] && return 0
    if _h=$(pkg_hint "$(pkg_family)" $_miss); then
        die "missing: $_miss
Install them with: $_h"
    fi
    die "missing: $_miss
Packages that usually provide them: $_h"
}

# The builder and test VMs need KVM: say why it is not usable.
require_kvm() {
    [ -e /dev/kvm ] || die "KVM is not available (no /dev/kvm): turn on virtualisation (Intel VT-x or AMD-V) in the BIOS/UEFI settings"
    [ -r /dev/kvm ] && [ -w /dev/kvm ] || die "no access to /dev/kvm: run 'sudo usermod -aG kvm \$USER', then log out and back in"
}
# Programs the two build scripts need on the host.
BUILD_TOOLS="qemu-system-x86_64 mkfs.vfat mcopy debugfs curl gpg gpgv openssl tar truncate timeout"

# Download the Alpine ISO and its signature once into the cache, and check
# the signature at every build against Alpine's release key, kept in the
# repository: a hostile mirror, or anything that touched the cache, can
# change the ISO but cannot sign it. gpgv runs with a throw-away home, so
# the caller's own keyring plays no part.
fetch_iso() {
    mkdir -p "$CACHE_DIR"
    _u="$ALPINE_MIRROR/v$ALPINE_VERSION/releases/x86_64"
    if [ ! -f "$ALPINE_ISO" ]; then
        curl -fL -o "$ALPINE_ISO.part" "$_u/${ALPINE_ISO##*/}" || die "ISO download failed"
        mv "$ALPINE_ISO.part" "$ALPINE_ISO"
    fi
    [ -f "$ALPINE_ISO.asc" ] || curl -fsSL -o "$ALPINE_ISO.asc" "$_u/${ALPINE_ISO##*/}.asc" ||
        die "ISO signature download failed"
    _g=$(mktemp -d)
    gpg --homedir "$_g" -q --dearmor < "$ALPINE_KEY" > "$_g/alpine.gpg" &&
        gpgv --homedir "$_g" --keyring "$_g/alpine.gpg" "$ALPINE_ISO.asc" "$ALPINE_ISO" 2>/dev/null
    _rc=$?
    rm -rf "$_g"
    # Deleted, so that the next build downloads both again.
    [ "$_rc" -eq 0 ] || { rm -f "$ALPINE_ISO" "$ALPINE_ISO.asc"; die "ISO signature check failed"; }
}

# builder_run JOB_FILE OUT_IMG OUT_SIZE [MEM_MB] [TIMEOUT_S]
#
# Run JOB_FILE as root inside a diskless Alpine VM, and give it OUT_IMG as a
# raw disk to write its result to. Return success only if the job printed
# SD_JOB_OK on the serial console.
#
# How it works: the VM boots the stock ISO, and Alpine's init picks up any
# apkovl it finds on an attached disk. So we build a tiny one, put it on a
# FAT "job disk" together with the job and the files in build/job-input, and
# let the apkovl's local.d script run the job and power the VM off. The two
# disks are told apart by their virtio serial numbers, not by their order.
# The serial console is logged to build/<job>.log.
builder_run() {
    _job=$1 _out=$2 _size=$3 _mem=${4:-2048} _to=${5:-900}
    _name=$(basename "$_job" .job) _w="$BUILD_DIR/builder"
    rm -rf "$_w" && mkdir -p "$_w/ovl/etc/local.d" "$_w/ovl/etc/apk" "$_w/ovl/etc/network"
    for l in sysinit boot default shutdown; do mkdir -p "$_w/ovl/etc/runlevels/$l"; done
    # When an apkovl is present the ISO init no longer creates the default
    # runlevels, so we have to replicate them, or nothing would even mount
    # /dev or bring the network up.
    for s in devfs dmesg mdev hwdrivers modloop; do ln -s "/etc/init.d/$s" "$_w/ovl/etc/runlevels/sysinit/$s"; done
    for s in modules sysctl hostname bootmisc; do ln -s "/etc/init.d/$s" "$_w/ovl/etc/runlevels/boot/$s"; done
    ln -s /etc/init.d/local "$_w/ovl/etc/runlevels/default/local"
    ln -s /etc/init.d/networking "$_w/ovl/etc/runlevels/default/networking"
    printf 'auto lo\niface lo inet loopback\nauto eth0\niface eth0 inet dhcp\n' > "$_w/ovl/etc/network/interfaces"
    echo alpine-base > "$_w/ovl/etc/apk/world"
    printf '%s/v%s/main\n%s/v%s/community\n' "$ALPINE_MIRROR" "$ALPINE_VERSION" "$ALPINE_MIRROR" "$ALPINE_VERSION" > "$_w/ovl/etc/apk/repositories"
    cat > "$_w/ovl/etc/local.d/builder.start" <<'EOS'
#!/bin/sh
# Runs inside the builder VM: find the job and output disks by serial number,
# run the job, report the outcome on the serial console and power off.
exec >/dev/ttyS0 2>&1
disk_with_serial() {
    for _s in /sys/block/vd*/serial; do
        [ "$(cat "$_s")" = "$1" ] || continue
        _s=${_s%/serial}; echo "/dev/${_s##*/}"; return 0
    done
    return 1
}
mkdir -p /mnt/job && mount -o ro "$(disk_with_serial sd-job)" /mnt/job
out=$(disk_with_serial sd-out) || { echo "SD_JOB_FAILED no-output-disk"; sync; poweroff; exit 1; }
cd /mnt/job && sh -e ./job.sh "$out"; rc=$?
[ "$rc" = 0 ] && echo SD_JOB_OK || echo "SD_JOB_FAILED $rc"
sync; poweroff
EOS
    chmod +x "$_w/ovl/etc/local.d/builder.start"
    tar -C "$_w/ovl" --owner=0 --group=0 -czf "$_w/builder.apkovl.tar.gz" etc
    # Size the job disk: job + apkovl + inputs, plus 64 MiB of margin, and
    # never less than 64 MiB; FAT32 from 512 MiB up.
    _kb=$(du -skL "$_job" "$_w/builder.apkovl.tar.gz" $([ -d "$BUILD_DIR/job-input" ] && echo "$BUILD_DIR/job-input") | awk '{s+=$1} END{print s}')
    _kb=$((_kb + 65536)); [ "$_kb" -ge 65536 ] || _kb=65536
    _fat=; [ "$_kb" -ge 524288 ] && _fat="-F 32"
    mkfs.vfat $_fat -C -n SDJOB "$_w/job.img" "$_kb" >/dev/null || { echo "builder: mkfs.vfat failed" >&2; rm -rf "$_w"; return 1; }
    mcopy -i "$_w/job.img" "$_w/builder.apkovl.tar.gz" :: || { echo "builder: mcopy apkovl failed" >&2; rm -rf "$_w"; return 1; }
    mcopy -i "$_w/job.img" "$_job" ::job.sh || { echo "builder: mcopy job failed" >&2; rm -rf "$_w"; return 1; }
    set -- "$BUILD_DIR/job-input"/*
    if [ -e "$1" ]; then
        mcopy -s -i "$_w/job.img" "$@" :: || { echo "builder: mcopy job-input failed (disk too small?)" >&2; rm -rf "$_w"; return 1; }
    fi
    [ -f "$_out" ] || truncate -s "$_size" "$_out"
    rm -f "$BUILD_DIR/$_name.log"
    timeout "$_to" qemu-system-x86_64 -enable-kvm -cpu host -m "$_mem" -smp "$(nproc)" \
        -drive file="$_w/job.img",if=none,id=job,format=raw -device virtio-blk-pci,drive=job,serial=sd-job \
        -drive file="$_out",if=none,id=out,format=raw -device virtio-blk-pci,drive=out,serial=sd-out \
        -cdrom "$ALPINE_ISO" -boot d -netdev user,id=n0 -device virtio-net-pci,netdev=n0 \
        -display none -serial file:"$BUILD_DIR/$_name.log" -no-reboot || true
    # The job disk carries the job inputs, the repository signing key among
    # them: it must never outlive the run, whatever the outcome.
    rm -rf "$_w"
    grep -q SD_JOB_OK "$BUILD_DIR/$_name.log" && return 0
    echo "builder: job failed, see $BUILD_DIR/$_name.log" >&2
    return 1
}
