#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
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
sdn=$(cat "$(dirname "$0")/../stick/files/sd-net")
assert_contains "$sdn" 'zcip -f "$1" "$ZCIP_SCRIPT"' "sd-net starts zcip"
assert_contains "$sdn" 'kill_pidfile "$RUN/zcip.$1.pid"' "down_eth kills zcip"
# link-local fallback keeps asking DHCP, with a hook that leaves zcip's address alone
assert_contains "$sdn" 'udhcpc -i "$1" -b -t 1 -T 1 -p "$RUN/udhcpc.$1.pid" -s "$LL_DHCP_SCRIPT"' "link-local fallback keeps a renewing DHCP client"
case $sdn in *avahi-autoipd*) _t_ko "no avahi-autoipd" ;; *) _t_ok ;; esac
# zcip.script with stubbed ip
b=$(test_tmpdir); printf '#!/bin/sh\necho "$*" >> "%s/log"\n[ "$1" = -4 ] && echo "2: eth0 inet 169.254.3.4/16 scope link eth0"\nexit 0\n' "$b" > "$b/ip"; chmod +x "$b/ip"
PATH="$b:$PATH" interface=eth0 ip=169.254.3.4 sh "$(dirname "$0")/../stick/files/zcip.script" config
PATH="$b:$PATH" interface=eth0 sh "$(dirname "$0")/../stick/files/zcip.script" deconfig
lg=$(cat "$b/log")
assert_contains "$lg" "addr add 169.254.3.4/16 broadcast 169.254.255.255 dev eth0 scope link" "zcip config"
assert_contains "$lg" "addr del 169.254.3.4/16 dev eth0" "zcip deconfig removes only link-local"
# udhcpc hook next to zcip: deconfig drops the DHCP address only, the rest goes to Alpine's script
h=$(test_tmpdir)
printf '#!/bin/sh\necho "$*" >> "%s/log"\ncase "$*" in *"scope global"*) echo "2: eth0 inet 192.168.1.7/24 scope global eth0" ;; esac\nexit 0\n' "$h" > "$h/ip"
printf '#!/bin/sh\necho "default $*" >> "%s/log"\n' "$h" > "$h/default.script"; chmod +x "$h/ip" "$h/default.script"
PATH="$h:$PATH" interface=eth0 UDHCPC_DEFAULT_SCRIPT="$h/default.script" sh "$(dirname "$0")/../stick/files/udhcpc-ll.script" deconfig
PATH="$h:$PATH" interface=eth0 UDHCPC_DEFAULT_SCRIPT="$h/default.script" sh "$(dirname "$0")/../stick/files/udhcpc-ll.script" bound
lg=$(cat "$h/log")
assert_contains "$lg" "addr del 192.168.1.7/24 dev eth0" "dhcp deconfig removes the lease address"
case $lg in *flush*|*"default deconfig"*) _t_ko "dhcp deconfig never flushes (zcip address kept)" ;; *) _t_ok ;; esac
assert_contains "$lg" "default bound" "bound handled by Alpine's script"
test_done
