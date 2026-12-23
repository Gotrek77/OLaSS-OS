#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# stick/jobs/boot-entries.sh against the Alpine 3.25 ISO's real boot configs (tests/fixtures/iso-boot).
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
FX="$ROOT/tests/fixtures/iso-boot"
KARGS="modules=loop,squashfs,sd-mod,usb-storage quiet"
s=$(test_tmpdir); mkdir -p "$s/boot/syslinux" "$s/boot/grub"
cp "$FX/syslinux.cfg" "$s/boot/syslinux/syslinux.cfg.orig"
cp "$FX/grub.cfg" "$s/boot/grub/grub.cfg.orig"
assert_status 0 "rewrites both menus" -- sh "$ROOT/stick/jobs/boot-entries.sh" "$s"
sy=$(cat "$s/boot/syslinux/syslinux.cfg"); gr=$(cat "$s/boot/grub/grub.cfg")
assert_eq 3 "$(grep -c '^LABEL ' "$s/boot/syslinux/syslinux.cfg")" "three syslinux entries"
assert_contains "$sy" "TIMEOUT 30" "syslinux 3 s timeout"
assert_contains "$sy" "DEFAULT lts" "syslinux default kept"
assert_contains "$sy" "UI vesamenu.c32
MENU BACKGROUND boot-menu.png" "syslinux menu UI over the picture"
assert_contains "$sy" "LABEL lts
MENU LABEL OLaSS-OS" "default entry renamed"
assert_contains "$sy" "MENU LABEL Safe graphics" "safe entry"
assert_contains "$sy" "APPEND $KARGS sd.safe
" "safe args"
assert_contains "$sy" "APPEND $KARGS sd.debug" "debug args"
assert_eq 1 "$(grep -c "^APPEND $KARGS\$" "$s/boot/syslinux/syslinux.cfg")" "default APPEND unchanged"
assert_eq 3 "$(grep -c '^KERNEL /boot/vmlinuz-lts$' "$s/boot/syslinux/syslinux.cfg")" "kernel in every entry"
case $sy in *"Linux lts"*) _t_ko "old syslinux title dropped" ;; *) _t_ok ;; esac
case "$sy$gr" in *nomodeset*) _t_ko "no nomodeset: with it a BIOS boot has no DRM device for cage" ;; *) _t_ok ;; esac
assert_contains "$gr" "set timeout=3" "grub 3 s timeout"
assert_eq 3 "$(grep -c '^menuentry ' "$s/boot/grub/grub.cfg")" "three grub entries"
assert_eq 3 "$(grep -c '^initrd' "$s/boot/grub/grub.cfg")" "initrd in every grub entry"
T=$(printf '\t')
assert_contains "$gr" "menuentry \"OLaSS-OS\" {
linux$T/boot/vmlinuz-lts $KARGS
" "grub default entry"
assert_contains "$gr" "menuentry \"Safe graphics\" {
linux$T/boot/vmlinuz-lts $KARGS sd.safe
" "grub safe entry"
assert_contains "$gr" "menuentry \"Debug\" {
linux$T/boot/vmlinuz-lts $KARGS sd.debug
" "grub debug entry"
e=$(test_tmpdir)
assert_status 1 "fails without any .orig" -- sh "$ROOT/stick/jobs/boot-entries.sh" "$e"
assert_status 2 "fails without argument" -- sh "$ROOT/stick/jobs/boot-entries.sh"
test_done
