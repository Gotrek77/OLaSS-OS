# shellcheck shell=sh
TORAM_MARGIN_KB=524288   # RAM left free after the copy, for the session and FreeRDP's buffers

# SIZE_BYTES AVAIL_KB: true when a copy of SIZE_BYTES still leaves TORAM_MARGIN_KB available
sd_toram_fits() {
    [ -n "$1" ] && [ -n "$2" ] && [ $(( $1 / 1024 + TORAM_MARGIN_KB )) -le "$2" ]
}
