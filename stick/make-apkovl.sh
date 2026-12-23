#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Build the stick's apkovl, the tarball Alpine's diskless init unpacks over
# the root filesystem at every boot: it is the whole OLaSS-OS system,
# made of stick/overlay (static files) and stick/files (our programs), plus
# the services each runlevel starts.
#
# No secrets go in here: the image is the same for everybody. sd.conf, with
# the password, is added to the stick by write-stick.sh.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${OUT:-$ROOT/build/olass.apkovl.tar.gz}
KEY_PUB=${KEY_PUB:-$ROOT/keys/sd-repo.rsa.pub}
F=$ROOT/stick/files
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
cp -a "$ROOT/stick/overlay/." "$t/"
mkdir -p "$t/etc/apk/keys" "$t/etc/greetd" "$t/etc/init.d" "$t/etc/conf.d" "$t/etc/local.d" "$t/etc/sysctl.d" \
         "$t/usr/bin" "$t/usr/lib/olass/lang"
cp "$KEY_PUB" "$t/etc/apk/keys/sd-repo.rsa.pub"
install -m 644 "$F/greetd.toml" "$t/etc/greetd/config.toml"
install -m 755 "$F/init.d/sd-net" "$F/init.d/sd-config" "$t/etc/init.d/"
install -m 755 "$F/sd-client" "$F/sd-status" "$F/sd-session" "$F/sd-net" "$F/sd-toram" "$F/sd-notice" \
    "$F/sd-identity" "$F/sd-power" "$t/usr/bin/"
install -m 755 "$ROOT/bench/measure.sh" "$t/usr/bin/sd-measure"
install -m 755 "$F/zcip.script" "$F/udhcpc-ll.script" "$t/usr/lib/olass/"
install -m 644 "$F/sd-client-lib.sh" "$F/sd-net-lib.sh" "$F/sd-toram-lib.sh" "$F/sd-identity-lib.sh" \
    "$t/usr/lib/olass/"
install -m 644 "$ROOT/lang/i18n.sh" "$ROOT"/lang/*.lang "$t/usr/lib/olass/lang/"
install -m 644 "$ROOT/VERSION" "$t/usr/lib/olass/VERSION"
# Nothing on a kiosk needs the magic SysRq keys or kernel addresses: off.
printf 'kernel.sysrq = 0\nkernel.kptr_restrict = 1\n' > "$t/etc/sysctl.d/olass.conf"
# dropbear (SSH) runs only on the Debug boot, see sd-user.start below; -s
# turns password logins off, so only a key from write-stick.sh gets in.
printf 'DROPBEAR_OPTS="-s"\n' > "$t/etc/conf.d/dropbear"
# greetd quits when its session ends (cage crashed, say). Supervised, it
# comes back by itself, forever: a kiosk has nobody to restart it.
printf 'rc_need="sd-config"\nsupervisor=supervise-daemon\nrespawn_delay=2\nrespawn_max=0\n' > "$t/etc/conf.d/greetd"
cat > "$t/etc/local.d/sd-user.start" <<'EOS'
#!/bin/sh
# Decide who gets a console. On a normal boot nobody: no getty at all, the
# serial one included. On the Debug boot entry, root is logged in on tty1
# and on the serial port (test-vm.sh drives its VM through it), and may log
# in over SSH with the key write-stick.sh put on the boot media, if any.
#
# Alpine's diskless root has an empty password. Lock it with '*', which no
# password matches: login -f does not ask for one, and dropbear still takes
# the key (it refuses only accounts locked with '!').
sed -i 's/^root:[^:]*:/root:*:/' /etc/shadow
if grep -qw sd.debug /proc/cmdline; then
    sed -i 's|^tty1::.*|tty1::respawn:/bin/login -f root|; s|^ttyS0::.*|ttyS0::respawn:/bin/login -f root|' /etc/inittab
    key=$(ls /media/*/sd-debug.pub 2>/dev/null | head -n 1)
    if [ -n "$key" ]; then
        install -d -m 700 /root/.ssh && install -m 600 "$key" /root/.ssh/authorized_keys && rc-service dropbear start
    fi
else
    sed -i '/^tty[1-6]::/d; /^ttyS0::/d' /etc/inittab
    # The avahi package advertises SSH over mDNS, which only the Debug
    # boot runs: on a normal boot the ad would point at a closed port.
    rm -f /etc/avahi/services/ssh.service /etc/avahi/services/sftp-ssh.service
    avahi-daemon -r 2>/dev/null
fi
kill -HUP 1
# Move the modloop to RAM in the background, so that the stick can be
# pulled out once the note appears on screen.
setsid /usr/bin/sd-toram </dev/null >/dev/null 2>&1 &
# Save new pairings on the stick (sd-identity load ran, so they can happen).
[ ! -e /run/sd-identity/key ] || setsid /usr/bin/sd-identity watch </dev/null >/dev/null 2>&1 &
# And do what the paired computer asks: power off or restart.
[ ! -e /run/sd-identity/key ] || setsid /usr/bin/sd-power </dev/null >/dev/null 2>&1 &
exit 0
EOS
chmod 755 "$t/etc/local.d/sd-user.start"
rl() { lvl=$1; shift; mkdir -p "$t/etc/runlevels/$lvl"; for s; do ln -sf "/etc/init.d/$s" "$t/etc/runlevels/$lvl/$s"; done; }
# eudev manages /dev, as `setup-devd udev` would set it up: no mdev and no
# hwdrivers, and udev-postmount in the default runlevel.
rl sysinit devfs dmesg modloop udev udev-trigger udev-settle
rl boot hwclock modules sysctl hostname bootmisc syslog sd-config
rl default local seatd greetd avahi-daemon sd-net acpid udev-postmount
rl shutdown mount-ro killprocs
mkdir -p "$(dirname "$OUT")"
tar -C "$t" --owner=0 --group=0 -czf "$OUT" etc usr
