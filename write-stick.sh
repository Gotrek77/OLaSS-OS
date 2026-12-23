#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Write build/olass-os.img on a USB stick, then add sd.conf (the host
# configuration made by host-setup.sh, plus wifi and language) to its FAT
# partition.
#
# Usage: ./write-stick.sh            when exactly one USB disk is attached
#        ./write-stick.sh /dev/sdX   when there are more
#        --client freerdp|olass|opendisplay
#                                    the program that shows the host's screen, stored in sd.conf
#                                    as SD_CLIENT (without it: as in the host configuration,
#                                    else freerdp). opendisplay needs no host configuration, and
#                                    leaves the host's name and password out of the stick: the
#                                    laptop is paired with a code. To keep FreeRDP as a fallback,
#                                    put SD_CLIENT=opendisplay in the host configuration instead.
#
# This is the only script in the project that writes a real disk, as root,
# so most of it is guards. The rule is: refuse anything that is not clearly
# a USB stick, show the user what is about to be erased, ask for a typed
# confirmation word, and check again right before writing, because the user
# may have swapped sticks while answering the questions.
#
# The host configuration is read from SD_CONF_SRC, by default
# ~/.config/olass/sd.conf of the user who ran sudo. Messages follow
# the desktop's language (LANG or SD_LANG); the stick's language is asked
# and stored in sd.conf as SD_LANG.
#
# With WS_LIB=1 the script stops after the function definitions, so that
# tests can source it and exercise the guards without root and without disks.
set -u   # No -e: the guards report through their exit status.
DIR=$(cd "$(dirname "$0")" && pwd) || exit 1
SD_LANG_DIR=${SD_LANG_DIR:-$DIR/lang}
. "$SD_LANG_DIR/i18n.sh"
MAX_BYTES=300000000000        # Bigger than this it is somebody's disk.
IMG_BYTES=1073741824          # IMG_SIZE=1G in build-stick.sh.
FAT_OFFSET=1048576            # The FAT partition starts at sector 2048.
CHECK_BYTES=1048576           # Read back MBR + boot area, before sd.conf.
WORD=$(msg ws_confirm_word)   # Typed by the user to confirm the erase.

# Print one lsblk COLUMN of DISK, without padding.
field() { lsblk -dnbo "$2" "$1" 2>/dev/null | sed 's/^ *//; s/ *$//'; }
ws_usb_disks() { lsblk -dnpo NAME,TYPE,TRAN | awk '$2 == "disk" && $3 == "usb" { print $1 }'; }

# ws_check_target DISK SIZE_BYTES TRAN: true for a USB disk of a plausible
# stick size. An unknown or non-numeric size is a refusal, not a pass.
ws_check_target() {
    case $2 in ''|*[!0-9]*) return 1 ;; esac
    [ "$3" = usb ] && [ "$2" -le "$MAX_BYTES" ]
}

# ws_pick_disk ARG: print the whole USB disk to write. With ARG empty there
# must be exactly one USB disk, otherwise we would be guessing; with ARG set
# it must be one of the USB disks, so a partition or /dev/sda is refused.
ws_pick_disk() {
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

# Read mountpoints on stdin and print those that are not where a desktop
# mounts a removable disk. If a "stick" has /, /boot or swap on it, it is
# the running system on a USB disk, and we must not touch it.
ws_foreign_mounts() { sed 's/^ *//; s/ *$//; /^$/d' | grep -vE '^(/run/media|/media|/mnt)/'; }

# ws_parse_args ARGS...: set WS_CLIENT and WS_DISK, empty when not given. The client is one the
# stick knows: anything else would only show up as an invalid sd.conf at boot.
ws_parse_args() {
    WS_CLIENT="" WS_DISK=""
    while [ $# -gt 0 ]; do
        case $1 in
            --client=freerdp|--client=olass|--client=opendisplay) WS_CLIENT=${1#--client=} ;;
            --client)
                case ${2:-} in freerdp|olass|opendisplay) WS_CLIENT=$2; shift ;; *) return 1 ;; esac ;;
            -*) return 1 ;;
            *) [ -z "$WS_DISK" ] || return 1; WS_DISK=$1 ;;
        esac
        shift
    done
}

