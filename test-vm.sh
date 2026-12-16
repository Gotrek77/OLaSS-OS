#!/bin/sh
# Boot the stick image in QEMU against this host's grd. Needs host-setup.sh done and a GNOME session.
# Usage: test-vm.sh [--keep]
#   --keep  after the checks leave the VM connected until Enter, then print FreeRDP's exit codes
#           (user-assisted checks: host screen lock, audio). VM root shell: serial socket build/vmtest.serial
set -eu
. "$(dirname "$0")/lib.sh"
KEEP=0
for a; do case $a in --keep) KEEP=1 ;; *) die "usage: $0 [--keep]" ;; esac; done
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/seconddisplay/sd.conf"
[ -s "$CONF" ] || die "run host/host-setup.sh first"
IMG="$BUILD_DIR/vmtest.img" QMP="$BUILD_DIR/vmtest.qmp" TCONF="$BUILD_DIR/vmtest.conf" SER="$BUILD_DIR/vmtest.serial"
cp "$BUILD_DIR/seconddisplay.img" "$IMG"
# test config: same credentials, fixed address (mDNS does not cross QEMU user net)
(umask 077; { cat "$CONF"; echo SD_HOST_ADDR=10.0.2.2; } > "$TCONF")
mcopy -o -i "$IMG@@1M" "$TCONF" ::sd.conf
rm -f "$TCONF"   # holds the RDP password
monitors() { gdbus call --session --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig \
    --method org.gnome.Mutter.DisplayConfig.GetCurrentState | grep -o "'Meta-[0-9]*'" | sort -u; }
qmp() { printf '{"execute":"qmp_capabilities"}\n%s\n' "$1" | socat -t 5 - "UNIX-CONNECT:$QMP" | tail -n +3; }
shot() { qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$1\",\"format\":\"png\"}}" >/dev/null; }
# run a command on the VM serial console (getty on ttyS0; root has no password on the diskless stick);
# its output is read back from the serial log, after WAIT seconds
vmsh() {   # WAIT CMD
    _n=$(wc -c < "$BUILD_DIR/vmtest-serial.log")
    printf '%s\n' "$2" | socat -t 1 - "UNIX-CONNECT:$SER" >/dev/null
    sleep "$1"; tail -c +$((_n + 1)) "$BUILD_DIR/vmtest-serial.log" | tr -d '\r'
}
# std VGA: with virtio-vga the screendumps show only partly redrawn frames
qemu-system-x86_64 -enable-kvm -cpu host -m 2048 -smp 2 \
    -drive file="$IMG",format=raw,if=none,id=s -device qemu-xhci -device usb-storage,drive=s \
    -vga std -display none -qmp unix:"$QMP",server,nowait \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0 -chardev socket,id=s0,path="$SER",server=on,wait=off,logfile="$BUILD_DIR/vmtest-serial.log" -serial chardev:s0 &
QPID=$!
# grd must be running whatever happens to the test
trap 'kill $QPID 2>/dev/null; rm -f "$IMG" "$SER" "$QMP"; systemctl --user start gnome-remote-desktop' EXIT
trap 'exit 130' INT TERM
fails=0; check() { if eval "$2"; then echo "PASS: $1"; else echo "FAIL: $1"; fails=$((fails+1)); fi; }
wait_for() { i=0; while [ $i -lt "$1" ]; do eval "$2" && return 0; sleep 2; i=$((i+2)); done; return 1; }

check "virtual monitor appears" 'wait_for 120 "[ -n \"\$(monitors)\" ]"'
sleep 8   # let the first frames arrive
shot "$BUILD_DIR/vmtest-connected.png"
systemctl --user stop gnome-remote-desktop
check "monitor gone when grd stops" 'wait_for 20 "[ -z \"\$(monitors)\" ]"'
sleep 4   # let sd-client write the new status
shot "$BUILD_DIR/vmtest-reconnecting.png"
systemctl --user start gnome-remote-desktop
check "reconnects by itself" 'wait_for 60 "[ -n \"\$(monitors)\" ]"'
echo "Screenshots: $BUILD_DIR/vmtest-*.png (connected = desktop, reconnecting = status text)"
if [ "$KEEP" = 1 ]; then
    echo "VM running (PID $QPID, QMP $QMP). Press Enter to print FreeRDP exit codes and stop it."
    read -r _ || true
    vmsh 3 root >/dev/null; vmsh 2 'grep -h "sd-client" /var/log/messages | tail -n 20'
fi
[ "$fails" -eq 0 ]
