#!/usr/bin/env bash
# Checks that each commit which weakens or widens a rule's exceptions says the maintainer
# approved it, with the line "Approved-by: maintainer" in its message (AGENTS.md, *What an agent
# decides, and what it asks*). Such a commit:
# - changes clippy.toml or src/frozen-1.0.txt;
# - takes a line out of src/keys-1.0.txt (a new action adds one there without asking);
# - adds a row to source_rules::ALLOWED_RAW_CALLS: a row whose text was not in the table before,
#   also when another row goes out in the same commit.
# It reads no Rust: a new #[allow(clippy::disallowed_methods)] needs its ALLOWED_RAW_CALLS row
# (source_rules::raw_call_allows_not_listed), and another new #[allow] is asked for all the same,
# as AGENTS.md says, but not checked here (reading Rust in a script cost 0.116 three audit rounds).
# The line marks a choice made on purpose; it locks nothing, as anyone can write it.
#
# It reads the commits from BASE to HEAD, and prints each commit that needs the line and lacks it,
# with the reasons, and exits 1 when there is one. Of a merge it reads what the merge itself
# changed: how its files differ from those git's own merge of the two parents gives.
#
# Usage: tools/approved-check.sh [BASE]   (BASE defaults to the merge base with origin/main)
#        tools/approved-check.sh --self-test   (checks the verdicts on a throw-away repository)
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = --self-test ]; then
    base=--self-test
else
    base=${1:-$(git merge-base HEAD origin/main)}
fi

python3 -I - "$base" <<'EOF'
import collections
import os
import re
import subprocess
import sys
import tempfile

REPO = None
# The self-test's git reads none of the user's settings, hooks or signing.
ISOLATED = []
ENVIRONMENT = None

def git(*args):
    return subprocess.run(["git", *ISOLATED, *args], cwd=REPO, env=ENVIRONMENT, check=True,
                          capture_output=True, text=True).stdout

def show(commit, path):
    try:
        return git("show", f"{commit}:{path}")
    except subprocess.CalledProcessError:
        return ""

def collapsed(text):
    return " ".join(text.split())

def table_rows(text):
    """Returns the rows of ALLOWED_RAW_CALLS as a multiset of their texts."""
    rows = collections.Counter()
    start = text.find("const ALLOWED_RAW_CALLS")
    if start < 0:
        return rows
    lines = text[start:text.find("\n];", start)].split("\n")
    row = None
    for line in lines[1:]:
        if line.startswith("    ("):
            row = []
        if row is not None:
            row.append(line)
            if line.rstrip().endswith("),") and (line.startswith("    )") or len(row) == 1):
                rows[collapsed("\n".join(row))] += 1
                row = None
    return rows

def before(commit, parents):
    """Returns what a commit is compared with: its parent, or for a merge the tree that git's own
    merge of its two parents gives, with the conflicts marked in the files."""
    if len(parents) == 1:
        return parents[0]
    # Exits 1 on a conflict, and prints the tree first all the same.
    merged = subprocess.run(["git", *ISOLATED, "merge-tree", "--write-tree", *parents], cwd=REPO,
                            env=ENVIRONMENT, capture_output=True, text=True)
    if merged.returncode not in (0, 1):
        raise SystemExit(f"{commit}: git merge-tree failed: {merged.stderr}")
    return merged.stdout.split("\n")[0]

def reasons_of(commit):
    """Returns the reasons a commit needs the line, and an empty list when it needs none."""
    parents = git("log", "-1", "--format=%P", commit).split()
    if len(parents) > 2:
        return ["merges more than two branches at once, which this check cannot read"]
    parent = before(commit, parents)
    reasons = []
    changed = {}
    for line in git("diff", "-M", "--name-status", parent, commit).splitlines():
        fields = line.split("\t")
        changed[fields[-1]] = fields[1] if fields[0].startswith("R") else fields[-1]
    for path in ("clippy.toml", "src/frozen-1.0.txt"):
        if path in changed or path in changed.values():
            reasons.append(f"changes {path}")
    if "src/keys-1.0.txt" in changed:
        diff = git("diff", "-U0", parent, commit, "--", "src/keys-1.0.txt")
        if re.search(r"^-(?!--)", diff, re.M):
            reasons.append("takes a line out of src/keys-1.0.txt")
    if "src/support/source_rules.rs" in changed:
        old = table_rows(show(parent, "src/support/source_rules.rs"))
        new = table_rows(show(commit, "src/support/source_rules.rs"))
        added = sum((new - old).values())
        if added:
            reasons.append(f"adds {added} row(s) to ALLOWED_RAW_CALLS")
    return reasons

