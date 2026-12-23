#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
mkdir -p "$d/keys"; : > "$d/keys/sd-repo.rsa.pub"
OUT="$d/o.tar.gz" KEY_PUB="$d/keys/sd-repo.rsa.pub" sh "$ROOT/stick/make-apkovl.sh"
l=$(tar -tzvf "$d/o.tar.gz")
assert_contains "$l" "usr/bin/sd-measure" "sampler installed"
for p in etc/apk/world etc/apk/keys/sd-repo.rsa.pub etc/greetd/config.toml usr/bin/sd-client \
         usr/lib/olass/sd-client-lib.sh usr/lib/olass/lang/i18n.sh usr/lib/olass/lang/en.lang usr/lib/olass/lang/it.lang usr/lib/olass/zcip.script usr/lib/olass/udhcpc-ll.script etc/init.d/sd-net etc/init.d/sd-config \
         etc/runlevels/default/greetd etc/runlevels/default/sd-net etc/runlevels/default/avahi-daemon \
         etc/runlevels/default/acpid etc/runlevels/boot/sd-config etc/local.d/sd-user.start etc/conf.d/greetd \
         etc/runlevels/sysinit/udev etc/runlevels/sysinit/udev-trigger etc/runlevels/default/udev-postmount \
         etc/runlevels/default/seatd; do
    assert_contains "$l" "$p" "overlay has $p"
done
assert_contains "$(echo "$l" | grep ' usr/bin/sd-client$')" "rwxr-xr-x" "sd-client executable"
assert_contains "$(echo "$l" | grep ' usr/bin/sd-client$')" "root/root" "owned by root"
case $l in *sd.conf*) _t_ko "no secrets in the overlay" ;; *) _t_ok ;; esac
# firmware comes from the ISO modloop (modules/firmware); the package would be ~850 MB in RAM
case $(tar -xzOf "$d/o.tar.gz" etc/apk/world) in *linux-firmware*) _t_ko "no linux-firmware in world" ;; *) _t_ok ;; esac
gc=$(tar -xzOf "$d/o.tar.gz" etc/conf.d/greetd)
assert_contains "$gc" 'rc_need="sd-config"' "greetd waits for sd-config"
assert_contains "$gc" "supervisor=supervise-daemon" "greetd supervised: restarted if it exits"
assert_contains "$gc" "respawn_max=0" "greetd respawned without limit"
# cage's child must never exit, or the stick freezes on the status screen
ss=$(tar -xzOf "$d/o.tar.gz" usr/bin/sd-session)
assert_contains "$ss" "while :; do /usr/bin/sd-client" "sd-client restarted inside the cage session"
assert_contains "$ss" 'grep -qw sd.debug "$CMDLINE" && vt=-s' "VT switching only on the Debug boot"
assert_contains "$ss" 'exec "$CAGE" $vt --' "cage gets the VT switching flag"
assert_contains "$ss" "CMDLINE=\${SD_CMDLINE:-/proc/cmdline}" "the kernel command line is read from /proc"
case $ss in *"exec /usr/bin/sd-client"*) _t_ko "sd-client must not be cage's last process" ;; *) _t_ok ;; esac
case $l in *runlevels/sysinit/mdev*) _t_ko "mdev must not coexist with udev" ;; *) _t_ok ;; esac
# power button = power off, lid does nothing (acpid's default handler suspends on laptops)
assert_contains "$(echo "$l" | grep ' etc/acpi/handler.sh$')" "rwxr-xr-x" "acpi handler executable"
ah=$(tar -xzOf "$d/o.tar.gz" etc/acpi/handler.sh)
assert_contains "$ah" "button/power*) poweroff" "power button powers off"
case $ah in *suspend*) _t_ko "acpi handler never suspends" ;; *) _t_ok ;; esac
# udevadm settle must not stall the boot for its default 120 s
assert_contains "$(tar -xzOf "$d/o.tar.gz" etc/conf.d/udev-settle)" "udev_settle_timeout=15" "udev settle capped at 15 s"
# local console only with the Debug entry; the serial one too (test-vm.sh boots Debug)
us=$(tar -xzOf "$d/o.tar.gz" etc/local.d/sd-user.start)
# modloop to RAM: started in the background on every boot; the kiosk shows the note on top of FreeRDP
assert_contains "$us" "setsid /usr/bin/sd-toram </dev/null >/dev/null 2>&1 &" "sd-toram started in the background"
for p in usr/bin/sd-identity usr/bin/sd-power usr/lib/olass/sd-identity-lib.sh usr/bin/sd-toram usr/bin/sd-notice usr/lib/olass/sd-toram-lib.sh; do
    assert_contains "$l" " $p" "$p in the overlay"
