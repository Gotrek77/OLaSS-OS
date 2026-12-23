#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# sd-identity: one identity file per laptop on the stick, saved again when a pairing changes it.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/stick/files/sd-identity-lib.sh"
d=$(test_tmpdir)

# --- sd_machine_key ------------------------------------------------------------------------------
sys() { rm -rf "$d/sys"; mkdir -p "$d/sys/class/dmi/id" "$d/sys/class/net/lo" "$d/sys/class/net/wlan0/device" "$d/sys/class/net/eth0/device"
    printf '%s\n' "$1" > "$d/sys/class/dmi/id/product_uuid"; echo 00:00:00:00:00:00 > "$d/sys/class/net/lo/address"
    echo 00:aa:00:00:00:02 > "$d/sys/class/net/wlan0/address"; echo "${2:-00:aa:00:00:00:01}" > "$d/sys/class/net/eth0/address"; sd_machine_key "$d/sys"; }
a=$(sys 4C4C4544-0042-3510-8054-B4C04F4A3732)
assert_eq 16 "${#a}" "key: 16 characters"
assert_eq "$a" "$(sys 4c4c4544-0042-3510-8054-b4c04f4a3732 00:aa:00:00:00:09)" "key: from the firmware's UUID, whatever its case"
assert_status 1 "key: another laptop, another key" -- test "$a" = "$(sys 4C4C4544-0042-3510-8054-B4C04F4A3733)"
z=$(sys 00000000-0000-0000-0000-000000000000)
assert_eq "$z" "$(sys FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF)" "key: a UUID nobody filled in is ignored"
assert_status 1 "key: then the network card counts" -- test "$z" = "$(sys 00000000-0000-0000-0000-000000000000 00:aa:00:00:00:00)"

# --- load and watch, with fakes for everything that needs root or a stick ------------------------
mkdir "$d/bin" "$d/media"
fake() { printf '#!/bin/sh\n%s\n' "$2" > "$d/bin/$1"; chmod +x "$d/bin/$1"; }
fake logger 'shift 2; echo "$*" >> "$T/log"'
fake blkid 'echo "$1: LABEL=\"OLASS\" UUID=\"1234-ABCD\" TYPE=\"vfat\""'
fake findfs '[ -e "$T/plugged" ] && echo /dev/sdb1'
# The stick's partition is $T/media, wherever it is mounted: a link stands for a second mount.
fake mount 'echo "mount $*" >> "$T/mounts.log"; [ "$1" = -o ] || { rmdir "$4" && ln -s "$T/media" "$4"; }'
fake umount 'echo "umount $*" >> "$T/mounts.log"; rm "$1" && mkdir "$1"'
fake as_user 'sh -c "$1"'
# install -o needs root: drop the owner.
fake install 'n=""; for a; do case $a in -o|-g) skip=1 ;; *) [ -n "${skip:-}" ] && skip="" || n="$n $a" ;; esac; done; exec /usr/bin/install $n'
fake olass 'case $1 in od-services) [ -s "$2" ] || echo "{new identity}" > "$2"; echo "<services for $(cat "$2")>" ;; esac'
run() { T=$d PATH="$d/bin:$PATH" SD_IDENTITY_LIB="$ROOT/stick/files/sd-identity-lib.sh" SD_IDENTITY_DIR="$d/ram" SD_IDENTITY_STATE="$d/state" \
    SD_SERVICES="$d/olass.service" SD_NOTE_FILE="$d/note" SD_OLASS="$d/bin/olass" SD_MOUNTS="$d/mounts" SD_AS_USER="$d/bin/as_user" SD_SYS="$d/sys" \
    SD_CONF=/dev/null SD_POLL_S=0 SD_MAX_ROUNDS=${ROUNDS:-1} sh "$ROOT/stick/files/sd-identity" "$@"; }
key=$(sys 4C4C4544-0042-3510-8054-B4C04F4A3732)
saved() { cat "$d/media/olass/$key.json" 2>/dev/null; }
echo "/dev/sdb1 $d/media vfat ro 0 0" > "$d/mounts"; : > "$d/plugged"

run load "$d/media"
assert_eq "{new identity}" "$(saved)" "first boot: a new identity, saved on the stick"
assert_eq "<services for {new identity}>" "$(cat "$d/olass.service")" "announced"
assert_eq "mount -o remount,rw $d/media,mount -o remount,ro $d/media" "$(paste -sd, "$d/mounts.log")" "written through the boot mount, read-only again"
rm -rf "$d/ram" "$d/state" "$d/mounts.log"
run load "$d/media"
assert_eq "{new identity}" "$(cat "$d/ram/identity.json")" "next boot: the same identity"
assert_eq "" "$(cat "$d/mounts.log" 2>/dev/null)" "next boot: nothing written"
assert_eq 600 "$(stat -c %a "$d/ram/identity.json")" "readable by its user only"

fake as_user 'echo x >> "$T/reads"; sh -c "$1"'
ROUNDS=4 run watch
assert_eq "" "$(cat "$d/mounts.log" 2>/dev/null)" "no change: the stick is left alone"
assert_eq x "$(cat "$d/reads")" "no change: the file is read only once"
echo "{paired}" > "$d/ram/identity.json"; : > "$d/mounts"   # sd-toram let the stick go.
run watch
assert_eq "{paired}" "$(saved)" "pairing saved on the stick, mounted again"
assert_eq "mount -t vfat /dev/sdb1 $d/state/stick,umount $d/state/stick" "$(paste -sd, "$d/mounts.log")" "and unmounted"
assert_eq "" "$(cat "$d/note" 2>/dev/null)" "saved: nothing to say"

echo "{paired twice}" > "$d/ram/identity.json"; rm "$d/plugged"
ROUNDS=3 run watch
assert_eq "{paired}" "$(saved)" "no stick: not saved"
assert_contains "$(cat "$d/note")" "until this laptop is switched off" "no stick: said on the screen"
assert_eq 1 "$(grep -c "no stick" "$d/log")" "no stick: said once"
: > "$d/plugged"; run watch
assert_eq "{paired twice}" "$(saved)" "saved when the stick comes back"

rm "$d/ram/identity.json"; run watch
assert_eq "{paired twice}" "$(saved)" "a missing file never replaces the saved one"
assert_status 2 "no command: usage" -- run
test_done
