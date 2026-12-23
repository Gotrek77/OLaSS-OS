#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The guards are tested as functions only: never as root, never against a real disk.
[ "$(id -u)" != 0 ] || { echo "write-stick.test.sh: refusing to run as root" >&2; exit 1; }
WS_LIB=1; export WS_LIB   # exported: the sh -c subshells below source it too
. "$ROOT/write-stick.sh"
. "$ROOT/stick/files/sd-client-lib.sh"
d=$(test_tmpdir)

# --- ws_check_target: USB only, at most 300 GB -------------------------------------------
assert_status 0 "usb 32GB ok" -- ws_check_target /dev/sdb 32000000000 usb
assert_status 0 "usb 300GB ok" -- ws_check_target /dev/sdb 300000000000 usb
assert_status 1 "sata refused" -- ws_check_target /dev/sda 32000000000 sata
assert_status 1 "nvme refused" -- ws_check_target /dev/nvme0n1 512000000000 nvme
assert_status 1 "empty transport refused" -- ws_check_target /dev/sdb 32000000000 ""
assert_status 1 "huge usb refused" -- ws_check_target /dev/sdb 1000000000000 usb
assert_status 1 "unknown size refused" -- ws_check_target /dev/sdb "" usb
assert_status 1 "non-numeric size refused" -- ws_check_target /dev/sdb 32G usb

# --- ws_usb_disks / ws_pick_disk: lsblk stubbed via PATH ---------------------------------
bin="$d/bin"; mkdir -p "$bin"
cat > "$bin/lsblk" <<'EOF'
#!/bin/sh
cat "$LSBLK_OUT"
EOF
chmod +x "$bin/lsblk"
export LSBLK_OUT="$d/lsblk"
printf '/dev/sda   disk sata\n/dev/nvme0n1 disk nvme\n/dev/sdb   disk usb\n/dev/sr0 rom usb\n' > "$LSBLK_OUT"
assert_eq "/dev/sdb" "$(PATH="$bin:$PATH" ws_usb_disks)" "only usb disks listed"
assert_eq "/dev/sdb" "$(PATH="$bin:$PATH" ws_pick_disk "")" "the only usb disk picked"
assert_eq "/dev/sdb" "$(PATH="$bin:$PATH" ws_pick_disk /dev/sdb)" "named usb disk accepted"
PATH="$bin:$PATH"; export PATH
assert_status 1 "named sata disk refused" -- ws_pick_disk /dev/sda
assert_status 1 "partition refused" -- ws_pick_disk /dev/sdb1
assert_status 1 "regular file refused" -- ws_pick_disk "$ROOT/build/olass-os.img"
printf '/dev/sdb disk usb\n/dev/sdc disk usb\n' > "$LSBLK_OUT"
assert_status 1 "two usb disks, none named: refused" -- ws_pick_disk ""
assert_eq "/dev/sdc" "$(ws_pick_disk /dev/sdc)" "two usb disks, one named: accepted"
printf '/dev/sda disk sata\n' > "$LSBLK_OUT"
assert_status 1 "no usb disk: refused" -- ws_pick_disk ""

# --- ws_foreign_mounts: only desktop mounts may be unmounted -----------------------------
assert_eq "" "$(printf '/run/media/u/STICK\n/media/x\n/mnt/y\n\n' | ws_foreign_mounts)" "desktop mounts are not foreign"
assert_eq "/" "$(printf '/run/media/u/A\n/\n' | ws_foreign_mounts)" "root is foreign"
assert_eq "/boot" "$(printf '/boot\n' | ws_foreign_mounts)" "boot is foreign"
assert_eq "/boot/efi" "$(printf '/boot/efi\n' | ws_foreign_mounts)" "efi is foreign"
assert_eq "[SWAP]" "$(printf '[SWAP]\n' | ws_foreign_mounts)" "swap is foreign"
assert_eq "/home" "$(printf '/home\n' | ws_foreign_mounts)" "home is foreign"
assert_eq "/mntx" "$(printf '/mntx\n' | ws_foreign_mounts)" "prefix lookalike is foreign"

