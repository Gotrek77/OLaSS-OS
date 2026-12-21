#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Boot the stick image in QEMU against this host's grd. Needs host-setup.sh done and a GNOME session.
# Usage: test-vm.sh [--keep | --bad-cert | --measure=SECONDS]
#   --keep      after the checks leave the VM connected until Enter, then print FreeRDP's exit codes
#               (user-assisted checks: host screen lock, audio). VM root shell: serial socket build/vmtest.serial
#   --measure=SECONDS  after the checks, sample CPU and RSS of xfreerdp3, Xwayland, cage and foot for
#               SECONDS on the stick (sd-measure) and print the results as MEASURE lines
#   --bad-cert  stick configured with a wrong certificate fingerprint: it must show the status screen,
#               keep retrying FreeRDP slowly, every attempt exiting 143, and never create a virtual
#               monitor. grd is not stopped.
# Warning: the VM serial shell and its log (build/vmtest-serial.log, kept only with --keep) can expose
# the RDP password (e.g. `ps` output). Screenshots: build/vmtest-<run>-*.png, latest copied to vmtest-*.png.
#
# How the checks see anything: the host side is asked through Mutter's D-Bus
# API whether a virtual monitor ("Meta-N") exists, and the stick side is a
# QEMU screendump, where the colour of one corner pixel tells the status
# window (foot's grey background) from FreeRDP's desktop. Crude, but it
# needs no agent inside the VM and no image comparison.
set -eu
. "$(dirname "$0")/lib.sh"
require_tools qemu-system-x86_64 socat mcopy mtype gdbus od
require_kvm
KEEP=0 BADCERT=0 MEASURE=
for a; do case $a in --keep) KEEP=1 ;; --bad-cert) BADCERT=1 ;; --measure=*) MEASURE=${a#--measure=} ;;
    *) die "usage: $0 [--keep | --bad-cert | --measure=SECONDS]" ;; esac; done
case $MEASURE in *[!0-9]*) die "--measure needs a number of seconds" ;; esac
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/olass/sd.conf"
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
cp "$BUILD_DIR/olass-os.img" "$IMG"
# test config: same credentials, fixed address (mDNS does not cross QEMU user net)
# --bad-cert: a second fingerprint line, the last one wins on the stick
(umask 077; { cat "$CONF"; echo SD_HOST_ADDR=10.0.2.2
   [ "$BADCERT" = 0 ] || echo "SD_CERT_SHA256=$(printf '0%.0s' $(seq 64))"; } > "$TCONF")
mcopy -o -i "$IMG@@1M" "$TCONF" ::sd.conf
rm -f "$TCONF"   # holds the RDP password
# Boot the Debug entry: only there does the serial console get the root
# shell vmsh needs. The kiosk itself runs the same as on a normal boot.
SCFG="$BUILD_DIR/vmtest.syslinux.cfg"
mtype -i "$IMG@@1M" ::boot/syslinux/syslinux.cfg | sed 's/^DEFAULT .*/DEFAULT debug/' > "$SCFG"
mcopy -o -i "$IMG@@1M" "$SCFG" ::boot/syslinux/syslinux.cfg
rm -f "$SCFG"
state() { gdbus call --session --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig \
    --method org.gnome.Mutter.DisplayConfig.GetCurrentState; }
monitors() { state | grep -o "'Meta-[0-9]*'" | sort -u; }
# WxH of the virtual monitor's current mode: first is-current mode after its first mention (monitors list)
meta_mode() { state | grep -o "'Meta-[0-9]*'.*" | grep -o "([^()]*'is-current': <true>" | head -n 1 |
    sed -n "s/^('[^']*', \([0-9]*\), \([0-9]*\),.*/\1x\2/p"; }
qmp() { printf '{"execute":"qmp_capabilities"}\n%s\n' "$1" | socat -t 5 - "UNIX-CONNECT:$QMP" | tail -n +3; }
dump() { qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$1\",\"format\":\"$2\"}}" >/dev/null; }
# keep every screenshot of the run; the stable name is a copy of the latest
shot() { dump "$BUILD_DIR/vmtest-$RUN-$1.png" png; cp "$BUILD_DIR/vmtest-$RUN-$1.png" "$BUILD_DIR/vmtest-$1.png"; }
# RGB hex of pixel (10,10) of the VM screen (QEMU PPM: 3 header lines, then RGB bytes)
corner() {
    rm -f "$PPM"; dump "$PPM" ppm 2>/dev/null; [ -s "$PPM" ] || return 0   # QEMU not up yet: no colour
    _h=$(head -n 3 "$PPM" | wc -c) _w=$(sed -n 2p "$PPM" | cut -d' ' -f1)
    od -An -tx1 -j $((_h + (10 * _w + 10) * 3)) -N3 "$PPM" | tr -d ' \n'
}
# FreeRDP covers the screen: neither the status window nor an empty (black) screen
shows_desktop() { _c=$(corner); [ "$_c" != "$STATUS_BG" ] && [ "$_c" != 000000 ]; }
vm_size() { dump "$PPM" ppm; sed -n 2p "$PPM" | tr ' ' x; }
# run a command on the VM serial console (root shell on ttyS0, Debug boot only);
# its output is read back from the serial log, after WAIT seconds
vmsh() {   # WAIT CMD
    _n=$(wc -c < "$SLOG")
    printf '%s\n' "$2" | socat -t 1 - "UNIX-CONNECT:$SER" >/dev/null
    sleep "$1"; tail -c +$((_n + 1)) "$SLOG" | tr -d '\r'
}
# Another client's monitor (a real stick still connected) would pass the
# checks below before the VM has even booted.
[ -z "$(monitors)" ] || die "a virtual monitor already exists: close other RDP sessions first"
# std VGA: with virtio-vga the screendumps show only partly redrawn frames
(umask 077; exec qemu-system-x86_64 -enable-kvm -cpu host -m 2048 -smp 2 \
    -drive file="$IMG",format=raw,if=none,id=s -device qemu-xhci -device usb-storage,drive=s \
    -vga std -display none -qmp unix:"$QMP",server,nowait \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 -chardev socket,id=s0,path="$SER",server=on,wait=off,logfile="$SLOG" -serial chardev:s0) &
