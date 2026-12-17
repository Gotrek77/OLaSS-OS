#!/bin/sh
# Build the stick's apkovl from stick/overlay + stick/files. No secrets: sd.conf is added by write-stick.sh.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${OUT:-$ROOT/build/seconddisplay.apkovl.tar.gz}
KEY_PUB=${KEY_PUB:-$ROOT/keys/sd-repo.rsa.pub}
F=$ROOT/stick/files
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
cp -a "$ROOT/stick/overlay/." "$t/"
mkdir -p "$t/etc/apk/keys" "$t/etc/greetd" "$t/etc/init.d" "$t/etc/conf.d" "$t/etc/local.d" \
         "$t/usr/bin" "$t/usr/lib/seconddisplay/lang"
cp "$KEY_PUB" "$t/etc/apk/keys/sd-repo.rsa.pub"
install -m 644 "$F/greetd.toml" "$t/etc/greetd/config.toml"
install -m 755 "$F/init.d/sd-net" "$F/init.d/sd-config" "$t/etc/init.d/"
install -m 755 "$F/sd-client" "$F/sd-status" "$F/sd-session" "$F/sd-net" "$F/sd-toram" "$F/sd-notice" "$t/usr/bin/"
install -m 755 "$F/zcip.script" "$F/udhcpc-ll.script" "$t/usr/lib/seconddisplay/"
install -m 644 "$F/sd-client-lib.sh" "$F/sd-net-lib.sh" "$F/sd-toram-lib.sh" "$t/usr/lib/seconddisplay/"
install -m 644 "$ROOT/lang/i18n.sh" "$ROOT"/lang/*.lang "$t/usr/lib/seconddisplay/lang/"
# supervised: greetd quits when its default_session ends, and must come back by itself
# dropbear runs only on the Debug boot (sd-user.start); -s: no password logins, keys only
printf 'DROPBEAR_OPTS="-s"\n' > "$t/etc/conf.d/dropbear"
printf 'rc_need="sd-config"\nsupervisor=supervise-daemon\nrespawn_delay=2\nrespawn_max=0\n' > "$t/etc/conf.d/greetd"
cat > "$t/etc/local.d/sd-user.start" <<'EOS'
#!/bin/sh
# Local console only with the Debug entry (root autologin on tty1); otherwise no getty on tty1-6.
# The ttyS0 getty stays: test-vm.sh drives the VM through it.
# Debug entry also: SSH as root, key only, when write-stick.sh put sd-debug.pub on the boot media.
if grep -qw sd.debug /proc/cmdline; then
    sed -i 's|^tty1::.*|tty1::respawn:/bin/login -f root|' /etc/inittab
    key=$(ls /media/*/sd-debug.pub 2>/dev/null | head -n 1)
    if [ -n "$key" ]; then
        install -d -m 700 /root/.ssh && install -m 600 "$key" /root/.ssh/authorized_keys && rc-service dropbear start
    fi
else
    sed -i '/^tty[1-6]::/d' /etc/inittab
fi
kill -HUP 1
# modloop to RAM in the background, so the stick can be pulled out once the note appears
setsid /usr/bin/sd-toram </dev/null >/dev/null 2>&1 &
exit 0
EOS
chmod 755 "$t/etc/local.d/sd-user.start"
rl() { lvl=$1; shift; mkdir -p "$t/etc/runlevels/$lvl"; for s; do ln -sf "/etc/init.d/$s" "$t/etc/runlevels/$lvl/$s"; done; }
# /dev manager = eudev, as `setup-devd udev` does: no mdev, no hwdrivers; udev-postmount in default.
rl sysinit devfs dmesg modloop udev udev-trigger udev-settle
rl boot hwclock modules sysctl hostname bootmisc syslog sd-config
rl default local seatd greetd avahi-daemon sd-net acpid udev-postmount
rl shutdown mount-ro killprocs
mkdir -p "$(dirname "$OUT")"
tar -C "$t" --owner=0 --group=0 -czf "$OUT" etc usr