# --- ws_stacked: LUKS / LVM / RAID anywhere in the disk tree --------------------------
assert_status 1 "plain partitions ok" -- sh -c 'printf "disk\npart\npart\n" | { . "$1"; ws_stacked; }' _ "$ROOT/write-stick.sh"
assert_status 0 "crypt refused" -- sh -c 'printf "disk\npart\ncrypt\n" | { . "$1"; ws_stacked; }' _ "$ROOT/write-stick.sh"
assert_status 0 "lvm refused" -- sh -c 'printf "disk\npart\n  lvm \n" | { . "$1"; ws_stacked; }' _ "$ROOT/write-stick.sh"
assert_status 0 "raid1 refused" -- sh -c 'printf "disk\npart\nraid1\n" | { . "$1"; ws_stacked; }' _ "$ROOT/write-stick.sh"

# --- ws_recheck: right before dd, the same USB stick, nothing stacked on it --------------
cat > "$bin/lsblk" <<'EOF2'
#!/bin/sh
case "$*" in
    *TYPE*) printf 'disk\npart\n%s\n' "${FAKE_EXTRA:-part}" ;;
    *MODEL*) echo "${FAKE_MODEL:-Cruzer}" ;;
    *SERIAL*) echo 4C53 ;;
    *SIZE*) echo 32000000000 ;;
    *TRAN*) echo "${FAKE_TRAN:-usb}" ;;
esac
EOF2
chmod +x "$bin/lsblk"
who=$(identity /dev/sdb)
assert_eq "Cruzer | 4C53 | 32000000000" "$who" "identity = model, serial, size"
assert_status 0 "same stick: ok" -- ws_recheck /dev/sdb "$who"
assert_status 1 "other stick: refused" -- env FAKE_MODEL=Other sh -c '. "$1"; ws_recheck /dev/sdb "$2"' _ "$ROOT/write-stick.sh" "$who"
assert_status 1 "no longer usb: refused" -- env FAKE_TRAN=sata sh -c '. "$1"; ws_recheck /dev/sdb "$2"' _ "$ROOT/write-stick.sh" "$who"
assert_status 1 "LUKS appeared: refused" -- env FAKE_EXTRA=crypt sh -c '. "$1"; ws_recheck /dev/sdb "$2"' _ "$ROOT/write-stick.sh" "$who"

# --- main flow order: after the lock, mounts checked again; identity re-checked right before dd
lineof() { grep -n -m1 -F -- "$1" "$ROOT/write-stick.sh" | cut -d: -f1; }
l_flock=$(lineof 'flock -n 9'); l_foreign=$(awk -v f="$l_flock" 'NR > f && /ws_foreign_mounts/ { print NR; exit }' "$ROOT/write-stick.sh")
l_umount=$(lineof 'umount -- "$m"'); l_recheck=$(lineof 'ws_recheck "$dev" "$who"'); l_dd=$(lineof 'dd if="$IMG"')
assert_status 0 "foreign mounts re-checked after the lock" -- test -n "$l_foreign" -a "${l_foreign:-0}" -lt "$l_umount"
assert_status 0 "identity re-checked after unmounting" -- test -n "$l_recheck" -a "${l_recheck:-0}" -gt "$l_umount"
assert_status 0 "identity re-checked right before dd" -- test "${l_recheck:-999}" -lt "$l_dd"
assert_eq 1 "$(grep -c 'ws_stacked' "$ROOT/write-stick.sh" | awk '{print ($1 >= 3)}')" "stacked check used in the main flow too"

# --- ws_confirm: only the exact word -----------------------------------------------------
assert_status 0 "exact word confirms" -- sh -c '. "$1"; echo SCRIVI | ws_confirm SCRIVI' _ "$ROOT/write-stick.sh"
assert_status 1 "lowercase word refused" -- sh -c '. "$1"; echo scrivi | ws_confirm SCRIVI' _ "$ROOT/write-stick.sh"
assert_status 1 "word with space refused" -- sh -c '. "$1"; echo " SCRIVI" | ws_confirm SCRIVI' _ "$ROOT/write-stick.sh"
assert_status 1 "empty answer refused" -- sh -c '. "$1"; echo | ws_confirm SCRIVI' _ "$ROOT/write-stick.sh"
assert_status 1 "EOF refused" -- sh -c '. "$1"; ws_confirm SCRIVI </dev/null' _ "$ROOT/write-stick.sh"

