# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# The logic of sd-net, kept apart so that tests can source it. Where a
# function takes a directory, it is the sysfs network directory
# (/sys/class/net on the stick, a fake tree in the tests).

# Print the physical wired interfaces in $1: backed by a device (so not lo
# or a bridge), and not wireless.
sd_net_eth_ifaces() {
    for _i in "$1"/*; do
        [ -e "$_i/device" ] && [ ! -e "$_i/wireless" ] && [ ! -e "$_i/phy80211" ] && echo "${_i##*/}"
    done
}

# Print the wifi interfaces in $1. We look for both markers: "wireless"
# exists only when the kernel has CONFIG_CFG80211_WEXT, while "phy80211" is
# always there with cfg80211.
sd_net_wifi_ifaces() {
    for _i in "$1"/*; do
        if [ -e "$_i/wireless" ] || [ -e "$_i/phy80211" ]; then echo "${_i##*/}"; fi
    done
}

# True if interface $2 in $1 has a cable plugged in and a link.
sd_net_carrier() { [ "$(cat "$1/$2/carrier" 2>/dev/null)" = 1 ]; }

# The policy, in one place: wifi only when no cable is up.
sd_net_want_wifi() { [ "$1" = 0 ]; }

# Print a wpa_supplicant.conf for SSID $1 and passphrase $2. Both go inside
# double quotes, one setting per line: a '"' or a newline could end the
# string early and let the rest be read as configuration, so both are
# refused (write-stick.sh refuses them too, earlier).
sd_net_wpa_conf() {
    case "$1$2" in *'"'*|*'
'*) return 1 ;; esac
    printf 'ctrl_interface=/run/wpa_supplicant\nnetwork={\n\tssid="%s"\n\tpsk="%s"\n}\n' "$1" "$2"
}
