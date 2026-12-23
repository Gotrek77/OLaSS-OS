#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
# The documentation is in English (X.md) and Italian (X.it.md): both files must exist and have
# the same shape: heading levels, tables, code blocks and list items, in the same order. It
# cannot tell whether a translation is right, only that nobody updated one file and forgot the
# other. It also checks that links between the documents lead somewhere.
. "$(dirname "$0")/testlib.sh"
ROOT=$(cd "$(dirname "$0")/.." && pwd)

# One word per element of the document on stdin.
shape() {
    awk '
        /^ *```/ { fence = !fence; if (fence) print "code"; next }
        fence { next }
        /^#+ / { print "h" length($1); next }
        /^\|/ { print "row " gsub(/\|/, "|"); next }
        /^ *([-*]|[0-9]+\.) / { print "item" }'
}

# Links to files in the document $1, without the anchors.
links() { grep -o '](\([^)]*\))' "$1" | sed 's/^](//; s/)$//; s/#.*//' | grep -v '^$\|^[a-z]*:'; }

for en in "$ROOT"/*.md "$ROOT"/docs/*.md "$ROOT"/docs/*/*.md; do
    case $en in *.it.md | */docs/superpowers/* | */pre_context_clear.md | *'*'*) continue ;; esac
    it=${en%.md}.it.md name=${en#"$ROOT"/}
    [ -f "$it" ]; assert_eq 0 $? "$name has an Italian version"
    [ -f "$it" ] || continue
    assert_eq "$(shape < "$en")" "$(shape < "$it")" "$name and its Italian version have the same shape"
done
for it in "$ROOT"/*.it.md "$ROOT"/docs/*.it.md "$ROOT"/docs/*/*.it.md; do
    case $it in *'*'*) continue ;; esac
    [ -f "${it%.it.md}.md" ]; assert_eq 0 $? "${it#"$ROOT"/} has an English version"
done
for doc in "$ROOT"/*.md "$ROOT"/docs/*.md "$ROOT"/docs/*/*.md; do
    case $doc in */docs/superpowers/* | */pre_context_clear.md | *'*'*) continue ;; esac
    for link in $(links "$doc"); do
        [ -e "${doc%/*}/$link" ]; assert_eq 0 $? "${doc#"$ROOT"/}: link to $link"
        # An ignored file is here but would be missing for everybody else.
        git -C "${doc%/*}" check-ignore -q "$link" 2>/dev/null && _t_ko "${doc#"$ROOT"/}: $link is ignored by git"
    done
done
assert_eq "h1 row 3 code" "$(printf '# T\n| a | b |\n```sh\n# not a title\n```\n' | shape | paste -sd' ' -)" "shape ignores what is inside code"
test_done
