#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# pkg-hint.sh: distribution detection, package names and install commands.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT/pkg-hint.sh"
d=$(test_tmpdir)
osr() { printf '%s\n' "$@" > "$d/os-release"; pkg_family "$d/os-release"; }

assert_eq apt "$(osr ID=debian)" "Debian"
assert_eq apt "$(osr ID=linuxmint 'ID_LIKE="ubuntu debian"')" "Mint through ID_LIKE"
assert_eq dnf "$(osr ID=fedora)" "Fedora"
assert_eq dnf "$(osr 'ID="rocky"' 'ID_LIKE="rhel centos fedora"')" "Rocky through quoted ID_LIKE"
assert_eq pacman "$(osr ID=cachyos ID_LIKE=arch)" "CachyOS through ID_LIKE"
assert_eq zypper "$(osr ID=opensuse-tumbleweed 'ID_LIKE="opensuse suse"')" "openSUSE"
assert_eq "" "$(osr ID=gentoo)" "unknown distribution"
assert_eq "" "$(pkg_family "$d/none")" "no os-release"

assert_eq "sudo apt install qemu-system-x86 mtools gpgv" "$(pkg_hint apt qemu-system-x86_64 mcopy mtype gpgv)" "apt, one package per tool family"
assert_eq "sudo dnf install qemu-system-x86-core gnupg2" "$(pkg_hint dnf qemu-system-x86_64 gpg gpgv)" "dnf merges gpg and gpgv"
assert_eq "sudo pacman -S --needed glib2 socat" "$(pkg_hint pacman gdbus socat)" "pacman"
assert_eq "sudo zypper install qemu-x86 gpg2" "$(pkg_hint zypper qemu-system-x86_64 gpgv)" "zypper"
assert_eq "sudo zypper install util-linux-systemd util-linux" "$(pkg_hint zypper lsblk flock)" "openSUSE keeps lsblk apart"
assert_eq "dosfstools e2fsprogs" "$(pkg_hint "" mkfs.vfat debugfs)" "unknown family lists packages"
assert_status 1 "unknown family returns 1" -- pkg_hint "" curl

# missing_tools against a PATH that has only some of the programs.
mkdir "$d/bin"; ln -s "$(command -v grep)" "$d/bin/grep"   # missing_tools needs grep for the tar check
for t in sh mcopy; do printf '#!/bin/sh\n' > "$d/bin/$t"; chmod +x "$d/bin/$t"; done
printf '#!/bin/sh\necho "tar (GNU tar) 1.35"\n' > "$d/bin/tar"; chmod +x "$d/bin/tar"
assert_eq "socat" "$(PATH="$d/bin" missing_tools mcopy socat tar)" "only the absent program"
printf '#!/bin/sh\necho "bsdtar 3.7.2"\n' > "$d/bin/tar"
assert_eq "tar" "$(PATH="$d/bin" missing_tools tar mcopy)" "a non-GNU tar counts as missing"
test_done
