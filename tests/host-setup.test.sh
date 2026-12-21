#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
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
# fake sysfs: eth0 wired, wlan0 wireless, wg0 virtual (no device)
sys="$d/sys"; mkdir -p "$sys/eth0/device" "$sys/wlan0/device" "$sys/wlan0/phy80211" "$sys/wg0"
export HS_SYSFS="$sys"
assert_eq eth0 "$(hs_eth_ifaces)" "only wired physical ifaces"
assert_status 0 "iface ok" -- hs_valid_iface eth0
assert_status 1 "missing iface rejected" -- hs_valid_iface eth9
assert_status 1 "bad iface chars rejected" -- hs_valid_iface 'eth0;x'
assert_status 1 "dotdot iface rejected" -- hs_valid_iface ..
mkdir -p "$sys/enp128s20f0u5/device" "$sys/enp130s0/device"
r=$(hs_ufw_rules eth0 192.168.1.0/24@wlan0)
assert_contains "$r" "ufw allow in on en+ from 169.254.0.0/16 to any port 3389 proto tcp comment olass" "link-local on every wired iface, present or plugged in later"
assert_contains "$r" "ufw allow in on eth0 from 169.254.0.0/16 to any port 3389 proto tcp comment olass" "link-local on a wired iface outside en*"
assert_contains "$r" "ufw allow in on wlan0 from 192.168.1.0/24 to any port 3389 proto tcp" "wifi LAN bound to its exact iface"
assert_eq 3 "$(printf '%s\n' "$r" | grep -c .)" "wildcard + non-en wired iface + LAN"
assert_eq 0 "$(printf '%s\n' "$r" | grep -vc ' in on ')" "every rule carries in on"
r=$(hs_ufw_rules "enp128s20f0u5 enp130s0" 192.168.2.0/24@enp128s20f0u5 192.168.2.0/24@enp130s0)
assert_eq "ufw allow in on en+ from 169.254.0.0/16 to any port 3389 proto tcp comment olass
ufw allow in on en+ from 192.168.2.0/24 to any port 3389 proto tcp comment olass" "$r" "renamed USB adapter still matched, duplicates dropped"
r=$(hs_ufw_rules "" 192.168.1.0/24@wlan0)
assert_contains "$r" "in on en+ from 169.254.0.0/16" "link-local rule even with no wired iface yet"
assert_status 1 "rules refuse 0.0.0.0/0" -- hs_ufw_rules eth0 0.0.0.0/0@eth0
assert_status 1 "rules refuse LAN without iface" -- hs_ufw_rules eth0 192.168.1.0/24
assert_status 1 "rules refuse unknown iface" -- hs_ufw_rules eth0 192.168.1.0/24@eth9
assert_status 1 "rules refuse bad wired iface" -- hs_ufw_rules 'eth9' 192.168.1.0/24@eth0
bin="$d/bin"; mkdir -p "$bin"
printf '#!/bin/sh\necho "10.9.0.0/24 dev wg0 src 10.9.0.1"\necho "192.168.1.0/24 dev eth0 src 192.168.1.x"\n' > "$bin/ip"; chmod +x "$bin/ip"
assert_eq 192.168.1.0/24@eth0 "$(PATH="$bin:$PATH" hs_lan_resolve 192.168.1.0/24)" "plain CIDR gets its iface"
assert_eq 192.168.1.0/24@wlan0 "$(hs_lan_resolve 192.168.1.0/24@wlan0)" "explicit iface kept"
assert_status 1 "CIDR without route rejected" -- env PATH="$bin:$PATH" sh -c ". '$ROOT/host/host-setup-lib.sh'; hs_lan_resolve 172.16.0.0/24"
assert_eq "192.168.1.0/24@eth0" "$(PATH="$bin:$PATH" hs_lan_candidates)" "candidates: physical only, with iface"
foreign=$(printf '3389/tcp ALLOW 10.0.0.0/8\n3389/tcp on eth0 ALLOW 169.254.0.0/16 # olass\n22 ALLOW Anywhere\n' | hs_foreign_3389)
assert_eq "3389/tcp ALLOW 10.0.0.0/8" "$foreign" "foreign 3389 rules detected"
numbered='Status: active

     To                         Action      From
     --                         ------      ----
