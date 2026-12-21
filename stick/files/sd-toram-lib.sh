# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# shellcheck shell=sh
# The logic of sd-toram, kept apart so that tests can source it.

# RAM that must still be free after the copy, for the session and FreeRDP's
# buffers. A machine left short of memory by the copy would be a bad trade
# for a free USB port.
TORAM_MARGIN_KB=524288

# sd_toram_fits SIZE_BYTES AVAIL_KB: true if a copy of SIZE_BYTES leaves at
# least TORAM_MARGIN_KB available. Unknown values mean no.
sd_toram_fits() {
    [ -n "$1" ] && [ -n "$2" ] && [ $(( $1 / 1024 + TORAM_MARGIN_KB )) -le "$2" ]
}

# sd_toram_clear_when_gone NOTE SYSDIR [POLL_S]: wait until SYSDIR, the
# stick's block device under /sys/class/block, disappears (the stick was
# pulled out), then delete NOTE.
#
# Why bother: sd-status shows the note for as long as the file exists, so
# it is back on screen every time FreeRDP's window goes away (a host lock, a
# network blip), and sd-notice pops it up again if greetd ever restarts the
# kiosk session. Once the stick is gone, "you can remove the stick" is not
# news any more, it is noise.
sd_toram_clear_when_gone() {
    while [ -e "$2" ]; do sleep "${3:-2}"; done
    rm -f "$1"
}