QPID=$!
fails=0; check() { if eval "$2"; then echo "PASS: $1"; else echo "FAIL: $1"; fails=$((fails+1)); fi; }
wait_for() { i=0; while [ $i -lt "$1" ]; do eval "$2" && return 0; sleep 2; i=$((i+2)); done; return 1; }

if [ "$BADCERT" = 1 ]; then
    check "status screen shown" 'wait_for 180 "[ \"\$(corner)\" = $STATUS_BG ]"'
    seen=0 i=0   # FreeRDP must give up at the TLS check: watch for a monitor meanwhile
    while [ $i -lt 30 ]; do [ -z "$(monitors)" ] || seen=1; sleep 2; i=$((i+2)); done
    shot badcert
    check "no virtual monitor with a wrong fingerprint" '[ "$seen" = 0 ]'
    check "status screen still shown" '[ "$(corner)" = "$STATUS_BG" ]'
    vmsh 3 '' >/dev/null
    codes=$(vmsh 2 'echo "CODES $(grep -c "freerdp exit" /var/log/messages) $(grep -c "freerdp exit 143" /var/log/messages)"' |
        grep -x 'CODES [0-9]* [0-9]*' || true)
    # Every attempt, however many, must have stopped at the TLS check.
    check "FreeRDP exited 143 every time ($codes)" '[ -n "$codes" ] && (set -- $codes; [ "$2" -ge 1 ] && [ "$2" = "$3" ])'
    echo "Screenshot: $BUILD_DIR/vmtest-$RUN-badcert.png (Host certificate changed)"
    [ "$fails" -eq 0 ]
    exit
fi
check "virtual monitor appears" 'wait_for 180 "[ -n \"\$(monitors)\" ]"'
sleep 8   # let the first frames arrive
shot connected
check "connected screen shows the desktop, not the status" shows_desktop
# not counted as a failure: diagnostic only (scaling or a slow mode change could differ)
mm=$(meta_mode) vs=$(vm_size); state > "$BUILD_DIR/vmtest-$RUN-state.txt"
if [ -n "$mm" ] && [ "$mm" = "$vs" ]; then echo "PASS: virtual monitor mode $mm = VM screen"
else echo "WARN: virtual monitor mode [$mm], VM screen [$vs] (see $BUILD_DIR/vmtest-$RUN-state.txt)"; fi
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
vmsh 3 '' >/dev/null
root_pw=$(vmsh 2 'echo "ROOTPW $(sed -n "s/^root:\([^:]*\):.*/\1/p" /etc/shadow)"' | grep -x 'ROOTPW .*' || true)
check "root password locked ($root_pw)" '[ "$root_pw" = "ROOTPW *" ]'
# The password goes to FreeRDP on stdin: its command line, readable with ps, holds nothing else.
rdp_cmd=$(vmsh 2 'echo "RDPCMD $(ps -o args | grep "^xfreerdp3" | head -n 1)"' | grep '^RDPCMD ' || true)
check "FreeRDP command line without the password ($rdp_cmd)" '[ "$rdp_cmd" = "RDPCMD xfreerdp3 /args-from:stdin" ]'
# Runs on the idle desktop, after the checks, so the reconnect noise is over.
if [ -n "$MEASURE" ]; then
    vmsh 3 '' >/dev/null
    vmsh $((MEASURE + 5)) "sd-measure $MEASURE xfreerdp3 Xwayland cage foot" | grep -E '^[A-Za-z]+ (cpu_pct|absent)' | sed 's/^/MEASURE /' || true
fi
echo "Screenshots: $BUILD_DIR/vmtest-$RUN-*.png (connected/reconnected = desktop, reconnecting = status text)"
if [ "$KEEP" = 1 ]; then
    echo "VM running (PID $QPID, QMP $QMP). Press Enter to print FreeRDP exit codes and stop it."
    read -r _ || true
    vmsh 3 '' >/dev/null; vmsh 2 'grep -h "sd-client" /var/log/messages | tail -n 20'
fi
[ "$fails" -eq 0 ]
