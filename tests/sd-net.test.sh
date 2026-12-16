#!/bin/sh
. "$(dirname "$0")/testlib.sh"
. "$(dirname "$0")/../stick/files/sd-client-lib.sh"
. "$(dirname "$0")/../stick/files/sd-net-lib.sh"
s=$(test_tmpdir)
mkdir -p "$s/lo" "$s/eth0/device" "$s/wlan0/device" "$s/wlan0/wireless" "$s/docker0" "$s/wlan1/device" "$s/wlan1/phy80211"
echo 1 > "$s/eth0/carrier"; echo 0 > "$s/wlan0/carrier"
assert_eq eth0  "$(sd_net_eth_ifaces "$s")"  "only real wired iface"
assert_eq "wlan0
wlan1" "$(sd_net_wifi_ifaces "$s")" "wifi ifaces (wireless or phy80211)"
assert_status 0 "eth0 has carrier" -- sd_net_carrier "$s" eth0
assert_status 1 "wlan0 no carrier" -- sd_net_carrier "$s" wlan0
assert_status 0 "wifi wanted when eth down" -- sd_net_want_wifi 0
assert_status 1 "wifi not wanted when eth up" -- sd_net_want_wifi 1
c=$(sd_net_wpa_conf "Casa Mia" 'p@ss w0rd')
assert_contains "$c" 'ssid="Casa Mia"' "ssid quoted"
assert_contains "$c" 'psk="p@ss w0rd"' "psk quoted"
assert_status 1 "quote in ssid rejected" -- sd_net_wpa_conf 'a"b' x
test_done