# --- ws_make_conf: host conf + wifi, parsed back by the stick's own parser --------------
printf 'SD_HOST=h\nSD_USER=u\nSD_PASS=Abcdefghijklmnop\nSD_CERT_SHA256=%s\n' "$(printf 'c%.0s' $(seq 64))" > "$d/src"
ws_make_conf "$d/src" "Casa" "password123" "$d/out"
assert_contains "$(cat "$d/out")" "WIFI_SSID=Casa" "ssid written"
assert_contains "$(cat "$d/out")" "SD_HOST=h" "host conf kept"
assert_status 0 "stick parser accepts the conf" -- sd_conf_load "$d/out"
assert_eq "600" "$(stat -c %a "$d/out")" "conf is mode 600"
assert_status 1 "short psk refused" -- ws_make_conf "$d/src" "Casa" "short" "$d/o2"
assert_status 1 "64-char psk refused" -- ws_make_conf "$d/src" "Casa" "$(printf 'a%.0s' $(seq 64))" "$d/o2"
assert_status 0 "63-char psk ok" -- ws_make_conf "$d/src" "Casa" "$(printf 'a%.0s' $(seq 63))" "$d/o2"
assert_status 0 "8-char psk ok" -- ws_make_conf "$d/src" "Casa" "12345678" "$d/o2"
assert_status 1 "ssid without psk refused" -- ws_make_conf "$d/src" "Casa" "" "$d/o2"
assert_status 1 "quote refused" -- ws_make_conf "$d/src" 'a"b' "password123" "$d/o3"
assert_status 1 "quote in psk refused" -- ws_make_conf "$d/src" "Casa" 'pass"word123' "$d/o3"
assert_status 1 "newline refused" -- ws_make_conf "$d/src" "Casa" "pass
word123" "$d/o3"
# lengths in bytes, PSK printable ASCII only, no control characters anywhere
E16=$(printf 'è%.0s' $(seq 16)); E17=$(printf 'è%.0s' $(seq 17))
assert_status 0 "32-byte utf-8 ssid ok" -- ws_make_conf "$d/src" "$E16" "password123" "$d/o3"
assert_status 1 "33-byte utf-8 ssid refused" -- ws_make_conf "$d/src" "$E17" "password123" "$d/o3"
assert_status 0 "32-byte ascii ssid ok" -- ws_make_conf "$d/src" "$(printf 's%.0s' $(seq 32))" "password123" "$d/o3"
assert_status 1 "33-byte ascii ssid refused" -- ws_make_conf "$d/src" "$(printf 's%.0s' $(seq 33))" "password123" "$d/o3"
assert_status 1 "tab in ssid refused" -- ws_make_conf "$d/src" "$(printf 'Ca\tsa')" "password123" "$d/o3"
assert_status 1 "tab in psk refused" -- ws_make_conf "$d/src" "Casa" "$(printf 'pass\tword123')" "$d/o3"
assert_status 1 "non-ascii psk refused" -- ws_make_conf "$d/src" "Casa" "passwordè12" "$d/o3"
assert_status 1 "63 bytes but 32 chars psk refused" -- ws_make_conf "$d/src" "Casa" "$(printf 'è%.0s' $(seq 31))a" "$d/o3"
assert_status 0 "psk with space and symbols ok" -- ws_make_conf "$d/src" "Casa" 'p@ss w0rd~!' "$d/o3"
assert_status 1 "missing source refused" -- ws_make_conf "$d/nope" "" "" "$d/o3"
assert_status 0 "cable only ok" -- ws_make_conf "$d/src" "" "" "$d/o4"
assert_eq "" "$(sd_conf_get "$d/o4" WIFI_SSID)" "cable only: no ssid"
assert_status 0 "cable only: stick parser accepts" -- sd_conf_load "$d/o4"