[ 1] 22/tcp                     ALLOW IN    Anywhere
[ 2] 3389/tcp on eth0           ALLOW IN    169.254.0.0/16             # olass
[ 3] 3389/tcp                   ALLOW IN    10.0.0.0/8                 # other
[ 4] 80/tcp                     ALLOW IN    Anywhere                   # olass-web
[ 5] 3389/tcp on en+            ALLOW IN    169.254.0.0/16             # seconddisplay
[ 9] 22/tcp (v6)                ALLOW IN    Anywhere (v6)
[10] 3389/tcp on wlan0          ALLOW IN    192.168.1.0/24             # olass
[11] 3389/tcp (v6)              ALLOW IN    Anywhere (v6)              # olass
'
assert_eq "11 10 5 2" "$(printf '%s' "$numbered" | hs_ours_numbered | tr '\n' ' ' | sed 's/ $//')" "our rule numbers (old seconddisplay tag too), highest first"
assert_eq "" "$(printf 'Status: active\n[ 1] 22/tcp ALLOW IN Anywhere\n' | hs_ours_numbered)" "no rules of ours"
assert_eq "[ 3] 3389/tcp                   ALLOW IN    10.0.0.0/8                 # other" "$(printf '%s' "$numbered" | hs_foreign_3389)" "foreign check ignores ours"
nm=$(printf 'u1\tauto\tConnessione via cavo 1\nu2\tdisabled\tConnessione via cavo 2\nu3\tshared\tlab-direct\nu4\tmanual\tufficio\nu5\tauto\tcavo 3\n' | hs_nm_auto 2>"$d/nm.err")
assert_eq "u1 u5" "$(echo $nm)" "only ipv4.method=auto profiles"
nmerr=$(cat "$d/nm.err")
assert_contains "$nmerr" "skipping «Connessione via cavo 2»: ipv4.method=disabled" "skip note disabled"
assert_contains "$nmerr" "skipping «lab-direct»: ipv4.method=shared" "skip note shared"
assert_contains "$nmerr" "skipping «ufficio»: ipv4.method=manual" "skip note manual"
assert_status 0 "32-char password ok" -- hs_valid_password "$p"
assert_status 1 "short password rejected" -- hs_valid_password abc
assert_status 1 "bad password chars rejected" -- hs_valid_password "$(printf '%031d!' 0)"

printf 'old\n' > "$d/sd.conf"; chmod 644 "$d/sd.conf"
hs_write_conf "$d/sd.conf" mydesktop olass "$p" "$want"
assert_eq 600 "$(stat -c %a "$d/sd.conf")" "conf is private"
. "$ROOT/stick/files/sd-client-lib.sh"
assert_status 0 "stick accepts the generated conf" -- sd_conf_load "$d/sd.conf"

out=$(HOME="$d/home" XDG_CONFIG_HOME= XDG_DATA_HOME= sh "$ROOT/host/host-setup.sh" --dry-run --lan 192.168.1.0/24@wlan0 2>&1)
assert_contains "$out" "DRY: grdctl rdp enable" "dry-run shows grd enable"
assert_contains "$out" "screen-share-mode extend" "dry-run sets extend"
assert_contains "$out" "DRY: sudo ufw allow in on eth0 from 169.254.0.0/16" "dry-run shows link-local on eth0"
assert_contains "$out" "DRY: sudo ufw allow in on wlan0 from 192.168.1.0/24" "dry-run shows LAN on wlan0"
assert_contains "$out" "would be replaced" "dry-run says old rules are replaced"
case $out in *"in on wg0"*|*"169.254.0.0/16 on wlan0"*|*"on wlan0 from 169.254"*) _t_ko "link-local only on wired" ;; *) _t_ok ;; esac
case $out in *restart*) _t_ko "no restart without --rotate" ;; *) _t_ok ;; esac
out=$(HOME="$d/home" XDG_CONFIG_HOME= XDG_DATA_HOME= sh "$ROOT/host/host-setup.sh" --dry-run --rotate --lan 192.168.1.0/24@wlan0 2>&1)
assert_contains "$out" "DRY: systemctl --user restart gnome-remote-desktop" "rotate restarts grd"
# NM failure is not fatal and sd.conf is still written (stubbed real run, all tools faked)
fb="$d/fakebin"; fh="$d/fakehome"; mkdir -p "$fb"
for t in sudo grdctl gsettings systemctl uname; do printf '#!/bin/sh\n[ "$(basename "$0")" = uname ] && echo mydesktop\ncase "$*" in *"status verbose"*) echo "Default: deny (incoming)" ;; esac\nexit 0\n' > "$fb/$t"; chmod +x "$fb/$t"; done
# grdctl logs its arguments and, for set-credentials, what it reads on stdin
cat > "$fb/grdctl" <<EOF
#!/bin/sh
echo "\$*" >> "$d/grdctl.args"
case "\$*" in "rdp set-credentials "*) cat > "$d/grdctl.stdin" ;; esac
exit 0
EOF
case $(cat "$ROOT/host/host-setup.sh") in *"$(printf '%s' '$(hostname')"*) _t_ko "host name from uname -n, not hostname (inetutils)" ;; *) _t_ok ;; esac
cat > "$fb/nmcli" <<'NM'
#!/bin/sh
case "$*" in
    "-t -f UUID,TYPE con show") printf 'u1:802-3-ethernet\nu2:802-3-ethernet\nw1:802-11-wireless\n' ;;
    "-g ipv4.method con show u1") echo auto ;;
    "-g ipv4.method con show u2") echo disabled ;;
    "-g connection.id con show u1") echo "cavo 1" ;;
    "-g connection.id con show u2") echo "cavo 2" ;;
    "con modify u1 ipv4.link-local fallback") echo "Errore: finto" >&2; exit 10 ;;
    *) echo "unexpected nmcli $*" >&2; exit 99 ;;