# ws_confirm WORD: true only if the user types exactly WORD. Pressing Enter,
# "y" or anything else cancels.
ws_confirm() {
    msg_n ws_confirm "$1"
    IFS= read -r _answer && [ "$_answer" = "$1" ]
}

# What we show the user and later compare, to notice a swapped stick.
identity() { echo "$(field "$1" MODEL) | $(field "$1" SERIAL) | $(field "$1" SIZE)"; }

# Read lsblk's TYPE column on stdin: true if the disk carries LUKS, LVM or
# RAID. Those are never sticks we created, and dd under a mapped device
# would corrupt whatever is on top of it.
ws_stacked() { sed 's/^ *//; s/ *$//' | grep -qE '^(crypt|lvm|raid.*)$'; }

# ws_recheck DISK WHO: the last check before dd, done after taking the lock.
ws_recheck() {
    [ "$(identity "$1")" = "$2" ] && [ "$(field "$1" TRAN)" = usb ] && ! lsblk -nlo TYPE "$1" | ws_stacked
}

# ws_take_pairings DISK DIR: copy the laptops' identities (olass/<key>.json,
# see sd-identity) from an OLaSS stick to DIR; false if there are none. What
# is on the stick is not trusted: only names that sd-identity makes.
ws_take_pairings() {
    mkdir -p "$2/olass" || return 1
    for _f in $(mdir -b -i "$1@@$FAT_OFFSET" ::olass 2>/dev/null | sed -n 's/\r$//; s#^::/olass/\([0-9a-f]\{16\}\.json\)$#\1#p'); do
        mcopy -n -i "$1@@$FAT_OFFSET" "::olass/$_f" "$2/olass/$_f" </dev/null || return 1
    done
    [ -n "$(ls "$2/olass")" ]
}

