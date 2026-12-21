# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Which programs are missing, and which packages provide them on this
# distribution (sourced by lib.sh and write-stick.sh). POSIX sh.

# The distribution's package manager family, from os-release: apt, dnf,
# pacman or zypper; empty when unknown. ID comes first, then ID_LIKE, so
# Linux Mint counts as Ubuntu and Manjaro as Arch. $1 overrides the file.
pkg_family() {
    _f=${1:-/etc/os-release}
    [ -r "$_f" ] || return 0
    for _id in $(sed -n 's/^ID=//p; s/^ID_LIKE=//p' "$_f" | tr -d '"'); do
        case $_id in
            debian|ubuntu) echo apt; return 0 ;;
            fedora|rhel|centos) echo dnf; return 0 ;;
            arch) echo pacman; return 0 ;;
            opensuse*|suse|sles) echo zypper; return 0 ;;
        esac
    done
}

# The package that provides program $1 in family $2 (generic name if the
# family is empty or the program is not listed).
pkg_for() {
    case $1 in
        qemu-system-x86_64) case $2 in dnf) echo qemu-system-x86-core ;; zypper) echo qemu-x86 ;; *) echo qemu-system-x86 ;; esac ;;
        mkfs.vfat) echo dosfstools ;;
        mcopy|mtype|mdir) echo mtools ;;
        debugfs) echo e2fsprogs ;;
        gpg) case $2 in apt|pacman) echo gnupg ;; zypper) echo gpg2 ;; *) echo gnupg2 ;; esac ;;
        gpgv) case $2 in apt) echo gpgv ;; pacman) echo gnupg ;; zypper) echo gpg2 ;; *) echo gnupg2 ;; esac ;;
        gdbus) case $2 in apt) echo libglib2.0-bin ;; zypper) echo glib2-tools ;; *) echo glib2 ;; esac ;;
        awk) echo gawk ;;
        cmp) echo diffutils ;;
        lsblk) case $2 in zypper) echo util-linux-systemd ;; *) echo util-linux ;; esac ;;
        blockdev|flock) echo util-linux ;;
        umount) case $2 in apt) echo mount ;; *) echo util-linux ;; esac ;;
        truncate|timeout|od|dd|stty|nproc) echo coreutils ;;
        *) echo "$1" ;;
    esac
}

# Print the programs among $@ that are not on PATH; tar counts as missing
# unless it is GNU tar (the builds use --owner and --group).
missing_tools() {
    for _t; do
        if [ "$_t" = tar ]; then
            tar --version 2>/dev/null | grep -q 'GNU tar' || echo tar
        else
            command -v "$_t" >/dev/null 2>&1 || echo "$_t"
        fi
    done
}

# Print the command that installs the packages for programs $2...
# in family $1. With an unknown family, print only the package names and
# return 1, so the caller can word it differently.
pkg_hint() {
    _fam=$1; shift
    _pk=$(for _t; do pkg_for "$_t" "$_fam"; done | awk '!seen[$0]++' | tr '\n' ' ')
    _pk=${_pk% }
    case $_fam in
        apt) echo "sudo apt install $_pk" ;;
        dnf) echo "sudo dnf install $_pk" ;;
        pacman) echo "sudo pacman -S --needed $_pk" ;;
        zypper) echo "sudo zypper install $_pk" ;;
        *) echo "$_pk"; return 1 ;;
    esac
}
