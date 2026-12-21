# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# The logic of host-setup.sh, kept apart so that tests can source it.
# Nothing here changes the system: functions validate, compute and print,
# and host-setup.sh decides what to run.
RDP_PORT=3389
HS_SYSFS=${HS_SYSFS:-/sys/class/net}   # Tests point this at a fake tree.

# A 32-character alphanumeric password, about 190 bits of entropy. Only
# letters and digits, so it survives every config file and command line it
# goes through without quoting.
hs_gen_password() { LC_ALL=C tr -dc 'A-Za-z0-9' < /dev/urandom | head -c 32; }

# The certificate's SHA-256 fingerprint as 64 lowercase hex digits: the form
# the stick pins with FreeRDP's /cert:fingerprint option.
hs_fingerprint() { openssl x509 -in "$1" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d : | tr A-F a-f; }

# True for an IPv4 network in CIDR form (a.b.c.d/n) with a prefix from /8 to
# /32. The value ends up in a ufw command line, so only digits, dots and one
# slash get through.
hs_valid_cidr() {
    case $1 in *[!0-9./]*|'') return 1 ;; esac
    _ip=${1%/*} _n=${1#*/}
    [ "$_ip" != "$1" ] || return 1
    [ "$_n" -ge 8 ] 2>/dev/null && [ "$_n" -le 32 ] || return 1
    echo "$_ip" | awk -F. 'NF==4 && $1!="" && $2!="" && $3!="" && $4!="" && $1<=255 && $2<=255 && $3<=255 && $4<=255 && $1>0 {ok=1} END {exit !ok}'
}

# True for a password hs_gen_password could have made.
hs_valid_password() {
    case $1 in *[!A-Za-z0-9]*) return 1 ;; esac
    [ "${#1}" -eq 32 ]
}

# True for the name of an existing network interface. The character set is
# restricted because the name ends up in a ufw command line.
hs_valid_iface() {
    case $1 in ''|.|..|*[!A-Za-z0-9_.-]*) return 1 ;; esac
    [ -e "$HS_SYSFS/$1" ]
}

# Print the physical wired interfaces: those backed by a device (not lo,
# bridges or VPNs) that are not wireless.
hs_eth_ifaces() {
    for _p in "$HS_SYSFS"/*; do
        [ -e "$_p/device" ] && [ ! -e "$_p/wireless" ] && [ ! -e "$_p/phy80211" ] && echo "${_p##*/}"
    done
    return 0
}

# Turn CIDR or CIDR@IFACE into CIDR@IFACE. Without an interface we take the
# one the kernel routes that network through, which is what the user means
# in the common case of a single LAN.
hs_lan_resolve() {
    case $1 in
        *@*) _c=${1%@*} _i=${1#*@} ;;
        *) _c=$1 _i=$(ip -4 route show proto kernel scope link | awk -v c="$1" '$1==c && $2=="dev" {print $3; exit}') ;;
    esac
    hs_valid_cidr "$_c" && hs_valid_iface "$_i" && echo "$_c@$_i"
}

# Predictable wired names ("enp0s20f0u2") follow the bus path, so a USB
# Ethernet adapter changes name when moved to another port. A rule bound to
# the old name would silently stop matching: wired interfaces are therefore
# matched with the iptables prefix wildcard "en+", which also covers
# adapters plugged in later. Wifi interfaces keep their exact name.
WIRED_GLOB="en+"
hs_rule_iface() { case $1 in en*) echo "$WIRED_GLOB" ;; *) echo "$1" ;; esac; }

# hs_ufw_rules "WIRED_IFACES" CIDR@IFACE...
#
# Print the ufw commands to run, one per line. Every rule is bound to an
# interface, so a LAN allowed on the cable is not also allowed on the wifi:
#
#   - link-local (169.254.0.0/16, the direct cable) on every wired interface;
#   - each LAN the user picked, on its own interface (which for a wired
#     one means every wired interface, through the wildcard above).
#
# All input is validated before anything is printed: on bad input we print
# nothing and fail, and the caller applies nothing.
hs_ufw_rules() {
    _eth=$1; shift
    for _e in $_eth; do hs_valid_iface "$_e" || return 1; done
    for _l in "$@"; do
        case $_l in *@*) ;; *) return 1 ;; esac
        hs_valid_cidr "${_l%@*}" && hs_valid_iface "${_l#*@}" || return 1
    done
    for _i in "$WIRED_GLOB" $(for _e in $_eth; do hs_rule_iface "$_e"; done); do echo "$_i"; done | awk '!seen[$0]++' |
        while read -r _i; do
            echo "ufw allow in on $_i from 169.254.0.0/16 to any port $RDP_PORT proto tcp comment olass"
        done
    for _l in "$@"; do
        _c=${_l%@*} _i=$(hs_rule_iface "${_l#*@}")
        echo "ufw allow in on $_i from $_c to any port $RDP_PORT proto tcp comment olass"
    done | awk '!seen[$0]++'
}

# Read `ufw status` on stdin and print the rules about our port that we did
# not create. A rough match on the port number is enough: this only feeds a
# warning.
hs_foreign_3389() { grep "$RDP_PORT" | grep -v -E 'olass|seconddisplay' || true; }

# Read `ufw status numbered` on stdin and print the numbers of our rules,
# highest first: deleting a rule renumbers the ones after it, so going
# backwards keeps the remaining numbers valid. Rules tagged "seconddisplay"
# are ours too: the project was called that before OLaSS-OS, and a host set
# up back then must not keep those ports open after a re-run.
hs_ours_numbered() {
    sed -n -E 's/^\[ *([0-9]+)\].*# (olass|seconddisplay)[[:space:]]*$/\1/p' | sort -rn
}

# Read UUID<TAB>IPV4_METHOD<TAB>NAME lines on stdin and print the UUIDs of
# the profiles that accept link-local fallback (ipv4.method=auto). The
# others are named on stderr, so the user knows which cable will not work
# without a DHCP server.
hs_nm_auto() {
    while IFS=$(printf '\t') read -r _u _m _name; do
        if [ "$_m" = auto ]; then echo "$_u"; else msg hs_nm_skip "$_name" "$_m" >&2; fi
    done
}

# Print the networks the host is directly attached to over a physical
# interface, as CIDR@IFACE: the LANs worth offering to the user.
hs_lan_candidates() {
    ip -4 route show proto kernel scope link | while read -r _net _dev _if _rest; do
        [ -e "$HS_SYSFS/$_if/device" ] && hs_valid_cidr "$_net" && echo "$_net@$_if"
    done
    return 0
}

# hs_write_conf FILE HOST USER PASS CERT_SHA256: write the configuration
# write-stick.sh copies to the stick. It holds the RDP password, hence 0600.
hs_write_conf() {
    (umask 077; mkdir -p "$(dirname "$1")"
     printf 'SD_HOST=%s\nSD_USER=%s\nSD_PASS=%s\nSD_CERT_SHA256=%s\n' "$2" "$3" "$4" "$5" > "$1"
     chmod 600 "$1")
}