done
assert_contains "$ss" "/usr/bin/sd-notice &" "sd-notice runs in the kiosk"
# SSH: Debug boot only, key only; never in a runlevel
assert_contains "$us" "/root/.ssh/authorized_keys && rc-service dropbear start" "dropbear started by the Debug branch"
assert_contains "$(tar -xzOf "$d/o.tar.gz" etc/conf.d/dropbear)" 'DROPBEAR_OPTS="-s"' "dropbear refuses passwords"
if echo "$l" | grep -q "runlevels/[a-z]*/dropbear"; then _t_ko "dropbear must not be in a runlevel"; else _t_ok; fi
assert_contains "$us" "/^tty[1-6]::/d" "tty1-6 gettys removed outside sd.debug"
assert_contains "$us" "tty1::respawn:/bin/login -f root" "sd.debug autologin on tty1"
# run the script against a fake inittab, with and without sd.debug
it=$(test_tmpdir)
printf '::sysinit:/sbin/openrc sysinit\ntty1::respawn:/sbin/getty 38400 tty1\ntty6::respawn:/sbin/getty 38400 tty6\nttyS0::respawn:/sbin/getty -L 0 ttyS0 vt100\n' > "$it/inittab.orig"
printf '#!/bin/sh\necho "$*" >> "%s/killed"\n' "$it" > "$it/kill"; chmod +x "$it/kill"
printf 'root::20000:0:::::\ndisplay:!:20000:0:99999:7:::\n' > "$it/shadow.orig"
runus() {   # CMDLINE: run sd-user.start with paths pointed at $it
    cp "$it/inittab.orig" "$it/inittab"; cp "$it/shadow.orig" "$it/shadow"; echo "$1" > "$it/cmdline"; : > "$it/killed"
    mkdir -p "$it/avahi"; : > "$it/avahi/ssh.service"; : > "$it/avahi/sftp-ssh.service"; : > "$it/avahi/other.service"
    echo "$us" | sed "s|/proc/cmdline|$it/cmdline|; s|/etc/inittab|$it/inittab|g; s|/etc/shadow|$it/shadow|g; s|kill -HUP 1|$it/kill -HUP 1|; s|/usr/bin/sd-toram|true|; s|/etc/avahi/services|$it/avahi|g; s|avahi-daemon -r|true|" | sh
}
runus "BOOT_IMAGE=vmlinuz quiet"
assert_eq "::sysinit:/sbin/openrc sysinit" "$(cat "$it/inittab")" "normal boot: no getty at all, serial included"
# Alpine's diskless root has an empty password: locked with '*' on every boot,
# not '!', which dropbear would read as a locked account and refuse the key.
assert_eq "root:*:20000:0:::::
display:!:20000:0:99999:7:::" "$(cat "$it/shadow")" "normal boot: root locked, other users untouched"
assert_eq "-HUP 1" "$(cat "$it/killed")" "init re-reads inittab"
# No SSH on a normal boot, so avahi must not advertise it either.
assert_eq "other.service" "$(ls "$it/avahi")" "normal boot: ssh services not advertised over mDNS"
assert_contains "$us" "avahi-daemon -r" "avahi reloads its services"
runus "quiet sd.debug"
assert_eq "other.service sftp-ssh.service ssh.service" "$(ls "$it/avahi" | paste -sd' ')" "debug boot: ssh still advertised"
assert_contains "$(cat "$it/inittab")" "tty1::respawn:/bin/login -f root" "debug boot: root on tty1"
assert_contains "$(cat "$it/inittab")" "tty6::respawn:/sbin/getty" "debug boot: other gettys kept"
assert_contains "$(cat "$it/inittab")" "ttyS0::respawn:/bin/login -f root" "debug boot: root on the serial console"
assert_eq "root:*:20000:0:::::" "$(sed -n 1p "$it/shadow")" "debug boot: root locked too"
# test-vm.sh needs that serial root shell, so its VM boots the Debug entry.
assert_contains "$(cat "$ROOT/test-vm.sh")" "DEFAULT debug" "test-vm boots the Debug entry"
# Kernel hardening that costs nothing on a kiosk: no magic SysRq keys from
# the keyboard, no kernel addresses for the kiosk user.
sc=$(tar -xzOf "$d/o.tar.gz" etc/sysctl.d/olass.conf 2>/dev/null)
assert_contains "$sc" "kernel.sysrq = 0" "SysRq disabled"
assert_contains "$sc" "kernel.kptr_restrict = 1" "kernel pointers hidden"
# Releases: VERSION is semver, and the stick carries it for the status screen.
v=$(cat "$ROOT/VERSION" 2>/dev/null)
case $v in [0-9]*.[0-9]*.[0-9]*) _t_ok ;; *) _t_ko "VERSION is MAJOR.MINOR.PATCH ([$v])" ;; esac
assert_eq "$v" "$(tar -xzOf "$d/o.tar.gz" usr/lib/olass/VERSION 2>/dev/null)" "overlay carries VERSION"
assert_contains "$(cat "$ROOT/stick/files/sd-status")" "/usr/lib/olass/VERSION" "status screen shows the version"
test_done
