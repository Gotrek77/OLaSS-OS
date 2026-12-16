#!/bin/sh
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
assert_status 1 "regular file refused" -- ws_pick_disk "$ROOT/build/seconddisplay.img"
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
test_done
