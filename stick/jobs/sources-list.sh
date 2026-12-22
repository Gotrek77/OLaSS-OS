#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Print SOURCES.txt: which source code builds every package on the stick.
# Whoever gives a stick or the image to someone else conveys these binaries,
# and the GPL packages among them (kernel, busybox and more) oblige them to
# offer the corresponding source. This file says where it is.
#
# Usage: sources-list.sh APKINDEX ALPINE_RELEASE OLASS_VERSION FREERDP_APORTS_COMMIT [CRATES VENDOR_SHA256]
# ALPINE_RELEASE is the ISO's, e.g. 3.25.0.
# APKINDEX is the uncompressed index text (tar -xzOf APKINDEX.tar.gz APKINDEX).
# One row per origin (source package) and version; o: is the origin, c: the
# aports commit Alpine built it from, L: the licence. Our FreeRDP has no c:,
# so its row points to the commit build-freerdp.sh fetched it from;
# olass-client is built from the OLaSS-OS repository itself.
# CRATES is the list of the Rust crates in olass-client, one per line (name,
# version, licence, source), as stick/olass-client/vendor.sh writes it, and
# VENDOR_SHA256 the sha256 of olass-client-vendor.tar.gz, the tarball of
# their source published with the release.
{ [ $# -eq 4 ] || { [ $# -eq 6 ] && [ -r "$5" ] && echo "$6" | grep -qx '[0-9a-f]\{64\}'; }; } && [ -r "$1" ] ||
    { echo "usage: $0 APKINDEX ALPINE_RELEASE OLASS_VERSION FREERDP_APORTS_COMMIT [CRATES VENDOR_SHA256]" >&2; exit 2; }
BRANCH=${2%.*}
cat <<EOF
OLaSS-OS $3 - sources of the software on this stick

The OLaSS-OS system (the apkovl, olass.apkovl.tar.gz) is free software under
GPL-3.0-or-later. Its source is the OLaSS-OS repository, at the tag v$3
or at the commit this image was built from:
  https://github.com/Gotrek77/OLaSS-OS

The boot files (Linux kernel, modloop with the kernel modules and firmware,
initramfs, GRUB for UEFI) are those of the Alpine ISO
alpine-standard-$2-x86_64.iso, built from the aports tag v$2:
  https://gitlab.alpinelinux.org/alpine/aports/-/tree/v$2

Everything else is Alpine Linux $BRANCH packages, listed below with their
licences. Each comes from the Alpine aports repository at the commit shown:
  https://gitlab.alpinelinux.org/alpine/aports/-/tree/COMMIT
and the upstream source archives its APKBUILD names are mirrored at
  https://distfiles.alpinelinux.org/distfiles/v$BRANCH/

freerdp is rebuilt by OLaSS-OS: Alpine's APKBUILD at aports commit $4,
changed by stick/freerdp/APKBUILD.sed in the OLaSS-OS repository (H.264 via
FFmpeg and webcam redirection turned on, pkgrel 100).

If you give this stick or its image to someone, the GPL asks you to give
them the source as well: together with it, or with a written offer, valid
for at least three years, to provide it (GPL-2.0 section 3, GPL-3.0
section 6). Alpine may take old versions off its servers: if you hand out
sticks, keep your own copy of the source above.

origin  version  licence  aports-commit
EOF
awk -v fr="$4" -v ov="$3" '
    function src() {
        if (c != "") return c
        if (o == "freerdp") return fr " (rebuilt)"
        if (o == "olass-client") return "OLaSS-OS v" ov " (client/)"
        return "-"
    }
    function row() { if (o != "") print o "  " v "  " l "  " src() }
    /^$/ { row(); o = v = l = c = ""; next }
    /^o:/ { o = substr($0, 3) } /^V:/ { v = substr($0, 3) }
    /^L:/ { l = substr($0, 3) } /^c:/ { c = substr($0, 3) }
    END { row() }
' "$1" | sort -u
[ $# -eq 6 ] || exit 0
cat <<EOF

olass-client is built from client/ in the OLaSS-OS repository (above) and
these Rust crates, from crates.io (https://crates.io/crates/NAME/VERSION)
or from the git repository and commit shown. The source of all of them,
exactly as built into this image, is published with the release:
  https://github.com/Gotrek77/OLaSS-OS/releases/download/v$3/olass-client-vendor.tar.gz
  sha256 $6
The licence texts of those linked into it are on the stick in
/usr/share/licenses/olass-client/THIRD-PARTY.txt.gz.

crate  version  licence  source
EOF
cat "$5"
