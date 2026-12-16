#!/bin/sh
# Write build/seconddisplay.img + sd.conf (host conf + wifi) on a USB stick.
# Usage: ./write-stick.sh           the only USB disk attached (asks for the sudo password)
#        ./write-stick.sh /dev/sdX  when there are more
# Reads the host conf from SD_CONF_SRC (default /home/$SUDO_USER/.config/seconddisplay/sd.conf).
set -u   # no -e: the guards answer with their exit status
DIR=$(cd "$(dirname "$0")" && pwd) || exit 1
MAX_BYTES=300000000000        # bigger than this it is somebody's disk, not a stick
IMG_BYTES=1073741824          # build-stick.sh IMG_SIZE=1G
FAT_OFFSET=1048576            # the FAT partition starts at sector 2048
CHECK_BYTES=1048576           # read-back: MBR + boot area, before sd.conf's FAT data
WORD=SCRIVI

field() { lsblk -dnbo "$2" "$1" 2>/dev/null | sed 's/^ *//; s/ *$//'; }   # field DISK COLUMN
ws_usb_disks() { lsblk -dnpo NAME,TYPE,TRAN | awk '$2 == "disk" && $3 == "usb" { print $1 }'; }
ws_check_target() {   # DISK SIZE_BYTES TRAN
    case $2 in ''|*[!0-9]*) return 1 ;; esac
    [ "$3" = usb ] && [ "$2" -le "$MAX_BYTES" ]
}
ws_pick_disk() {   # ARG (may be empty): print the whole USB disk to write, or fail
    _disks=$(ws_usb_disks)
    [ -n "$_disks" ] || { echo "nessuna chiavetta USB collegata" >&2; return 1; }
    if [ -n "$1" ]; then
        echo "$_disks" | grep -qxF -- "$1" || { echo "$1 non è un disco USB intero. Ci sono: $(echo $_disks)" >&2; return 1; }
        echo "$1"
    elif [ "$(echo "$_disks" | wc -l)" -eq 1 ]; then
        echo "$_disks"
    else
        echo "ci sono più dischi USB ($(echo $_disks)): togli gli altri, oppure ./write-stick.sh /dev/sdX" >&2
        return 1
    fi
}
# stdin: mountpoints. Prints those that are not desktop mounts of a removable disk (/, /boot, swap...).
ws_foreign_mounts() { sed 's/^ *//; s/ *$//; /^$/d' | grep -vE '^(/run/media|/media|/mnt)/'; }
ws_confirm() {   # WORD: true only for that very word
    printf '%s' "Per continuare scrivi $1 e premi Invio: "
    IFS= read -r _answer && [ "$_answer" = "$1" ]
}
identity() { echo "$(field "$1" MODEL) | $(field "$1" SERIAL) | $(field "$1" SIZE)"; }
ws_stacked() { sed 's/^ *//; s/ *$//' | grep -qE '^(crypt|lvm|raid.*)$'; }   # stdin: lsblk TYPE column
ws_recheck() {   # DISK WHO: still the same USB stick, with no LUKS/LVM/RAID on it
    [ "$(identity "$1")" = "$2" ] && [ "$(field "$1" TRAN)" = usb ] && ! lsblk -nlo TYPE "$1" | ws_stacked
}
ws_bytes() { printf %s "$1" | LC_ALL=C wc -c | tr -d ' '; }
ws_count_bad() { printf %s "$1" | LC_ALL=C tr -d "$2" | wc -c | tr -d ' '; }   # bytes of $1 outside set $2
ws_make_conf() {   # SRC SSID PSK OUT
    # SSID: 1-32 bytes, no control characters. PSK: 8-63 printable ASCII (WPA passphrase).
    # '"' would break the quoted wpa_supplicant.conf the stick generates (sd_net_wpa_conf).
    case "$2$3" in *'"'*) return 1 ;; esac
    if [ -n "$2" ]; then
        [ "$(ws_bytes "$2")" -le 32 ] && [ "$(printf %s "$2" | LC_ALL=C tr -dc '[:cntrl:]' | wc -c)" -eq 0 ] || return 1
        [ "$(ws_bytes "$3")" -ge 8 ] && [ "$(ws_bytes "$3")" -le 63 ] && [ "$(ws_count_bad "$3" ' -~')" -eq 0 ] || return 1
    fi
    [ -r "$1" ] || return 1
    # awk: always ends lines with \n, and drops stale wifi lines (the last key would win on the stick)
    (umask 077; awk '!/^WIFI_(SSID|PSK)=/' "$1" > "$4" || exit 1
     if [ -n "$2" ]; then printf 'WIFI_SSID=%s\nWIFI_PSK=%s\n' "$2" "$3" >> "$4"; fi)
}
ws_pubkey_ok() {   # FILE: exactly one OpenSSH public key line (the Debug boot's root login)
    [ "$(wc -l < "$1")" -le 1 ] &&
        LC_ALL=C grep -qxE '(ssh-(ed25519|rsa)|ecdsa-sha2-nistp(256|384|521)) [A-Za-z0-9+/]+={0,2}( [ -~]*)?' "$1"
}
[ "${WS_LIB:-0}" = 1 ] && return 0