# ws_put_pairings DISK DIR: copy them to the new stick.
ws_put_pairings() {
    mmd -i "$1@@$FAT_OFFSET" ::olass && mcopy -i "$1@@$FAT_OFFSET" "$2"/olass/*.json ::olass/
}

# Length in bytes (not characters) of $1, and the number of its bytes that
# fall outside the tr set $2. Both are used to validate wifi credentials.
ws_bytes() { printf %s "$1" | LC_ALL=C wc -c | tr -d ' '; }
ws_count_bad() { printf %s "$1" | LC_ALL=C tr -d "$2" | wc -c | tr -d ' '; }

# ws_make_conf SRC SSID PSK OUT [LANG] [CLIENT]
#
# Write the stick's sd.conf to OUT: the host configuration SRC, plus the
# language, the client and the wifi network if given. Fail on invalid input.
#
# The wifi credentials end up inside a quoted wpa_supplicant.conf on the
# stick (see sd_net_wpa_conf), so they are checked here, where the user can
# still fix a typo: the SSID is 1-32 bytes without control characters, the
# PSK is a WPA passphrase of 8-63 printable ASCII characters. A '"' in either
# could end the quoted string early, and is refused.
ws_make_conf() {
    case "$2$3" in *'"'*) return 1 ;; esac
    if [ -n "$2" ]; then
        [ "$(ws_bytes "$2")" -le 32 ] && [ "$(printf %s "$2" | LC_ALL=C tr -dc '[:cntrl:]' | wc -c)" -eq 0 ] || return 1
        [ "$(ws_bytes "$3")" -ge 8 ] && [ "$(ws_bytes "$3")" -le 63 ] && [ "$(ws_count_bad "$3" ' -~')" -eq 0 ] || return 1
    fi
    [ -r "$1" ] || return 1
    case ${5:-} in ''|[a-z][a-z]) ;; *) return 1 ;; esac
    case ${6:-} in ''|freerdp|olass|opendisplay) ;; *) return 1 ;; esac
    # The stick reads every key as "last line wins", so stale wifi or
    # language lines in SRC are dropped rather than left to fight with the
    # new ones; the client's only when another one is given. awk also makes sure the last line ends with a newline, which
    # the lines we append rely on.
    (umask 077; awk '!/^(WIFI_SSID|WIFI_PSK|SD_LANG)=/' "$1" > "$4" || exit 1
     if [ -n "${5:-}" ]; then printf 'SD_LANG=%s\n' "$5" >> "$4"; fi
     # Nothing on the stick about a host that this client does not need.
     [ "${6:-}" != opendisplay ] || sed -i '/^SD_\(HOST\|HOST_ADDR\|USER\|PASS\|CERT_SHA256\)=/d' "$4" || exit 1
     if [ -n "${6:-}" ]; then
         sed -i '/^SD_CLIENT=/d' "$4" && printf 'SD_CLIENT=%s\n' "$6" >> "$4" || exit 1
     fi
     if [ -n "$2" ]; then printf 'WIFI_SSID=%s\nWIFI_PSK=%s\n' "$2" "$3" >> "$4"; fi)
}

# ws_ask_lang DEFAULT: ask the stick's language until the answer is an
# installed one, and print it. An empty answer means DEFAULT; end of input
# means the user gave up.
ws_ask_lang() {
    _langs=$(sd_lang_list | paste -sd/ -)
    while msg_n ws_lang_ask "$_langs" "$1" >&2; IFS= read -r _l; do
        [ -n "$_l" ] || _l=$1
        sd_lang_valid "$_l" && { echo "$_l"; return 0; }
    done
    return 1
}

# ws_pubkey_ok FILE: true if FILE holds exactly one OpenSSH public key and
# nothing else. The key is installed as root's authorized_keys on Debug
# boots, so a second line would be a second root login. Note that we count
# lines with grep -c, not wc -l: wc counts newline characters, and two keys
# without a final newline would look like one.
ws_pubkey_ok() {
    [ "$(grep -c "" "$1")" -le 1 ] &&
        LC_ALL=C grep -qxE '(ssh-(ed25519|rsa)|ecdsa-sha2-nistp(256|384|521)) [A-Za-z0-9+/]+={0,2}( [ -~]*)?' "$1"
}
[ "${WS_LIB:-0}" = 1 ] && return 0

# Print "Error:" and the message for KEY with ARGS, then exit.
die() { printf '%s %s\n' "$(msg ws_error)" "$(msg "$@")" >&2; exit 1; }

ws_parse_args "$@" || die ws_usage

# From here on we need root. sudo resets the environment, so the few
# variables we honour are carried across explicitly.
[ "$(id -u)" = 0 ] || exec sudo -- env SD_CONF_SRC="${SD_CONF_SRC:-}" SD_DEBUG_KEY="${SD_DEBUG_KEY:-}" SD_LANG="$SD_LANG" \
    "$DIR/${0##*/}" "$@"
msg legal_notice >&2   # GPL-3.0 "Appropriate Legal Notices", on stderr.
mounts() { lsblk -nlo MOUNTPOINTS "$1" | sed 's/^ *//; s/ *$//; /^$/d'; }

. "$DIR/pkg-hint.sh"
miss=$(missing_tools lsblk awk dd cmp blockdev flock mcopy mtype mdir umount stty | tr '\n' ' ')
if [ -n "$miss" ]; then
    printf '%s %s\n' "$(msg ws_error)" "$(msg ws_missing_tool "${miss% }")" >&2
    if hint=$(pkg_hint "$(pkg_family)" $miss); then msg ws_install_with "$hint" >&2
    else msg ws_install_pkgs "$hint" >&2; fi
    exit 1
fi

# --- The image and the configuration -----------------------------------------
#
# Everything that can be checked without the stick is checked first, so that
# a missing image or a broken sd.conf never costs the user an erased stick.

