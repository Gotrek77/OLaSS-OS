# shellcheck shell=sh
TORAM_MARGIN_KB=524288   # RAM left free after the copy, for the session and FreeRDP's buffers

# SIZE_BYTES AVAIL_KB: true when a copy of SIZE_BYTES still leaves TORAM_MARGIN_KB available
sd_toram_fits() {
    [ -n "$1" ] && [ -n "$2" ] && [ $(( $1 / 1024 + TORAM_MARGIN_KB )) -le "$2" ]
}

# NOTE SYSDIR [POLL_S]: wait until SYSDIR (the stick's block device under /sys/class/block) is gone, i.e. the
# stick was pulled out, then delete NOTE. sd-status keeps showing NOTE and sd-notice pops it up again whenever
# the kiosk session restarts: once the stick is gone, "you can remove the stick" is stale.
sd_toram_clear_when_gone() {
    while [ -e "$2" ]; do sleep "${3:-2}"; done
    rm -f "$1"
}
