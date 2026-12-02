#!/usr/bin/env bash
# Checks that a rewrite of the rules lost no name: every identifier in backticks and every
# `source_rules::` name of AGENTS.md at REV_OLD appears in at least one of the rules' files at
# REV_NEW (AGENTS.md, a nested AGENTS.md under src/, and the Markdown files under docs/).
# It prints each name that is missing, with its line in the old AGENTS.md, and exits 1 when
# one is. It reads both revisions from git and never changes the checkout.
#
# Usage: tools/agents-trace.sh REV_OLD REV_NEW
set -euo pipefail
if [ $# -ne 2 ]; then
    echo "usage: $0 REV_OLD REV_NEW" >&2
    exit 2
fi
cd "$(dirname "$0")/.."
old_rev=$1
new_rev=$2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

git show "$old_rev:AGENTS.md" >"$work/old.md"
git ls-tree -r --name-only "$new_rev" |
    grep -E '^(AGENTS\.md|src/.*/AGENTS\.md|docs/.*\.md)$' >"$work/files"
while read -r file; do
    git show "$new_rev:$file" >>"$work/new.md"
    printf '\n' >>"$work/new.md"
done <"$work/files"

python3 -I - "$work/old.md" "$work/new.md" <<'EOF'
import re
import sys

old = open(sys.argv[1], encoding="utf-8").read().split("\n")
new = open(sys.argv[2], encoding="utf-8").read()
identifier = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*(\(\))?")
missing = []
seen = set()
for number, line in enumerate(old, 1):
    # A span in backticks that is a name or a path of names, such as `file_io::Checked`.
    names = [s for s in line.split("`")[1::2] if identifier.fullmatch(s)]
    # A source_rules name inside a longer span or in plain text.
    names += re.findall(r"source_rules::[A-Za-z_][A-Za-z0-9_]*", line)
    for name in names:
        name = name.removesuffix("()")
        if name in seen:
            continue
        seen.add(name)
        if name not in new:
            missing.append(f"AGENTS.md:{number}: {name}")
print("\n".join(missing) if missing else "Every name of the old AGENTS.md is in the new files.")
print(f"{len(seen)} names checked, {len(missing)} missing.")
sys.exit(1 if missing else 0)
EOF
