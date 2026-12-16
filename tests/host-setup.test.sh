#!/bin/sh
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/host/host-setup-lib.sh"
d=$(test_tmpdir)
p=$(hs_gen_password)
assert_eq 32 "${#p}" "password length"
case $p in *[!A-Za-z0-9]*) _t_ko "password charset" ;; *) _t_ok ;; esac
[ "$p" != "$(hs_gen_password)" ] && _t_ok || _t_ko "passwords differ"

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=t -keyout "$d/k" -out "$d/c" 2>/dev/null
want=$(openssl x509 -in "$d/c" -noout -fingerprint -sha256 | cut -d= -f2 | tr -d : | tr A-F a-f)
assert_eq "$want" "$(hs_fingerprint "$d/c")" "fingerprint format"

assert_status 0 "LAN /24 ok" -- hs_valid_cidr 192.168.1.0/24
assert_status 1 "0.0.0.0/0 rejected" -- hs_valid_cidr 0.0.0.0/0
assert_status 1 "/4 too wide" -- hs_valid_cidr 10.0.0.0/4
assert_status 1 "ipv6 rejected" -- hs_valid_cidr ::/0
assert_status 1 "garbage rejected" -- hs_valid_cidr '1.2.3.4/24;reboot'
assert_status 1 "empty octet rejected" -- hs_valid_cidr 1..2.3/24
r=$(hs_ufw_rules 192.168.1.0/24)
assert_contains "$r" "allow from 169.254.0.0/16 to any port 3389 proto tcp" "link-local always allowed"
assert_contains "$r" "allow from 192.168.1.0/24 to any port 3389 proto tcp" "chosen LAN allowed"
assert_status 1 "rules refuse 0.0.0.0/0" -- hs_ufw_rules 0.0.0.0/0

hs_write_conf "$d/sd.conf" mydesktop seconddisplay "$p" "$want"
assert_eq 600 "$(stat -c %a "$d/sd.conf")" "conf is private"
. "$ROOT/stick/files/sd-client-lib.sh"
assert_status 0 "stick accepts the generated conf" -- sd_conf_load "$d/sd.conf"

out=$(HOME="$d/home" XDG_CONFIG_HOME= XDG_DATA_HOME= sh "$ROOT/host/host-setup.sh" --dry-run --lan 192.168.1.0/24 2>&1)
assert_contains "$out" "DRY: grdctl rdp enable" "dry-run shows grd enable"
assert_contains "$out" "screen-share-mode extend" "dry-run sets extend"
assert_contains "$out" "DRY: sudo ufw allow from 169.254.0.0/16" "dry-run shows ufw"
case $out in *"0.0.0.0/0"*) _t_ko "never allow everything" ;; *) _t_ok ;; esac
[ ! -e "$d/home/.config/seconddisplay/sd.conf" ] && _t_ok || _t_ko "dry-run writes nothing"
[ ! -e "$d/home" ] && _t_ok || _t_ko "dry-run creates no files under HOME"
test_done