die() { echo "ERRORE: $*" >&2; exit 1; }
# sudo drops the environment: carry SD_CONF_SRC and SD_DEBUG_KEY across explicitly.
[ "$(id -u)" = 0 ] || exec sudo -- env SD_CONF_SRC="${SD_CONF_SRC:-}" SD_DEBUG_KEY="${SD_DEBUG_KEY:-}" "$DIR/${0##*/}" "$@"
mounts() { lsblk -nlo MOUNTPOINTS "$1" | sed 's/^ *//; s/ *$//; /^$/d'; }

for tool in lsblk awk dd cmp blockdev flock mcopy mtype mdir umount stty; do
    command -v "$tool" >/dev/null || die "manca il programma $tool"
done

# --- the image and the conf ----------------------------------------------------------------
IMG="$DIR/build/seconddisplay.img"
SRC=${SD_CONF_SRC:-/home/${SUDO_USER:-$USER}/.config/seconddisplay/sd.conf}
[ -f "$IMG" ] || die "manca $IMG: prima lancia ./build-stick.sh"
[ "$(stat -c %s "$IMG")" = "$IMG_BYTES" ] || die "l'immagine non ha la dimensione giusta: rilancia ./build-stick.sh"
mdir -i "$IMG@@$FAT_OFFSET" :: >/dev/null 2>&1 || die "l'immagine non è quella di SecondDisplay: rilancia ./build-stick.sh"
[ -s "$SRC" ] || die "manca $SRC: prima lancia host/host-setup.sh"
(. "$DIR/stick/files/sd-client-lib.sh"; sd_conf_load "$SRC") || die "$SRC non è valida: rilancia host/host-setup.sh"
# optional: public key allowed to log in as root over SSH, only when the stick boots the Debug entry
KEY=${SD_DEBUG_KEY:-/home/${SUDO_USER:-$USER}/.config/seconddisplay/debug_ed25519.pub}
if [ -f "$KEY" ]; then
    ws_pubkey_ok "$KEY" || die "$KEY non è una chiave pubblica SSH valida"
    echo "Avvio Debug: accesso SSH di root con la chiave $KEY"
else
    KEY=""
fi

# --- the stick -----------------------------------------------------------------------------
dev=$(ws_pick_disk "${1:-}") || die "nessun disco scelto"
[ -b "$dev" ] || die "$dev non è un disco"
size=$(field "$dev" SIZE)
who=$(identity "$dev")
ws_check_target "$dev" "$size" "$(field "$dev" TRAN)" ||
    die "$dev ($who) non è una chiavetta USB o è più grande di 300 GB: non lo tocco"
