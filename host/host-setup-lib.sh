# host-setup logic (sourced).
RDP_PORT=3389
HS_SYSFS=${HS_SYSFS:-/sys/class/net}
hs_gen_password() { LC_ALL=C tr -dc 'A-Za-z0-9' < /dev/urandom | head -c 32; }
hs_fingerprint() { openssl x509 -in "$1" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d : | tr A-F a-f; }
hs_valid_cidr() {
    case $1 in *[!0-9./]*|'') return 1 ;; esac
    _ip=${1%/*} _n=${1#*/}
    [ "$_ip" != "$1" ] || return 1
    [ "$_n" -ge 8 ] 2>/dev/null && [ "$_n" -le 32 ] || return 1
    echo "$_ip" | awk -F. 'NF==4 && $1!="" && $2!="" && $3!="" && $4!="" && $1<=255 && $2<=255 && $3<=255 && $4<=255 && $1>0 {ok=1} END {exit !ok}'
}
hs_valid_password() {
    case $1 in *[!A-Za-z0-9]*) return 1 ;; esac
    [ "${#1}" -eq 32 ]
}
hs_valid_iface() {
    case $1 in ''|.|..|*[!A-Za-z0-9_.-]*) return 1 ;; esac
    [ -e "$HS_SYSFS/$1" ]
}
# Physical wired interfaces: have a device, are not wireless.
hs_eth_ifaces() {
    for _p in "$HS_SYSFS"/*; do
        [ -e "$_p/device" ] && [ ! -e "$_p/wireless" ] && [ ! -e "$_p/phy80211" ] && echo "${_p##*/}"
    done
    return 0
}
# CIDR or CIDR@IFACE -> CIDR@IFACE (iface from the kernel route of that network).
hs_lan_resolve() {
    case $1 in
        *@*) _c=${1%@*} _i=${1#*@} ;;
        *) _c=$1 _i=$(ip -4 route show proto kernel scope link | awk -v c="$1" '$1==c && $2=="dev" {print $3; exit}') ;;
    esac
    hs_valid_cidr "$_c" && hs_valid_iface "$_i" && echo "$_c@$_i"
}
# Wired names ("en...") follow the bus path, so a USB adapter is renamed when moved to another port:
# rules use the iptables prefix wildcard instead, which also covers adapters plugged in later.
WIRED_GLOB="en+"
hs_rule_iface() { case $1 in en*) echo "$WIRED_GLOB" ;; *) echo "$1" ;; esac; }
# hs_ufw_rules "WIRED_IFACES" CIDR@IFACE...: every rule is bound to an interface (or the wired wildcard).
hs_ufw_rules() {
    _eth=$1; shift
    for _e in $_eth; do hs_valid_iface "$_e" || return 1; done
    for _l in "$@"; do
        case $_l in *@*) ;; *) return 1 ;; esac
        hs_valid_cidr "${_l%@*}" && hs_valid_iface "${_l#*@}" || return 1
    done
    for _i in "$WIRED_GLOB" $(for _e in $_eth; do hs_rule_iface "$_e"; done); do echo "$_i"; done | awk '!seen[$0]++' |
        while read -r _i; do
            echo "ufw allow in on $_i from 169.254.0.0/16 to any port $RDP_PORT proto tcp comment seconddisplay"
        done
    for _l in "$@"; do
        _c=${_l%@*} _i=$(hs_rule_iface "${_l#*@}")
        echo "ufw allow in on $_i from $_c to any port $RDP_PORT proto tcp comment seconddisplay"
    done | awk '!seen[$0]++'
}
# stdin: `ufw status`; prints 3389 rules not created by us.
hs_foreign_3389() { grep "$RDP_PORT" | grep -v seconddisplay || true; }
# stdin: `ufw status numbered`; prints numbers of our rules, highest first (safe delete order).
hs_ours_numbered() {
    sed -n 's/^\[ *\([0-9][0-9]*\)\].*# seconddisplay[[:space:]]*$/\1/p' | sort -rn
}
# stdin: UUID<TAB>IPV4_METHOD<TAB>NAME; prints UUIDs where link-local fallback can be set
# (NM refuses it unless ipv4.method=auto), notes the others on stderr.
hs_nm_auto() {
    while IFS=$(printf '\t') read -r _u _m _name; do
        if [ "$_m" = auto ]; then echo "$_u"; else echo "Nota: salto «$_name»: ipv4.method=$_m" >&2; fi
    done
}
hs_lan_candidates() {
    ip -4 route show proto kernel scope link | while read -r _net _dev _if _rest; do
        [ -e "$HS_SYSFS/$_if/device" ] && hs_valid_cidr "$_net" && echo "$_net@$_if"
    done
    return 0
}
hs_write_conf() {
    (umask 077; mkdir -p "$(dirname "$1")"
     printf 'SD_HOST=%s\nSD_USER=%s\nSD_PASS=%s\nSD_CERT_SHA256=%s\n' "$2" "$3" "$4" "$5" > "$1"
     chmod 600 "$1")
}
