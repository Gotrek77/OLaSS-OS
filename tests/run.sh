#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# Run every tests/*.test.sh; exit 1 if any fails.
cd "$(dirname "$0")" || exit 1
rc=0
for t in ./*.test.sh; do sh "$t" || rc=1; done
[ "$rc" -eq 0 ] && echo "ALL TESTS PASSED" || echo "SOME TESTS FAILED"
exit "$rc"