esac
NM
chmod +x "$fb/nmcli"
out=$(PATH="$fb:$PATH" HOME="$fh" XDG_CONFIG_HOME= XDG_DATA_HOME= sh "$ROOT/host/host-setup.sh" --lan 192.168.1.0/24@wlan0 2>&1); rc=$?
assert_eq 0 "$rc" "real run survives nmcli failure"
assert_contains "$out" "skipping «cavo 2»: ipv4.method=disabled" "disabled profile skipped"
assert_contains "$out" "Warning: link-local not set on «u1»" "modify failure warned"
case $out in *unexpected*) _t_ko "unexpected nmcli call: $out" ;; *) _t_ok ;; esac
assert_status 0 "sd.conf written after NM warnings" -- sd_conf_load "$fh/.config/olass/sd.conf"
assert_eq "$(hs_fingerprint "$fh/.local/share/olass/rdp-cert.pem")" "$(sed -n 's/^SD_CERT_SHA256=//p' "$fh/.config/olass/sd.conf")" "conf pins the generated cert"
fp1=$(sed -n 's/^SD_CERT_SHA256=//p' "$fh/.config/olass/sd.conf")
rm "$fh/.config/olass/sd.conf"
out=$(PATH="$fb:$PATH" HOME="$fh" XDG_CONFIG_HOME= XDG_DATA_HOME= sh "$ROOT/host/host-setup.sh" --lan 192.168.1.0/24@wlan0 2>&1)
assert_eq "$fp1" "$(sed -n 's/^SD_CERT_SHA256=//p' "$fh/.config/olass/sd.conf")" "re-run without conf reuses cert"
assert_status 0 "re-run writes a valid conf with new password" -- sd_conf_load "$fh/.config/olass/sd.conf"
# The password reaches grdctl on stdin: on its command line, any local user could read it with ps.
pw=$(sed -n 's/^SD_PASS=//p' "$fh/.config/olass/sd.conf")
case $(cat "$d/grdctl.args") in *"$pw"*) _t_ko "password not on grdctl's command line" ;; *) _t_ok ;; esac
assert_eq "$pw" "$(cat "$d/grdctl.stdin" 2>/dev/null)" "password given to grdctl on stdin"
assert_status 1 "bad --lan aborts" -- env HOME="$d/home" sh "$ROOT/host/host-setup.sh" --dry-run --lan 0.0.0.0/0@eth0
case $out in *"0.0.0.0/0"*) _t_ko "never allow everything" ;; *) _t_ok ;; esac
[ ! -e "$d/home/.config/olass/sd.conf" ] && _t_ok || _t_ko "dry-run writes nothing"
[ ! -e "$d/home" ] && _t_ok || _t_ko "dry-run creates no files under HOME"
test_done