[ "$(field "$dev" RO)" = 0 ] || die "$dev è protetta da scrittura"
! lsblk -nlo TYPE "$dev" | ws_stacked || die "$dev contiene dischi cifrati, LVM o RAID: non la tocco"
strange=$(mounts "$dev" | ws_foreign_mounts)
[ -z "$strange" ] || die "$dev è in uso da questo computer ($(echo $strange)): non la tocco"

t=$(mktemp -d) || die "mktemp non riuscito"
trap 'stty echo 2>/dev/null; rm -rf "$t"' EXIT
trap 'exit 130' INT TERM HUP

echo
echo "Chiavetta: $dev"
echo "           $(field "$dev" MODEL), $((size / 1000000000)) GB, numero di serie $(field "$dev" SERIAL)"
echo "Immagine:  del $(date -r "$IMG" '+%d/%m/%Y, ore %H:%M')"
echo "TUTTO quello che c'è sulla chiavetta VIENE CANCELLATO:"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$dev"
echo
ws_confirm "$WORD" || die "annullato: non ho scritto niente"

printf 'Nome della rete wifi (vuoto = solo cavo): '
IFS= read -r ssid || die "annullato: non ho scritto niente"
psk=""
if [ -n "$ssid" ]; then
    printf 'Password wifi: '
    stty -echo
    IFS= read -r psk || psk=""
    stty echo; echo
fi
ws_make_conf "$SRC" "$ssid" "$psk" "$t/sd.conf" ||
    die "nome o password wifi non validi (nome fino a 32 byte; password 8-63 caratteri ASCII stampabili, niente virgolette \"): non ho scritto niente"
unset psk

# --- write ---------------------------------------------------------------------------------
# The lock keeps udev, so the desktop, from mounting the partitions while we write them.
exec 9< "$dev" && flock -n 9 || die "$dev è usata da un altro programma"
[ "$(identity "$dev")" = "$who" ] || die "la chiavetta è cambiata: non ho scritto niente"
# the stick may have been mounted elsewhere while we asked the questions
strange=$(mounts "$dev" | ws_foreign_mounts)
[ -z "$strange" ] || die "$dev è in uso da questo computer ($(echo $strange)): non ho scritto niente"
mounts "$dev" | while IFS= read -r m; do umount -- "$m"; done
[ -z "$(mounts "$dev")" ] || die "non riesco a smontare $dev: chiudi le finestre aperte e riprova"
ws_recheck "$dev" "$who" || die "la chiavetta è cambiata: non ho scritto niente"

unusable() { die "$1. Ora la chiavetta NON si avvia: rilancia ./write-stick.sh"; }
trap 'unusable "interrotto"' INT TERM HUP
echo "Scrivo (qualche minuto): NON staccare la chiavetta..."
dd if="$IMG" of="$dev" bs=4M conv=fsync status=progress || unusable "scrittura non riuscita"
mcopy -o -i "$dev@@$FAT_OFFSET" "$t/sd.conf" ::sd.conf || unusable "copia di sd.conf non riuscita"
[ -z "$KEY" ] || mcopy -o -i "$dev@@$FAT_OFFSET" "$KEY" ::sd-debug.pub || unusable "copia della chiave SSH non riuscita"
sync
echo "Rileggo per controllo..."
blockdev --flushbufs "$dev"
cmp -n "$CHECK_BYTES" "$IMG" "$dev" >/dev/null ||
    unusable "quello che si rilegge è diverso dall'immagine (chiavetta difettosa?)"
mtype -i "$dev@@$FAT_OFFSET" ::sd.conf | cmp -s - "$t/sd.conf" || unusable "sd.conf illeggibile sulla chiavetta"
trap 'exit 130' INT TERM HUP
exec 9<&-
echo
echo "FATTO: chiavetta scritta e verificata."
if udisksctl power-off -b "$dev" >/dev/null 2>&1; then echo "Puoi staccarla."; else echo "Espellila prima di staccarla."; fi