IMG="$DIR/build/olass-os.img"
SRC=${SD_CONF_SRC:-/home/${SUDO_USER:-$USER}/.config/olass/sd.conf}
[ -f "$IMG" ] || die ws_no_image "$IMG"
[ "$(stat -c %s "$IMG")" = "$IMG_BYTES" ] || die ws_image_size
mdir -i "$IMG@@$FAT_OFFSET" :: >/dev/null 2>&1 || die ws_image_foreign
[ -s "$SRC" ] || [ "$WS_CLIENT" != opendisplay ] || SRC=/dev/null
[ -s "$SRC" ] || [ "$SRC" = /dev/null ] || die ws_no_conf "$SRC"
# Validate with the very function the stick uses: if it would refuse the
# configuration at boot, better to know now.
[ "$SRC" = /dev/null ] || conf_client=$(. "$DIR/stick/files/sd-client-lib.sh"; sd_conf_load "$SRC" && echo "$SD_CLIENT") || die ws_conf_invalid "$SRC"
# Optional: the public key that may log in as root over SSH, only when the
# stick boots its Debug entry.
KEY=${SD_DEBUG_KEY:-/home/${SUDO_USER:-$USER}/.config/olass/debug_ed25519.pub}
if [ -f "$KEY" ]; then
    ws_pubkey_ok "$KEY" || die ws_bad_key "$KEY"
    msg ws_debug_ssh "$KEY"
else
    KEY=""
fi

# --- The stick ---------------------------------------------------------------

dev=$(ws_pick_disk "$WS_DISK") || die ws_no_disk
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
# The PSK is read with echo off: make sure the terminal gets echo back even
# if we are interrupted while reading it.
trap 'stty echo 2>/dev/null; rm -rf "$t"' EXIT
trap 'exit 130' INT TERM HUP

echo
msg ws_stick "$dev"
msg ws_stick_info "$(field "$dev" MODEL)" "$((size / 1000000000))" "$(field "$dev" SERIAL)"
msg ws_client "${WS_CLIENT:-$conf_client}"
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
ws_make_conf "$SRC" "$ssid" "$psk" "$t/sd.conf" "$stick_lang" "$WS_CLIENT" || die ws_bad_wifi
unset psk

# --- Write -------------------------------------------------------------------
#
# Holding a lock on the block device keeps udev, and so the desktop, from
# mounting the new partitions while dd is still writing them. Once we hold
# it, everything checked above is checked again: the questions took time,
# and in the meantime the stick may have been swapped or mounted.

exec 9< "$dev" && flock -n 9 || die ws_busy "$dev"
[ "$(identity "$dev")" = "$who" ] || die ws_changed
strange=$(mounts "$dev" | ws_foreign_mounts)
[ -z "$strange" ] || die ws_in_use_nowrite "$dev" "$(echo $strange)"
mounts "$dev" | while IFS= read -r m; do umount -- "$m"; done
[ -z "$(mounts "$dev")" ] || die ws_umount "$dev"
ws_recheck "$dev" "$who" || die ws_changed

# From the first byte dd writes, any failure leaves a half-written stick:
# say so explicitly, instead of a bare error.
unusable() { die ws_unusable "$(msg "$1")"; }   # Argument: a message KEY.
trap 'unusable ws_interrupted' INT TERM HUP
if (umask 077; ws_take_pairings "$dev" "$t"); then has_pairings=1; msg ws_pairings_kept; else has_pairings=; fi
msg ws_writing
dd if="$IMG" of="$dev" bs=4M conv=fsync status=progress || unusable ws_write_failed
mcopy -o -i "$dev@@$FAT_OFFSET" "$t/sd.conf" ::sd.conf || unusable ws_copy_conf_failed
[ -z "$KEY" ] || mcopy -o -i "$dev@@$FAT_OFFSET" "$KEY" ::sd-debug.pub || unusable ws_copy_key_failed
[ -z "$has_pairings" ] || ws_put_pairings "$dev" "$t" || msg ws_pairings_lost
sync
msg ws_verifying
# Drop the page cache, or cmp would read back our own writes from memory
# instead of what actually reached the stick.
blockdev --flushbufs "$dev"
cmp -n "$CHECK_BYTES" "$IMG" "$dev" >/dev/null ||
    unusable ws_readback
mtype -i "$dev@@$FAT_OFFSET" ::sd.conf | cmp -s - "$t/sd.conf" || unusable ws_conf_unreadable
trap 'exit 130' INT TERM HUP
exec 9<&-
echo
msg ws_done
if udisksctl power-off -b "$dev" >/dev/null 2>&1; then msg ws_unplug; else msg ws_eject; fi
