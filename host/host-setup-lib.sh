# host-setup logic (sourced).
RDP_PORT=3389
hs_gen_password() { LC_ALL=C tr -dc 'A-Za-z0-9' < /dev/urandom | head -c 32; }
hs_fingerprint() { openssl x509 -in "$1" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d : | tr A-F a-f; }
hs_valid_cidr() {
    case $1 in *[!0-9./]*|'') return 1 ;; esac
    _ip=${1%/*} _n=${1#*/}
    [ "$_ip" != "$1" ] || return 1
    [ "$_n" -ge 8 ] 2>/dev/null && [ "$_n" -le 32 ] || return 1
    echo "$_ip" | awk -F. 'NF==4 && $1!="" && $2!="" && $3!="" && $4!="" && $1<=255 && $2<=255 && $3<=255 && $4<=255 && $1>0 {ok=1} END {exit !ok}'
}
hs_ufw_rules() {
    for _c in 169.254.0.0/16 "$@"; do hs_valid_cidr "$_c" || return 1; done
    for _c in 169.254.0.0/16 "$@"; do
        echo "ufw allow from $_c to any port $RDP_PORT proto tcp comment seconddisplay"
    done
}
hs_lan_candidates() {
    ip -4 route show proto kernel scope link | while read -r _net _dev _if _rest; do
        [ -e "/sys/class/net/$_if/device" ] && hs_valid_cidr "$_net" && echo "$_net"
    done
}
hs_write_conf() {
    (umask 077; mkdir -p "$(dirname "$1")"
     printf 'SD_HOST=%s\nSD_USER=%s\nSD_PASS=%s\nSD_CERT_SHA256=%s\n' "$2" "$3" "$4" "$5" > "$1")
}
