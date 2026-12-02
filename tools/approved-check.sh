#!/usr/bin/env bash
# Checks that each commit which weakens or widens a rule's exceptions says the maintainer
# approved it, with the line "Approved-by: maintainer" in its message (AGENTS.md, *What an agent
# decides, and what it asks*). Such a commit:
# - changes clippy.toml or src/frozen-1.0.txt;
# - takes a line out of src/keys-1.0.txt (a new action adds one there without asking);
# - adds a row to source_rules::ALLOWED_RAW_CALLS;
# - adds an #[allow(…)] or #[expect(…)] to code outside the tests.
# The line marks a choice made on purpose; it locks nothing, as anyone can write it.
#
# It reads the commits from BASE to HEAD, merges left out, and prints each commit that needs the
# line and lacks it, with the reasons, and exits 1 when there is one.
#
# Usage: tools/approved-check.sh [BASE]   (BASE defaults to the merge base with origin/main)
set -euo pipefail
cd "$(dirname "$0")/.."
base=${1:-$(git merge-base HEAD origin/main)}

python3 -I - "$base" <<'EOF'
import re
import subprocess
import sys

def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout

def show(commit, path):
    try:
        return git("show", f"{commit}:{path}")
    except subprocess.CalledProcessError:
        return ""

def table_rows(text):
    """Counts the rows of ALLOWED_RAW_CALLS: one opening parenthesis at the table's indent."""
    start = text.find("const ALLOWED_RAW_CALLS")
    if start < 0:
        return 0
    end = text.find("\n];", start)
    return len(re.findall(r"^    \(", text[start:end], re.M))

def production_allows(text):
    """Counts the allow and expect attributes before the file's tests."""
    tests = re.search(r"^#\[cfg\(test\)\]\s*\nmod tests", text, re.M)
    code = text[: tests.start()] if tests else text
    return len(re.findall(r"#!?\[\s*(allow|expect)\s*\(", code))

missing = []
for commit in git("rev-list", "--no-merges", "--reverse", f"{sys.argv[1]}..HEAD").split():
    message = git("log", "-1", "--format=%B", commit)
    if re.search(r"^Approved-by: maintainer\s*$", message, re.M):
        continue
    parent = f"{commit}^"
    reasons = []
    changed = git("diff", "--name-only", parent, commit).split()
    for path in ("clippy.toml", "src/frozen-1.0.txt"):
        if path in changed:
            reasons.append(f"changes {path}")
    if "src/keys-1.0.txt" in changed:
        diff = git("diff", "-U0", parent, commit, "--", "src/keys-1.0.txt")
        if re.search(r"^-(?!--)", diff, re.M):
            reasons.append("takes a line out of src/keys-1.0.txt")
    if "src/support/source_rules.rs" in changed:
        before = table_rows(show(parent, "src/support/source_rules.rs"))
        after = table_rows(show(commit, "src/support/source_rules.rs"))
        if after > before:
            reasons.append(f"adds {after - before} row(s) to ALLOWED_RAW_CALLS")
    rust = [p for p in changed if p.startswith("src/") and p.endswith(".rs")]
    before = sum(production_allows(show(parent, p)) for p in rust)
    after = sum(production_allows(show(commit, p)) for p in rust)
    if after > before:
        reasons.append(f"adds {after - before} #[allow] or #[expect] outside the tests")
    if reasons:
        subject = message.split("\n")[0]
        missing.append(f"{commit[:8]} {subject}\n  " + "; ".join(reasons))
for entry in missing:
    print(entry)
if missing:
    print("These commits need the line \"Approved-by: maintainer\", after the maintainer's yes.")
sys.exit(1 if missing else 0)
EOF
