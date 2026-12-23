#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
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

# First LABEL block, emitted as lts/safe/debug; header kept with TIMEOUT 30 (tenths) and a menu over boot-menu.png
# (vesamenu.c32 shows the entries as text where it finds no graphics mode).
syslinux_cfg() {
    awk -v safe="$SAFE_ARGS" -v dbg="$DEBUG_ARGS" '
        function emit(label, title, extra,   i, l) {
            print ""; print "LABEL " label; print "MENU LABEL " title
            for (i = 1; i <= n; i++) {
                l = blk[i]
                if (l ~ /^[ \t]*APPEND[ \t]/) { sub(/[ \t]+$/, "", l); if (extra != "") l = l " " extra }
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
            print "UI vesamenu.c32"
            print "MENU BACKGROUND boot-menu.png"
            # Text cells of 8x16 on 640x480: the entries go below the picture.
            print "MENU WIDTH 32"; print "MENU MARGIN 4"; print "MENU HSHIFT 24"; print "MENU VSHIFT 17"
            print "MENU ROWS 3"; print "MENU TABMSGROW 9"; print "MENU TIMEOUTROW 10"; print "MENU CMDLINEROW 9"
            print "MENU COLOR screen 37;40 #ffd9caf7 #00000000 none"
            print "MENU COLOR border 30;40 #00000000 #00000000 none"
            print "MENU COLOR title 37;40 #ffd9caf7 #00000000 none"
            print "MENU COLOR unsel 37;40 #ffd9caf7 #00000000 none"
            print "MENU COLOR sel 30;47 #ff1d0a24 #ffffc72e none"
            print "MENU COLOR tabmsg 37;40 #ff8f869c #00000000 none"
            print "MENU COLOR timeout_msg 37;40 #ff8f869c #00000000 none"
            print "MENU COLOR timeout 37;40 #ffffffff #00000000 none"
            emit(first, "OLaSS-OS", "")
            emit("safe", "Safe graphics", safe)
            emit("debug", "Debug", dbg)
        }' "$1"
}

# First menuentry body, emitted three times; set timeout=3.
grub_cfg() {
    awk -v safe="$SAFE_ARGS" -v dbg="$DEBUG_ARGS" '
        function emit(title, extra,   i, l) {
            print ""; print "menuentry \"" title "\" {"
            for (i = 1; i <= n; i++) {
                l = blk[i]
                if (l ~ /^[ \t]*linux[ \t]/) { sub(/[ \t]+$/, "", l); if (extra != "") l = l " " extra }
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
