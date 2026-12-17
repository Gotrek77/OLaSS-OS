#!/bin/sh
# Write build/seconddisplay.img + sd.conf (host conf + wifi) on a USB stick.
# Usage: ./write-stick.sh           the only USB disk attached (asks for the sudo password)
#        ./write-stick.sh /dev/sdX  when there are more
# Reads the host conf from SD_CONF_SRC (default /home/$SUDO_USER/.config/seconddisplay/sd.conf).
# Messages in the desktop's language (LANG, or SD_LANG); asks the stick's language and stores it as SD_LANG.
set -u   # no -e: the guards answer with their exit status
DIR=$(cd "$(dirname "$0")" && pwd) || exit 1
SD_LANG_DIR=${SD_LANG_DIR:-$DIR/lang}
. "$SD_LANG_DIR/i18n.sh"
MAX_BYTES=300000000000        # bigger than this it is somebody's disk, not a stick
IMG_BYTES=1073741824          # build-stick.sh IMG_SIZE=1G
FAT_OFFSET=1048576            # the FAT partition starts at sector 2048
CHECK_BYTES=1048576           # read-back: MBR + boot area, before sd.conf's FAT data
WORD=$(msg ws_confirm_word)   # typed to confirm the erase

field() { lsblk -dnbo "$2" "$1" 2>/dev/null | sed 's/^ *//; s/ *$//'; }   # field DISK COLUMN
ws_usb_disks() { lsblk -dnpo NAME,TYPE,TRAN | awk '$2 == "disk" && $3 == "usb" { print $1 }'; }
ws_check_target() {   # DISK SIZE_BYTES TRAN
    case $2 in ''|*[!0-9]*) return 1 ;; esac
    [ "$3" = usb ] && [ "$2" -le "$MAX_BYTES" ]
}
ws_pick_disk() {   # ARG (may be empty): print the whole USB disk to write, or fail
    _disks=$(ws_usb_disks)
    [ -n "$_disks" ] || { msg ws_no_stick >&2; return 1; }
    if [ -n "$1" ]; then
        echo "$_disks" | grep -qxF -- "$1" || { msg ws_not_usb_disk "$1" "$(echo $_disks)" >&2; return 1; }
        echo "$1"
    elif [ "$(echo "$_disks" | wc -l)" -eq 1 ]; then
        echo "$_disks"
    else
        msg ws_many_disks "$(echo $_disks)" >&2
        return 1
    fi
}
# stdin: mountpoints. Prints those that are not desktop mounts of a removable disk (/, /boot, swap...).
ws_foreign_mounts() { sed 's/^ *//; s/ *$//; /^$/d' | grep -vE '^(/run/media|/media|/mnt)/'; }
ws_confirm() {   # WORD: true only for that very word
    msg_n ws_confirm "$1"
    IFS= read -r _answer && [ "$_answer" = "$1" ]
}
identity() { echo "$(field "$1" MODEL) | $(field "$1" SERIAL) | $(field "$1" SIZE)"; }
ws_stacked() { sed 's/^ *//; s/ *$//' | grep -qE '^(crypt|lvm|raid.*)$'; }   # stdin: lsblk TYPE column
ws_recheck() {   # DISK WHO: still the same USB stick, with no LUKS/LVM/RAID on it
    [ "$(identity "$1")" = "$2" ] && [ "$(field "$1" TRAN)" = usb ] && ! lsblk -nlo TYPE "$1" | ws_stacked
}
ws_bytes() { printf %s "$1" | LC_ALL=C wc -c | tr -d ' '; }
ws_count_bad() { printf %s "$1" | LC_ALL=C tr -d "$2" | wc -c | tr -d ' '; }   # bytes of $1 outside set $2
ws_make_conf() {   # SRC SSID PSK OUT [LANG]
    # SSID: 1-32 bytes, no control characters. PSK: 8-63 printable ASCII (WPA passphrase).
    # '"' would break the quoted wpa_supplicant.conf the stick generates (sd_net_wpa_conf).
    case "$2$3" in *'"'*) return 1 ;; esac
    if [ -n "$2" ]; then
        [ "$(ws_bytes "$2")" -le 32 ] && [ "$(printf %s "$2" | LC_ALL=C tr -dc '[:cntrl:]' | wc -c)" -eq 0 ] || return 1
        [ "$(ws_bytes "$3")" -ge 8 ] && [ "$(ws_bytes "$3")" -le 63 ] && [ "$(ws_count_bad "$3" ' -~')" -eq 0 ] || return 1
    fi
    [ -r "$1" ] || return 1
    case ${5:-} in ''|[a-z][a-z]) ;; *) return 1 ;; esac   # a language code: two lowercase letters
    # awk: always ends lines with \n, and drops stale wifi/language lines (the last key would win on the stick)
    (umask 077; awk '!/^(WIFI_SSID|WIFI_PSK|SD_LANG)=/' "$1" > "$4" || exit 1
     if [ -n "${5:-}" ]; then printf 'SD_LANG=%s\n' "$5" >> "$4"; fi
     if [ -n "$2" ]; then printf 'WIFI_SSID=%s\nWIFI_PSK=%s\n' "$2" "$3" >> "$4"; fi)
}
ws_ask_lang() {   # DEFAULT: print the stick's language; empty answer = DEFAULT, asks again until valid
    _langs=$(sd_lang_list | paste -sd/ -)
    while msg_n ws_lang_ask "$_langs" "$1" >&2; IFS= read -r _l; do
        [ -n "$_l" ] || _l=$1
        sd_lang_valid "$_l" && { echo "$_l"; return 0; }
    done
    return 1
}
ws_pubkey_ok() {   # FILE: exactly one OpenSSH public key line (the Debug boot's root login)
    [ "$(grep -c "" "$1")" -le 1 ] &&
        LC_ALL=C grep -qxE '(ssh-(ed25519|rsa)|ecdsa-sha2-nistp(256|384|521)) [A-Za-z0-9+/]+={0,2}( [ -~]*)?' "$1"
}
[ "${WS_LIB:-0}" = 1 ] && return 0

