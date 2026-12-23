# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# shellcheck shell=sh
# The logic of sd-identity, kept apart so that tests can source it.

# sd_machine_key [SYS]: print a name for this very laptop, the same at every
# boot: a hash of the firmware's UUID, or, when the firmware has none (all
# zeros or all Fs), of the lowest MAC address of a real network card. It
# only names a file on the stick, it is not a secret.
sd_machine_key() {
    _sys=${1:-/sys}
    _id=$(tr -d ' \n-' < "$_sys/class/dmi/id/product_uuid" 2>/dev/null | tr a-f A-F)
    case $_id in *[!0F]*) ;; *) _id="" ;; esac
    if [ -z "$_id" ]; then
        _id=$(for _n in "$_sys"/class/net/*; do
            [ -e "$_n/device" ] && cat "$_n/address"
        done 2>/dev/null | sort | head -n 1)
    fi
    [ -n "$_id" ] || _id=unknown
    printf %s "$_id" | sha256sum | cut -c 1-16
}

# sd_put SRC DIR NAME: replace DIR/NAME with a copy of SRC in one step, so
# that pulling the stick out halfway leaves the old file.
sd_put() {
    mkdir -p "$2" && cp "$1" "$2/$3.new" && sync && mv "$2/$3.new" "$2/$3" && sync
}
