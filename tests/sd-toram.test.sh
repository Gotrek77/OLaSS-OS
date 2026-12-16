#!/bin/sh
. "$(dirname "$0")/testlib.sh"
. "$(dirname "$0")/../stick/files/sd-toram-lib.sh"
MB=1048576
# 317 MB modloop (Alpine 3.25) on a 4 GB laptop: fits
assert_status 0 "fits with plenty of RAM" -- sd_toram_fits $((317 * MB)) 3000000
# copy + 512 MB margin: exact limit fits, one kB less does not
assert_status 0 "fits at the exact limit" -- sd_toram_fits $((317 * MB)) $((317 * 1024 + 524288))
assert_status 1 "refused one kB under the limit" -- sd_toram_fits $((317 * MB)) $((317 * 1024 + 524287))
assert_status 1 "refused on 512 MB machine" -- sd_toram_fits $((317 * MB)) 450000
assert_status 1 "refused when size unknown" -- sd_toram_fits "" 3000000
assert_status 1 "refused when RAM unknown" -- sd_toram_fits $((317 * MB)) ""
test_done
