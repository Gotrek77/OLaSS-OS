#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Slow (~1 min): boots the Alpine ISO in QEMU. Run by hand: sh tests/builder.vmtest.sh
set -eu
ROOT_DIR=$(cd "$(dirname "$0")/.." && pwd)
. "$ROOT_DIR/lib.sh"
fetch_iso
mkdir -p "$BUILD_DIR"
rm -f "$BUILD_DIR/hello.img"
builder_run "$ROOT_DIR/stick/jobs/hello.job" "$BUILD_DIR/hello.img" 16M
head -c 17 "$BUILD_DIR/hello.img" | grep -q "SD_HELLO jq-" && echo "builder OK" || { echo "builder FAILED"; exit 1; }