die() { printf '%s %s\n' "$(msg ws_error)" "$(msg "$@")" >&2; exit 1; }   # die KEY [ARGS...]
# sudo drops the environment: carry SD_CONF_SRC, SD_DEBUG_KEY and the language across explicitly.
[ "$(id -u)" = 0 ] || exec sudo -- env SD_CONF_SRC="${SD_CONF_SRC:-}" SD_DEBUG_KEY="${SD_DEBUG_KEY:-}" SD_LANG="$SD_LANG" \
    "$DIR/${0##*/}" "$@"
mounts() { lsblk -nlo MOUNTPOINTS "$1" | sed 's/^ *//; s/ *$//; /^$/d'; }

for tool in lsblk awk dd cmp blockdev flock mcopy mtype mdir umount stty; do
    command -v "$tool" >/dev/null || die ws_missing_tool "$tool"
done

# --- the image and the conf ----------------------------------------------------------------
IMG="$DIR/build/seconddisplay.img"
SRC=${SD_CONF_SRC:-/home/${SUDO_USER:-$USER}/.config/seconddisplay/sd.conf}
[ -f "$IMG" ] || die ws_no_image "$IMG"
[ "$(stat -c %s "$IMG")" = "$IMG_BYTES" ] || die ws_image_size
mdir -i "$IMG@@$FAT_OFFSET" :: >/dev/null 2>&1 || die ws_image_foreign
[ -s "$SRC" ] || die ws_no_conf "$SRC"
(. "$DIR/stick/files/sd-client-lib.sh"; sd_conf_load "$SRC") || die ws_conf_invalid "$SRC"
# optional: public key allowed to log in as root over SSH, only when the stick boots the Debug entry
KEY=${SD_DEBUG_KEY:-/home/${SUDO_USER:-$USER}/.config/seconddisplay/debug_ed25519.pub}
if [ -f "$KEY" ]; then
    ws_pubkey_ok "$KEY" || die ws_bad_key "$KEY"
    msg ws_debug_ssh "$KEY"
