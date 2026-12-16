#!/bin/sh
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
d=$(test_tmpdir)
mkdir -p "$d/keys"; : > "$d/keys/sd-repo.rsa.pub"
OUT="$d/o.tar.gz" KEY_PUB="$d/keys/sd-repo.rsa.pub" sh "$ROOT/stick/make-apkovl.sh"
l=$(tar -tzvf "$d/o.tar.gz")
for p in etc/apk/world etc/apk/keys/sd-repo.rsa.pub etc/greetd/config.toml usr/bin/sd-client \
         usr/lib/seconddisplay/sd-client-lib.sh usr/lib/seconddisplay/zcip.script etc/init.d/sd-net etc/init.d/sd-config \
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
case $ss in *"exec /usr/bin/sd-client"*) _t_ko "sd-client must not be cage's last process" ;; *) _t_ok ;; esac
case $l in *runlevels/sysinit/mdev*) _t_ko "mdev must not coexist with udev" ;; *) _t_ok ;; esac
test_done