def check(base):
    missing = []
    for commit in git("rev-list", "--reverse", f"{base}..HEAD").split():
        message = git("log", "-1", "--format=%B", commit)
        if re.search(r"^Approved-by: maintainer\s*$", message, re.M):
            continue
        reasons = reasons_of(commit)
        if reasons:
            subject = message.split("\n")[0]
            missing.append(f"{commit[:8]} {subject}\n  " + "; ".join(reasons))
    return missing

TABLE = """const ALLOWED_RAW_CALLS: &[(&str, &str, &str)] = &[
    ("a.rs", "one", "the first reason"),
    (
        "b.rs",
        "two",
        "the second reason",
    ),
];
"""
# Each case: its name, which is also its commit message, the files it writes (None removes one),
# and whether the check passes the commit (False: it needs the line and lacks it).
CASES = [
    ("row added", {"src/support/source_rules.rs":
                   TABLE.replace("];", '    ("c.rs", "three", "a third reason"),\n];')}, False),
    ("row swapped", {"src/support/source_rules.rs":
                     TABLE.replace('"a.rs", "one"', '"c.rs", "three"')}, False),
    ("row removed", {"src/support/source_rules.rs":
                     TABLE.replace('    ("a.rs", "one", "the first reason"),\n', "")}, True),
    ("clippy.toml", {"clippy.toml": "disallowed-methods = []\n"}, False),
    ("frozen names", {"src/frozen-1.0.txt": "option --one\noption --two\n"}, False),
    ("keys line removed and added", {"src/keys-1.0.txt": "action One\naction Three\n"}, False),
    ("keys line added", {"src/keys-1.0.txt": "action One\naction Two\naction Three\n"}, True),
]

def self_test():
    global REPO, ISOLATED, ENVIRONMENT
    failed = []
    ISOLATED = ["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false",
                "-c", "user.name=self-test", "-c", "user.email=self-test@invalid"]
    # A git hook that runs this sets GIT_DIR and the like, which would point the test's git
    # at the user's repository.
    ENVIRONMENT = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    ENVIRONMENT.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
    # The folder goes when the test ends, also when it fails.
    with tempfile.TemporaryDirectory() as folder:
        REPO = folder
        def commit(files, message):
            for path, text in files.items():
                full = os.path.join(folder, path)
                if text is None:
                    os.remove(full)
                    continue
                os.makedirs(os.path.dirname(full), exist_ok=True)
                with open(full, "w") as f:
                    f.write(text)
            git("add", "-A")
            git("commit", "-q", "-m", message)
            return git("rev-parse", "HEAD").strip()
        git("init", "-q")
        base = commit({"src/support/source_rules.rs": TABLE, "clippy.toml": "",
                       "src/frozen-1.0.txt": "option --one\n",
                       "src/keys-1.0.txt": "action One\naction Two\n"}, "base")
        cases = CASES + [("approved", {"clippy.toml": "msrv = \"1.80\"\n"}, True)]
        # Each case is a commit of its own on the base, so that no case sees another's change.
        for name, files, passes in cases:
            git("checkout", "-q", "--detach", base)
            message = name + ("\n\nApproved-by: maintainer" if name == "approved" else "")
            commit(files, message)
            passed = not check(base)
            if passed != passes:
                failed.append(f"{name}: {'passed' if passed else 'needs the line'}, "
                              f"expected {'pass' if passes else 'needs the line'}")
        # A merge of two approved changes needs no line, also when both changed clippy.toml. One
        # that changes clippy.toml itself does.
        top, middle = "a = 1\n\n\n\n\n\n\n\n", "b = 1\n"
        git("checkout", "-q", "--detach", base)
        start = commit({"clippy.toml": top + middle}, "start\n\nApproved-by: maintainer")
        one = commit({"clippy.toml": "a = 2" + top[5:] + middle}, "one\n\nApproved-by: maintainer")
        git("checkout", "-q", "--detach", start)
        commit({"clippy.toml": top + "b = 2\n"}, "two\n\nApproved-by: maintainer")
        git("merge", "-q", "--no-ff", "-m", "merge", one)
        clean = not check(base)
        with open(os.path.join(folder, "clippy.toml"), "w") as f:
            f.write("")
        git("commit", "-q", "-a", "--amend", "-m", "merge that empties clippy.toml")
        for name, right in [("clean merge", clean), ("merge with a change", bool(check(base)))]:
            cases.append(name)
            if not right:
                failed.append(f"{name}: the wrong verdict")
    for entry in failed:
        print(entry)
    print(f"approved-check self-test: {len(cases) - len(failed)} of {len(cases)} verdicts right.")
    return 1 if failed else 0

if sys.argv[1] == "--self-test":
    sys.exit(self_test())
missing = check(sys.argv[1])
for entry in missing:
    print(entry)
if missing:
    print("These commits need the line \"Approved-by: maintainer\", after the maintainer's yes.")
sys.exit(1 if missing else 0)
EOF
