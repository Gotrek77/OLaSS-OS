#!/bin/sh
# Boot the stick image in QEMU against this host's grd. Needs host-setup.sh done and a GNOME session.
# Usage: test-vm.sh [--keep]
#   --keep  after the checks leave the VM connected until Enter, then print FreeRDP's exit codes
#           (user-assisted checks: host screen lock, audio). VM root shell: serial socket build/vmtest.serial
# Warning: the VM serial shell and its log (build/vmtest-serial.log, kept only with --keep) can expose
# the RDP password (e.g. `ps` output). Screenshots: build/vmtest-<run>-*.png, latest copied to vmtest-*.png.
set -eu
. "$(dirname "$0")/lib.sh"
KEEP=0
for a; do case $a in --keep) KEEP=1 ;; *) die "usage: $0 [--keep]" ;; esac; done
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/seconddisplay/sd.conf"
[ -s "$CONF" ] || die "run host/host-setup.sh first"
IMG="$BUILD_DIR/vmtest.img" QMP="$BUILD_DIR/vmtest.qmp" TCONF="$BUILD_DIR/vmtest.conf" SER="$BUILD_DIR/vmtest.serial"
SLOG="$BUILD_DIR/vmtest-serial.log" PPM="$BUILD_DIR/vmtest.ppm" RUN=$(date +%Y%m%d-%H%M%S) QPID=
STATUS_BG=242424   # foot background of the status window, sampled at (10,10)
cleanup() {
    [ -z "$QPID" ] || kill "$QPID" 2>/dev/null || true
    rm -f "$IMG" "$TCONF" "$SER" "$QMP" "$PPM"
    [ "$KEEP" = 1 ] || rm -f "$SLOG"
    systemctl --user start gnome-remote-desktop   # grd must be running whatever happens to the test
}
trap cleanup EXIT
trap 'exit 130' INT TERM
cp "$BUILD_DIR/seconddisplay.img" "$IMG"
# test config: same credentials, fixed address (mDNS does not cross QEMU user net)
(umask 077; { cat "$CONF"; echo SD_HOST_ADDR=10.0.2.2; } > "$TCONF")
mcopy -o -i "$IMG@@1M" "$TCONF" ::sd.conf
rm -f "$TCONF"   # holds the RDP password
monitors() { gdbus call --session --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig \
    --method org.gnome.Mutter.DisplayConfig.GetCurrentState | grep -o "'Meta-[0-9]*'" | sort -u; }
qmp() { printf '{"execute":"qmp_capabilities"}\n%s\n' "$1" | socat -t 5 - "UNIX-CONNECT:$QMP" | tail -n +3; }
dump() { qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$1\",\"format\":\"$2\"}}" >/dev/null; }
# keep every screenshot of the run; the stable name is a copy of the latest
shot() { dump "$BUILD_DIR/vmtest-$RUN-$1.png" png; cp "$BUILD_DIR/vmtest-$RUN-$1.png" "$BUILD_DIR/vmtest-$1.png"; }
# RGB hex of pixel (10,10) of the VM screen (QEMU PPM: 3 header lines, then RGB bytes)
corner() {
    dump "$PPM" ppm
    _h=$(head -n 3 "$PPM" | wc -c) _w=$(sed -n 2p "$PPM" | cut -d' ' -f1)
    od -An -tx1 -j $((_h + (10 * _w + 10) * 3)) -N3 "$PPM" | tr -d ' \n'
}
# FreeRDP covers the screen: neither the status window nor an empty (black) screen
shows_desktop() { _c=$(corner); [ "$_c" != "$STATUS_BG" ] && [ "$_c" != 000000 ]; }
# run a command on the VM serial console (getty on ttyS0; root has no password on the diskless stick);
# its output is read back from the serial log, after WAIT seconds
vmsh() {   # WAIT CMD
    _n=$(wc -c < "$SLOG")
    printf '%s\n' "$2" | socat -t 1 - "UNIX-CONNECT:$SER" >/dev/null
    sleep "$1"; tail -c +$((_n + 1)) "$SLOG" | tr -d '\r'
}
# std VGA: with virtio-vga the screendumps show only partly redrawn frames
(umask 077; exec qemu-system-x86_64 -enable-kvm -cpu host -m 2048 -smp 2 \
    -drive file="$IMG",format=raw,if=none,id=s -device qemu-xhci -device usb-storage,drive=s \
    -vga std -display none -qmp unix:"$QMP",server,nowait \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 -chardev socket,id=s0,path="$SER",server=on,wait=off,logfile="$SLOG" -serial chardev:s0) &
QPID=$!
fails=0; check() { if eval "$2"; then echo "PASS: $1"; else echo "FAIL: $1"; fails=$((fails+1)); fi; }
wait_for() { i=0; while [ $i -lt "$1" ]; do eval "$2" && return 0; sleep 2; i=$((i+2)); done; return 1; }

check "virtual monitor appears" 'wait_for 180 "[ -n \"\$(monitors)\" ]"'
sleep 8   # let the first frames arrive
shot connected
check "connected screen shows the desktop, not the status" shows_desktop
systemctl --user stop gnome-remote-desktop
check "monitor gone when grd stops" 'wait_for 20 "[ -z \"\$(monitors)\" ]"'
sleep 4   # let sd-client write the new status
shot reconnecting
check "status screen shown while grd is down" '[ "$(corner)" = "$STATUS_BG" ]'
systemctl --user start gnome-remote-desktop
check "reconnects by itself" 'wait_for 60 "[ -n \"\$(monitors)\" ]"'
sleep 8
shot reconnected
check "desktop shown again after reconnecting" shows_desktop
echo "Screenshots: $BUILD_DIR/vmtest-$RUN-*.png (connected/reconnected = desktop, reconnecting = status text)"
if [ "$KEEP" = 1 ]; then
    echo "VM running (PID $QPID, QMP $QMP). Press Enter to print FreeRDP exit codes and stop it."
    read -r _ || true
    vmsh 3 root >/dev/null; vmsh 2 'grep -h "sd-client" /var/log/messages | tail -n 20'
fi
[ "$fails" -eq 0 ]