# Values are written raw: the stick's sed parser reads them back byte for byte.
ws_make_conf "$d/src" " My Wifi=2 " 'p&s\w =rd$x' "$d/o5"
assert_eq " My Wifi=2 " "$(sd_conf_get "$d/o5" WIFI_SSID)" "ssid read back exact"
assert_eq 'p&s\w =rd$x' "$(sd_conf_get "$d/o5" WIFI_PSK)" "psk read back exact"

# A source without a final newline must not glue WIFI_SSID onto its last line.
printf 'SD_HOST=h\nSD_USER=u\nSD_PASS=Abcdefghijklmnop\nSD_CERT_SHA256=%s' "$(printf 'c%.0s' $(seq 64))" > "$d/src2"
ws_make_conf "$d/src2" "Casa" "password123" "$d/o6"
assert_status 0 "no final newline: stick parser accepts" -- sd_conf_load "$d/o6"
assert_eq "Casa" "$(sd_conf_get "$d/o6" WIFI_SSID)" "no final newline: ssid on its own line"

# Stale wifi lines in the source are dropped: cable only means no wifi.
{ cat "$d/src"; printf 'WIFI_SSID=Old\nWIFI_PSK=oldpassword\n'; } > "$d/src3"
ws_make_conf "$d/src3" "" "" "$d/o7"
assert_eq "" "$(sd_conf_get "$d/o7" WIFI_SSID)" "stale ssid dropped"
assert_eq "" "$(sd_conf_get "$d/o7" WIFI_PSK)" "stale psk dropped"

# The stick's language: written as SD_LANG, a stale one dropped, only a two-letter code accepted.
{ cat "$d/src"; printf 'SD_LANG=en\n'; } > "$d/src4"
ws_make_conf "$d/src4" "" "" "$d/o8" it
assert_eq it "$(sd_conf_get "$d/o8" SD_LANG)" "language written"
assert_eq 1 "$(grep -c '^SD_LANG=' "$d/o8")" "stale language dropped"
assert_status 0 "language: stick parser accepts" -- sd_conf_load "$d/o8"
ws_make_conf "$d/src4" "" "" "$d/o9"
assert_eq "" "$(sd_conf_get "$d/o9" SD_LANG)" "no language given: none written"
assert_status 1 "path as language refused" -- ws_make_conf "$d/src" "" "" "$d/o10" ../x
assert_eq it "$(printf '\n' | ws_ask_lang it 2>/dev/null)" "language: empty answer = default"
assert_eq en "$(printf 'xx\nen\n' | ws_ask_lang it 2>/dev/null)" "language: asked again until valid"
assert_status 1 "language: EOF cancels" -- ws_ask_lang it </dev/null

# The client: written as SD_CLIENT over a stale one; without it the source's line stays.
{ cat "$d/src"; printf 'SD_CLIENT=freerdp\n'; } > "$d/src5"
ws_make_conf "$d/src5" "Casa" "password123" "$d/o11" it olass
assert_eq olass "$(sd_conf_get "$d/o11" SD_CLIENT)" "client written"
assert_eq 1 "$(grep -c '^SD_CLIENT=' "$d/o11")" "stale client dropped"
assert_eq Casa "$(sd_conf_get "$d/o11" WIFI_SSID)" "client: wifi still written"
assert_eq "600" "$(stat -c %a "$d/o11")" "client: conf still mode 600"
assert_status 0 "client: stick parser accepts" -- sd_conf_load "$d/o11"
printf 'SD_CLIENT=olass\n' | cat "$d/src" - > "$d/src6"
ws_make_conf "$d/src6" "" "" "$d/o12" it
assert_eq olass "$(sd_conf_get "$d/o12" SD_CLIENT)" "no client given: the source's one kept"
# opendisplay: the host's name and password stay out of the stick, or there is no host at all.
ws_make_conf "$d/src5" "Casa" "password123" "$d/o14" it opendisplay
assert_eq "SD_LANG=it SD_CLIENT=opendisplay WIFI_SSID=Casa WIFI_PSK=password123" "$(paste -sd' ' "$d/o14")" "opendisplay: nothing about the host"
ws_make_conf /dev/null "" "" "$d/o15" it opendisplay
assert_eq "SD_LANG=it SD_CLIENT=opendisplay" "$(paste -sd' ' "$d/o15")" "opendisplay without a host configuration"
assert_status 0 "opendisplay: stick parser accepts" -- sd_conf_load "$d/o15"
printf 'SD_CLIENT=opendisplay\n' | cat "$d/src" - > "$d/src7"
ws_make_conf "$d/src7" "" "" "$d/o16" it
assert_eq h "$(sd_conf_get "$d/o16" SD_HOST)" "opendisplay in the host configuration: FreeRDP kept as a fallback"
assert_status 1 "unknown client refused" -- ws_make_conf "$d/src" "" "" "$d/o13" it cage

