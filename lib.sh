# Shared settings for host-side scripts (sourced).
ROOT_DIR="${ROOT_DIR:-$(cd "$(dirname "$0")" && pwd)}"  # callers outside the repo root pre-set ROOT_DIR
CACHE_DIR="$ROOT_DIR/cache"
BUILD_DIR="$ROOT_DIR/build"
KEY_DIR="$ROOT_DIR/keys"
ALPINE_VERSION=3.25
ALPINE_MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
ALPINE_ISO="$CACHE_DIR/alpine-standard-3.25.0-x86_64.iso"
log() { echo "==> $*"; }
die() { echo "ERROR: $*" >&2; exit 1; }

fetch_iso() {
    [ -f "$ALPINE_ISO" ] && return 0
    mkdir -p "$CACHE_DIR"
    _k="$HOME/Works/Karaoke_OS/cache/${ALPINE_ISO##*/}"
    [ -f "$_k" ] && { cp "$_k" "$ALPINE_ISO"; return 0; }
    _u="$ALPINE_MIRROR/v$ALPINE_VERSION/releases/x86_64"
    curl -fL -o "$ALPINE_ISO.part" "$_u/${ALPINE_ISO##*/}" || die "ISO download failed"
    _sum=$(curl -fsSL "$_u/${ALPINE_ISO##*/}.sha256" | cut -d' ' -f1)
    echo "$_sum  $ALPINE_ISO.part" | sha256sum -c --quiet - || { rm -f "$ALPINE_ISO.part"; die "ISO checksum mismatch"; }
    mv "$ALPINE_ISO.part" "$ALPINE_ISO"
}

# Boots the ISO (diskless) in a throw-away VM; the apkovl runs JOB_FILE against the out disk.
builder_run() {   # JOB_FILE OUT_IMG OUT_SIZE [MEM_MB] [TIMEOUT_S]
    _job=$1 _out=$2 _size=$3 _mem=${4:-2048} _to=${5:-900}
    _name=$(basename "$_job" .job) _w="$BUILD_DIR/builder"
    rm -rf "$_w" && mkdir -p "$_w/ovl/etc/local.d" "$_w/ovl/etc/apk" "$_w/ovl/etc/network"
    for l in sysinit boot default shutdown; do mkdir -p "$_w/ovl/etc/runlevels/$l"; done
    # With an apkovl the ISO init does not create runlevels: replicate its defaults.
    for s in devfs dmesg mdev hwdrivers modloop; do ln -s "/etc/init.d/$s" "$_w/ovl/etc/runlevels/sysinit/$s"; done
    for s in modules sysctl hostname bootmisc; do ln -s "/etc/init.d/$s" "$_w/ovl/etc/runlevels/boot/$s"; done
    ln -s /etc/init.d/local "$_w/ovl/etc/runlevels/default/local"
    ln -s /etc/init.d/networking "$_w/ovl/etc/runlevels/default/networking"
    printf 'auto lo\niface lo inet loopback\nauto eth0\niface eth0 inet dhcp\n' > "$_w/ovl/etc/network/interfaces"
    echo alpine-base > "$_w/ovl/etc/apk/world"
    printf '%s/v%s/main\n%s/v%s/community\n' "$ALPINE_MIRROR" "$ALPINE_VERSION" "$ALPINE_MIRROR" "$ALPINE_VERSION" > "$_w/ovl/etc/apk/repositories"
    cat > "$_w/ovl/etc/local.d/builder.start" <<'EOS'
#!/bin/sh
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
    # job disk = inputs + job + apkovl + 64 MiB margin (min 64 MiB), in KiB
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
    rm -rf "$_w"   # job.img carries the job inputs (e.g. signing keys): never leave it behind
    grep -q SD_JOB_OK "$BUILD_DIR/$_name.log" && return 0
    echo "builder: job failed, see $BUILD_DIR/$_name.log" >&2
    return 1
}
