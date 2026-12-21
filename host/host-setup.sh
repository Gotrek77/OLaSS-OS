#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Turn this GNOME desktop into the OLaSS-OS RDP server.
#
# Usage: host-setup.sh [--dry-run] [--rotate] [--lan CIDR[@IFACE]]...
#
# gnome-remote-desktop already knows how to create a virtual monitor for an
# RDP client ("extend" mode): this script only configures it. It opens port
# 3389 in ufw for the link-local network of a direct cable and for the LANs
# the user picks, makes a self-signed TLS certificate, sets a random
# password, turns view-only and extend mode on, and writes everything the
# stick needs to ~/.config/olass/sd.conf for write-stick.sh.
#
# Running it again is safe: every ufw rule tagged "olass" is deleted
# and rebuilt from the networks given this time, while the certificate and
# the password are kept unless --rotate asks for new ones (a lost stick).
set -eu
umask 077  # The TLS key, its directory and sd.conf are all secrets.
SD_LANG_DIR=${SD_LANG_DIR:-$(cd "$(dirname "$0")/../lang" && pwd)}
. "$SD_LANG_DIR/i18n.sh"
. "$(dirname "$0")/host-setup-lib.sh"
DRY=0 ROTATE=0 LANS=""
while [ $# -gt 0 ]; do
    case $1 in
        --dry-run) DRY=1 ;;
        --rotate)  ROTATE=1 ;;
        --lan)     shift; l=$(hs_lan_resolve "${1:-}") ||
                       { msg hs_bad_lan "${1:-}" >&2; exit 1; }
                   LANS="$LANS $l" ;;
        *) msg hs_bad_option "$1" >&2; exit 1 ;;
    esac; shift
done
msg legal_notice >&2   # GPL-3.0 "Appropriate Legal Notices", on stderr.
run() { if [ "$DRY" = 1 ]; then echo "DRY: $*"; else "$@"; fi; }
RDP_USER=olass
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/olass/sd.conf"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/olass"
CERT=$DATA/rdp-cert.pem KEY=$DATA/rdp-key.pem
# The stick finds the host as <hostname>.local over mDNS, so the name must
# be a plain DNS label. We use uname because the hostname command comes from
# inetutils, which is not always installed (Arch).
HOST=$(uname -n | tr A-Z a-z)
case $HOST in ''|*[!a-z0-9-]*)
    msg hs_bad_hostname "$HOST" >&2
    exit 1 ;;
esac

# No --lan given: offer each network the host is directly attached to.
if [ -z "$LANS" ]; then
    msg hs_lan_title
    YES=$(msg yes_letter)
    for c in $(hs_lan_candidates); do
        msg_n hs_lan_ask "$c"; read -r a </dev/tty
        [ "$a" = "$YES" ] && LANS="$LANS $c"
    done
fi

# Our rules only make sense on top of a deny-by-default firewall. Rules for
# 3389 that we did not create are reported, since they may open the port
# wider than the user thinks.
if [ "$DRY" = 0 ]; then
    sudo ufw status verbose | grep -q 'Default: deny (incoming)' ||
        { msg hs_ufw_inactive >&2; exit 1; }
    foreign=$(sudo ufw status | hs_foreign_3389)
    [ -z "$foreign" ] || msg hs_ufw_foreign "$RDP_PORT" "$foreign" >&2
fi
ETH=$(hs_eth_ifaces)
# The rules are computed before any old rule is deleted: with set -e an
# invalid input aborts here, and leaves the firewall as it was.
# shellcheck disable=SC2086
RULES=$(hs_ufw_rules "$ETH" $LANS)
if [ "$DRY" = 1 ]; then
    msg hs_dry_rules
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
    run openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -subj /CN=olass \
        -keyout "$KEY" -out "$CERT"
fi
# Keep the password of a previous run, so that sticks already written keep
# working; a missing or malformed one is replaced.
PASS=$(hs_gen_password)
if [ "$ROTATE" = 0 ] && [ -s "$CONF" ]; then
    old=$(sed -n 's/^SD_PASS=//p' "$CONF")
    ! hs_valid_password "$old" || PASS=$old
fi
run grdctl rdp set-tls-cert "$CERT"
run grdctl rdp set-tls-key "$KEY"
if [ "$DRY" = 1 ]; then  # A dry run never prints the real password.
    echo "DRY: grdctl rdp set-credentials $RDP_USER ********"
else
    # On stdin, not on the command line, where any local user could read it
    # with ps; printf is a shell builtin, so it never shows up there either.
    printf '%s\n' "$PASS" | grdctl rdp set-credentials "$RDP_USER"
fi
run grdctl rdp enable-view-only
run gsettings set org.gnome.desktop.remote-desktop.rdp screen-share-mode extend
run grdctl rdp enable
run systemctl --user enable --now gnome-remote-desktop
# A running grd keeps the old certificate and password until restarted.
[ "$ROTATE" = 0 ] || run systemctl --user restart gnome-remote-desktop

# A direct cable between host and stick has no DHCP server: both sides must
# fall back to a 169.254.x.x address. NetworkManager does that only with
# ipv4.link-local=fallback, and accepts it only on profiles using
# ipv4.method=auto. Profiles are addressed by UUID, because their names may
# contain spaces ("Wired connection 1").
TAB=$(printf '\t')
NM_AUTO=$(for c in $(nmcli -t -f UUID,TYPE con show | awk -F: '$2=="802-3-ethernet"{print $1}'); do
    printf '%s%s%s%s%s\n' "$c" "$TAB" "$(nmcli -g ipv4.method con show "$c")" "$TAB" "$(nmcli -g connection.id con show "$c")"
done | hs_nm_auto)
for c in $NM_AUTO; do
    run nmcli con modify "$c" ipv4.link-local fallback ||
        msg hs_nm_warn "$c" >&2
done
if [ "$DRY" = 0 ]; then
    hs_write_conf "$CONF" "$HOST" "$RDP_USER" "$PASS" "$(hs_fingerprint "$CERT")"
    msg hs_done "$CONF"
else
    echo "DRY: write $CONF"
fi