else
    KEY=""
fi

# --- the stick -----------------------------------------------------------------------------
dev=$(ws_pick_disk "${1:-}") || die ws_no_disk
[ -b "$dev" ] || die ws_not_disk "$dev"
size=$(field "$dev" SIZE)
who=$(identity "$dev")
ws_check_target "$dev" "$size" "$(field "$dev" TRAN)" ||
    die ws_not_stick "$dev" "$who"
[ "$(field "$dev" RO)" = 0 ] || die ws_readonly "$dev"
! lsblk -nlo TYPE "$dev" | ws_stacked || die ws_stacked "$dev"
strange=$(mounts "$dev" | ws_foreign_mounts)
[ -z "$strange" ] || die ws_in_use "$dev" "$(echo $strange)"

t=$(mktemp -d) || die ws_mktemp
trap 'stty echo 2>/dev/null; rm -rf "$t"' EXIT
trap 'exit 130' INT TERM HUP

echo
msg ws_stick "$dev"
msg ws_stick_info "$(field "$dev" MODEL)" "$((size / 1000000000))" "$(field "$dev" SERIAL)"
msg ws_image "$(date -r "$IMG" "+$(msg ws_date_fmt)")"
msg ws_erase
lsblk -o NAME,SIZE,FSTYPE,LABEL "$dev"
echo
ws_confirm "$WORD" || die ws_cancelled

stick_lang=$(ws_ask_lang "$SD_LANG") || die ws_cancelled
msg_n ws_wifi_ssid
IFS= read -r ssid || die ws_cancelled
psk=""
if [ -n "$ssid" ]; then
    msg_n ws_wifi_psk
    stty -echo
    IFS= read -r psk || psk=""
    stty echo; echo
fi
ws_make_conf "$SRC" "$ssid" "$psk" "$t/sd.conf" "$stick_lang" || die ws_bad_wifi
unset psk

# --- write ---------------------------------------------------------------------------------
# The lock keeps udev, so the desktop, from mounting the partitions while we write them.
exec 9< "$dev" && flock -n 9 || die ws_busy "$dev"
[ "$(identity "$dev")" = "$who" ] || die ws_changed
# the stick may have been mounted elsewhere while we asked the questions
strange=$(mounts "$dev" | ws_foreign_mounts)
[ -z "$strange" ] || die ws_in_use_nowrite "$dev" "$(echo $strange)"
mounts "$dev" | while IFS= read -r m; do umount -- "$m"; done
[ -z "$(mounts "$dev")" ] || die ws_umount "$dev"
ws_recheck "$dev" "$who" || die ws_changed

unusable() { die ws_unusable "$(msg "$1")"; }   # unusable KEY: the stick was half written
trap 'unusable ws_interrupted' INT TERM HUP
msg ws_writing
dd if="$IMG" of="$dev" bs=4M conv=fsync status=progress || unusable ws_write_failed
mcopy -o -i "$dev@@$FAT_OFFSET" "$t/sd.conf" ::sd.conf || unusable ws_copy_conf_failed
[ -z "$KEY" ] || mcopy -o -i "$dev@@$FAT_OFFSET" "$KEY" ::sd-debug.pub || unusable ws_copy_key_failed
sync
msg ws_verifying
blockdev --flushbufs "$dev"
cmp -n "$CHECK_BYTES" "$IMG" "$dev" >/dev/null ||
    unusable ws_readback
mtype -i "$dev@@$FAT_OFFSET" ::sd.conf | cmp -s - "$t/sd.conf" || unusable ws_conf_unreadable
trap 'exit 130' INT TERM HUP
exec 9<&-
echo
msg ws_done
if udisksctl power-off -b "$dev" >/dev/null 2>&1; then msg ws_unplug; else msg ws_eject; fi
