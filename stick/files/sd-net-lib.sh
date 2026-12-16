# sd-net logic (sourced). $1 = sysfs net dir (/sys/class/net in production).
sd_net_eth_ifaces() {
    for _i in "$1"/*; do
        [ -e "$_i/device" ] && [ ! -e "$_i/wireless" ] && [ ! -e "$_i/phy80211" ] && echo "${_i##*/}"
    done
}
# wifi = "wireless" (needs CONFIG_CFG80211_WEXT) or "phy80211" (always present with cfg80211)
sd_net_wifi_ifaces() {
    for _i in "$1"/*; do
        if [ -e "$_i/wireless" ] || [ -e "$_i/phy80211" ]; then echo "${_i##*/}"; fi
    done
}
sd_net_carrier() { [ "$(cat "$1/$2/carrier" 2>/dev/null)" = 1 ]; }
sd_net_want_wifi() { [ "$1" = 0 ]; }
sd_net_wpa_conf() {
    case "$1$2" in *'"'*|*'
'*) return 1 ;; esac
    printf 'ctrl_interface=/run/wpa_supplicant\nnetwork={\n\tssid="%s"\n\tpsk="%s"\n}\n' "$1" "$2"
}
