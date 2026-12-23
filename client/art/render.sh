#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Render status.svg to the two pictures in the repository: the client's status screen and the
# background of the BIOS boot menu (640x480, the picture in the upper part, the entries below).
# Needs rsvg-convert and ImageMagick.
set -eu
cd "$(dirname "$0")"
rsvg-convert -w 1920 status.svg | magick - -alpha off -strip -define png:color-type=2 status.png
rsvg-convert -w 640 status.svg |
    magick - -alpha off -crop 640x390+0+10 +repage -background '#1d0a24' -gravity north -extent 640x480 \
        -strip -define png:color-type=2 ../../stick/art/boot-menu.png
