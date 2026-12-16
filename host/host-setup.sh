#!/bin/sh
# Configure this GNOME host as the SecondDisplay RDP server (extend mode, view-only).
# Usage: host-setup.sh [--dry-run] [--rotate] [--lan CIDR[@IFACE]]...
# Re-running replaces the authorized networks: all previous "seconddisplay" ufw rules are deleted first.
set -eu
umask 077  # TLS key, data dir and sd.conf are secrets
. "$(dirname "$0")/host-setup-lib.sh"
DRY=0 ROTATE=0 LANS=""
while [ $# -gt 0 ]; do
    case $1 in
        --dry-run) DRY=1 ;;
        --rotate)  ROTATE=1 ;;
        --lan)     shift; l=$(hs_lan_resolve "${1:-}") ||
                       { echo "Rete non valida o interfaccia sconosciuta: ${1:-} (usa CIDR o CIDR@INTERFACCIA)" >&2; exit 1; }
                   LANS="$LANS $l" ;;
        *) echo "Opzione sconosciuta: $1" >&2; exit 1 ;;
    esac; shift
done
run() { if [ "$DRY" = 1 ]; then echo "DRY: $*"; else "$@"; fi; }
RDP_USER=seconddisplay
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/seconddisplay/sd.conf"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/seconddisplay"
CERT=$DATA/rdp-cert.pem KEY=$DATA/rdp-key.pem
HOST=$(uname -n | tr A-Z a-z)   # uname: inetutils (hostname) may be missing on Arch
case $HOST in ''|*[!a-z0-9-]*)
    echo "Il nome host '$HOST' non va bene: la chiavetta accetta solo lettere minuscole, cifre e '-' (es. 'mydesktop'). Rinomina l'host con hostnamectl e riprova." >&2
    exit 1 ;;
esac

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
    foreign=$(sudo ufw status | hs_foreign_3389)
    [ -z "$foreign" ] || printf 'Attenzione: regole ufw sulla porta %s non create da SecondDisplay (le lascio, controllale):\n%s\n' "$RDP_PORT" "$foreign" >&2
fi
ETH=$(hs_eth_ifaces)
[ -n "$ETH" ] || echo "Nota: nessuna interfaccia via cavo, nessuna regola per il cavo diretto (169.254.0.0/16)."
# shellcheck disable=SC2086
RULES=$(hs_ufw_rules "$ETH" $LANS)  # set -e: invalid input aborts before any rule is applied
if [ "$DRY" = 1 ]; then
    echo "DRY: le regole ufw 'seconddisplay' esistenti verrebbero sostituite da queste:"
else
    for n in $(sudo ufw status numbered </dev/null | hs_ours_numbered); do
        run sudo ufw --force delete "$n" </dev/null
    done
fi
while read -r rule; do
    # shellcheck disable=SC2086
    [ -z "$rule" ] || run sudo $rule </dev/null
done <<EOF
$RULES
EOF

if [ "$ROTATE" = 1 ] || [ ! -s "$CERT" ]; then
    run mkdir -p "$DATA"
    run openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -subj /CN=seconddisplay \
        -keyout "$KEY" -out "$CERT"
fi
PASS=$(hs_gen_password)
if [ "$ROTATE" = 0 ] && [ -s "$CONF" ]; then
    old=$(sed -n 's/^SD_PASS=//p' "$CONF")
    ! hs_valid_password "$old" || PASS=$old
fi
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
[ "$ROTATE" = 0 ] || run systemctl --user restart gnome-remote-desktop  # pick up the new cert/password
# by UUID: profile names may contain spaces ("Connessione via cavo 1")
TAB=$(printf '\t')
NM_AUTO=$(for c in $(nmcli -t -f UUID,TYPE con show | awk -F: '$2=="802-3-ethernet"{print $1}'); do
    printf '%s%s%s%s%s\n' "$c" "$TAB" "$(nmcli -g ipv4.method con show "$c")" "$TAB" "$(nmcli -g connection.id con show "$c")"
done | hs_nm_auto)
for c in $NM_AUTO; do
    run nmcli con modify "$c" ipv4.link-local fallback ||
        echo "Attenzione: link-local non impostato su «$c» (continuo; il cavo diretto potrebbe non funzionare con quel profilo)." >&2
done
if [ "$DRY" = 0 ]; then
    hs_write_conf "$CONF" "$HOST" "$RDP_USER" "$PASS" "$(hs_fingerprint "$CERT")"
    echo "Fatto. Configurazione per la chiavetta: $CONF"
else
    echo "DRY: write $CONF"
fi