# --- ws_parse_args: [--client freerdp|olass] [DISK], in any order -------------------------
args() { ws_parse_args "$@" && echo "$WS_CLIENT|$WS_DISK"; }
assert_eq "|" "$(args)" "no arguments"
assert_eq "|/dev/sdb" "$(args /dev/sdb)" "disk only"
assert_eq "olass|/dev/sdb" "$(args --client olass /dev/sdb)" "client before the disk"
assert_eq "opendisplay|" "$(args --client opendisplay)" "opendisplay client"
assert_eq "freerdp|/dev/sdb" "$(args /dev/sdb --client=freerdp)" "client after the disk, with ="
assert_status 1 "client without a value refused" -- ws_parse_args --client
assert_status 1 "a disk is not a client" -- ws_parse_args --client /dev/sdb
assert_status 1 "unknown client refused in =" -- ws_parse_args --client=x
assert_status 1 "unknown option refused" -- ws_parse_args --force /dev/sdb
assert_status 1 "two disks refused" -- ws_parse_args /dev/sdb /dev/sdc

# --- pairings: kept when a stick is written again ---
fat() { truncate -s 40M "$1" && mformat -i "$1@@$FAT_OFFSET" -T 65536 -F ::; }
if command -v mformat >/dev/null; then
    fat "$d/old.img"; fat "$d/new.img"; key=0123456789abcdef.json
    mkdir "$d/t0" "$d/t1"
    assert_status 1 "a stick without pairings" -- ws_take_pairings "$d/old.img" "$d/t0"
    echo mine > "$d/$key"; echo other > "$d/evil.json"
    mmd -i "$d/old.img@@$FAT_OFFSET" ::olass
    mcopy -i "$d/old.img@@$FAT_OFFSET" "$d/$key" "$d/evil.json" ::olass/
    assert_status 0 "pairings taken" -- ws_take_pairings "$d/old.img" "$d/t1"
    assert_eq "$key" "$(ls "$d/t1/olass")" "only the names of sd-identity"
    assert_status 0 "pairings put back" -- ws_put_pairings "$d/new.img" "$d/t1"
    assert_eq mine "$(mtype -i "$d/new.img@@$FAT_OFFSET" "::olass/$key")" "the same content"
    assert_status 1 "not a FAT disk" -- ws_take_pairings "$d/src" "$d/t0"
fi

# --- ws_pubkey_ok: one OpenSSH public key line, copied to the stick for the Debug boot ---
printf 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleKey0123456789abcdefghijklmnopqr me@host\n' > "$d/k1"
assert_status 0 "ed25519 key accepted" -- ws_pubkey_ok "$d/k1"
printf 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleKey\n' > "$d/k2"
assert_status 0 "key without comment accepted" -- ws_pubkey_ok "$d/k2"
cat "$d/k1" "$d/k2" > "$d/k3"
assert_status 1 "two keys refused" -- ws_pubkey_ok "$d/k3"
# wc -l counts newlines: without the final one, two keys looked like one line
printf 'ssh-ed25519 AAAAC3Nza a@b\nssh-ed25519 AAAAC3Nzb c@d' > "$d/k3b"
assert_status 1 "two keys without a final newline refused" -- ws_pubkey_ok "$d/k3b"
printf -- '-----BEGIN OPENSSH PRIVATE KEY-----\n' > "$d/k4"
assert_status 1 "private key refused" -- ws_pubkey_ok "$d/k4"
printf 'command="sh" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleKey\n' > "$d/k5"
assert_status 1 "options before the key refused" -- ws_pubkey_ok "$d/k5"
test_done
