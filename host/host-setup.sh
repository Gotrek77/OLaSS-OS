#!/bin/sh
# Configure this GNOME host as the SecondDisplay RDP server (extend mode, view-only).
# Usage: host-setup.sh [--dry-run] [--rotate] [--lan CIDR]...
set -eu
umask 077  # TLS key, data dir and sd.conf are secrets
. "$(dirname "$0")/host-setup-lib.sh"
DRY=0 ROTATE=0 LANS=""
while [ $# -gt 0 ]; do
    case $1 in
        --dry-run) DRY=1 ;;
        --rotate)  ROTATE=1 ;;
        --lan)     shift; hs_valid_cidr "${1:-}" || { echo "CIDR non valido: ${1:-}" >&2; exit 1; }; LANS="$LANS $1" ;;
        *) echo "Opzione sconosciuta: $1" >&2; exit 1 ;;
    esac; shift
done
run() { if [ "$DRY" = 1 ]; then echo "DRY: $*"; else "$@"; fi; }
RDP_USER=seconddisplay
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/seconddisplay/sd.conf"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/seconddisplay"
CERT=$DATA/rdp-cert.pem KEY=$DATA/rdp-key.pem

if [ -z "$LANS" ]; then
    echo "Sottoreti da cui accettare la chiavetta (oltre al cavo diretto 169.254.0.0/16):"
    for c in $(hs_lan_candidates); do
        printf '  consentire %s? [s/N] ' "$c"; read -r a </dev/tty
        [ "$a" = s ] && LANS="$LANS $c"
    done
fi

if [ "$DRY" = 0 ]; then
    sudo ufw status verbose | grep -q 'Default: deny (incoming)' ||
        { echo "ufw non è attivo con 'deny (incoming)': mi fermo." >&2; exit 1; }
fi
# shellcheck disable=SC2086
hs_ufw_rules $LANS | while read -r rule; do run sudo $rule; done

if [ "$ROTATE" = 1 ] || [ ! -s "$CERT" ]; then
    run mkdir -p "$DATA"
    run openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -subj /CN=seconddisplay \
        -keyout "$KEY" -out "$CERT"
fi
PASS=$(hs_gen_password)
[ "$ROTATE" = 0 ] && [ -s "$CONF" ] && PASS=$(sed -n 's/^SD_PASS=//p' "$CONF")
run grdctl rdp set-tls-cert "$CERT"
run grdctl rdp set-tls-key "$KEY"
if [ "$DRY" = 1 ]; then  # never echo the real password
    echo "DRY: grdctl rdp set-credentials $RDP_USER ********"
else
    grdctl rdp set-credentials "$RDP_USER" "$PASS"
fi
run grdctl rdp enable-view-only
run gsettings set org.gnome.desktop.remote-desktop.rdp screen-share-mode extend
run grdctl rdp enable
run systemctl --user enable --now gnome-remote-desktop
# by UUID: profile names may contain spaces ("Connessione via cavo 1")
for c in $(nmcli -t -f UUID,TYPE con show | awk -F: '$2=="802-3-ethernet"{print $1}'); do
    run nmcli con modify "$c" ipv4.link-local fallback
done
if [ "$DRY" = 0 ]; then
    hs_write_conf "$CONF" "$(hostname | tr A-Z a-z)" "$RDP_USER" "$PASS" "$(hs_fingerprint "$CERT")"
    echo "Fatto. Configurazione per la chiavetta: $CONF"
else
    echo "DRY: write $CONF"
fi
