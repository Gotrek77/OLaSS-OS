#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Rewrite the stick boot menus from the ISO originals (*.orig): default entry renamed
# "OLaSS-OS", plus "Safe graphics" (sd.safe: pixman renderer) and "Debug" (sd.debug); 3 s timeout.
# Usage: boot-entries.sh STICK_ROOT   (reads/writes boot/syslinux/syslinux.cfg, boot/grub/grub.cfg)
#
# Alpine 3.25 ISO boot/syslinux/syslinux.cfg (verbatim):
#   TIMEOUT 10
#   PROMPT 1
#   DEFAULT lts
#
#   LABEL lts
#   MENU LABEL Linux lts
#   KERNEL /boot/vmlinuz-lts
#   INITRD /boot/initramfs-lts
#   FDTDIR /boot/dtbs-lts
#   APPEND modules=loop,squashfs,sd-mod,usb-storage quiet
# Alpine 3.25 ISO boot/grub/grub.cfg (verbatim; tab after linux/initrd):
#   set timeout=1
#
#   menuentry "Linux lts" {
#   linux	/boot/vmlinuz-lts modules=loop,squashfs,sd-mod,usb-storage quiet
#   initrd	/boot/initramfs-lts
#   }
# (both APPEND and linux lines end with a trailing space in the originals)
set -eu
[ -d "${1:-}" ] || { echo "usage: $0 STICK_ROOT" >&2; exit 2; }
SYSLINUX="$1/boot/syslinux/syslinux.cfg"
GRUB="$1/boot/grub/grub.cfg"
SAFE_ARGS="sd.safe"   # pixman on the native KMS driver; nomodeset would leave BIOS without a DRM device
DEBUG_ARGS="sd.debug"
# Alpine's init mounts every partition it can read, looking for the stick's files. On the laptop's own ext4 that is a
# write, even read-only: the kernel replays the journal of a Linux that was hibernated or not shut down cleanly.
KERNEL_ARGS="module_blacklist=ext4"   # In every entry; the stick itself is FAT.

# First LABEL block, emitted as lts/safe/debug; header kept with TIMEOUT 30 (tenths) and a menu UI.
syslinux_cfg() {
    awk -v all="$KERNEL_ARGS" -v safe="$SAFE_ARGS" -v dbg="$DEBUG_ARGS" '
        function emit(label, title, extra,   i, l) {
            print ""; print "LABEL " label; print "MENU LABEL " title
            for (i = 1; i <= n; i++) {
                l = blk[i]
                if (l ~ /^[ \t]*APPEND[ \t]/) { sub(/[ \t]+$/, "", l); l = l " " all; if (extra != "") l = l " " extra }
                print l
            }
        }
        /^[ \t]*LABEL[ \t]/ { lab++; if (lab == 1) { first = $2 }; next }
        lab == 0 && /^[ \t]*TIMEOUT[ \t]/ { print "TIMEOUT 30"; next }
        lab == 0 && /^[ \t]*DEFAULT[ \t]/ { def = 1; print; next }
        lab == 0 && /^[ \t]*$/ { next }
        lab == 0 { print; next }
        lab == 1 && /^[ \t]*MENU[ \t]+LABEL[ \t]/ { next }
        lab == 1 && !/^[ \t]*$/ { blk[++n] = $0 }
        END {
            if (n == 0) { print "no LABEL block" > "/dev/stderr"; exit 1 }
            if (!def) print "DEFAULT " first
            print "UI menu.c32"
            emit(first, "OLaSS-OS", "")
            emit("safe", "Safe graphics", safe)
            emit("debug", "Debug", dbg)
        }' "$1"
}

# First menuentry body, emitted three times; set timeout=3.
grub_cfg() {
    awk -v all="$KERNEL_ARGS" -v safe="$SAFE_ARGS" -v dbg="$DEBUG_ARGS" '
        function emit(title, extra,   i, l) {
            print ""; print "menuentry \"" title "\" {"
            for (i = 1; i <= n; i++) {
                l = blk[i]
                if (l ~ /^[ \t]*linux[ \t]/) { sub(/[ \t]+$/, "", l); l = l " " all; if (extra != "") l = l " " extra }
                print l
            }
            print "}"
        }
        /^[ \t]*menuentry[ \t]/ { ent++; inb = 1; next }
        inb && /^[ \t]*}/ { inb = 0; next }
        inb && ent == 1 { blk[++n] = $0; next }
        inb { next }
        ent == 0 && /^[ \t]*set[ \t]+timeout=/ { print "set timeout=3"; next }
        ent == 0 && !/^[ \t]*$/ { print }
        END {
            if (n == 0) { print "no menuentry block" > "/dev/stderr"; exit 1 }
            emit("OLaSS-OS", "")
            emit("Safe graphics", safe)
            emit("Debug", dbg)
        }' "$1"
}

[ -f "$SYSLINUX.orig" ] && { syslinux_cfg "$SYSLINUX.orig" > "$SYSLINUX.new" && mv "$SYSLINUX.new" "$SYSLINUX"; }
[ -f "$GRUB.orig" ] && { grub_cfg "$GRUB.orig" > "$GRUB.new" && mv "$GRUB.new" "$GRUB"; }
[ -f "$SYSLINUX.orig" ] || [ -f "$GRUB.orig" ] || { echo "no syslinux.cfg.orig nor grub.cfg.orig in $1" >&2; exit 1; }
