#!/usr/bin/env bash
# Checks that each commit which weakens or widens a rule's exceptions says the maintainer
# approved it, with the line "Approved-by: maintainer" in its message (AGENTS.md, *What an agent
# decides, and what it asks*). Such a commit:
# - changes clippy.toml or src/frozen-1.0.txt;
# - takes a line out of src/keys-1.0.txt (a new action adds one there without asking);
# - adds a row to source_rules::ALLOWED_RAW_CALLS: a row whose text was not in the table before,
#   also when another row goes out in the same commit;
# - adds an #[allow(…)] or #[expect(…)] to code outside the tests: one more of an attribute's
#   text in a file than the file had before. A renamed file is compared with its old name. Code
#   moved from one file to another without a rename counts as new in its new file, and needs the
#   line: that is on purpose, not a false positive, as moved code is the place an exception
#   slips in.
# Outside the tests means not inside an item under `#[cfg(test)]`, and not in a file whose
# module, or a module above it, is declared under `#[cfg(test)]` (source_rules.rs,
# test_support.rs), as the mod lines from src/main.rs down say.
# The line marks a choice made on purpose; it locks nothing, as anyone can write it.
#
# It reads the commits from BASE to HEAD, merges left out, and prints each commit that needs the
# line and lacks it, with the reasons, and exits 1 when there is one.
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

def code_only(text):
    """Returns text with every string, character literal and comment blanked to spaces, its
    newlines kept, read in one pass so a literal or comment over several lines is left out too."""
    out, i, n = [], 0, len(text)
    def blank(end):
        out.append("".join(c if c == "\n" else " " for c in text[i:end]))
        return end
    while i < n:
        raw = re.match(r'[bc]?r(#*)"', text[i:i + 300])
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = blank(n if end < 0 else end)
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                depth += {"/*": 1, "*/": -1}.get(text[j:j + 2], 0)
                j += 2 if text[j:j + 2] in ("/*", "*/") else 1
            i = blank(j)
        elif raw and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            end = text.find('"' + raw.group(1), i + raw.end())
            i = blank(n if end < 0 else end + 1 + len(raw.group(1)))
        elif text[i] == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            i = blank(j + 1)
        elif text[i] == "'" and re.match(r"'(?:\\.[^']*|[^'\\])'", text[i:i + 12]):
            i = blank(i + re.match(r"'(?:\\.[^']*|[^'\\])'", text[i:i + 12]).end())
        else:
            out.append(text[i])
            i += 1
    return "".join(out)

def item_ends(code, start):
    """Returns the index of the last line of the item under the `#[cfg(test)]` at start, in the
    lines of code_only: the first line where every bracket opened since has closed and that ends
    in `;`, `}` or `,` (a field, a variant or a match arm). Brackets are
    counted, not indents, as rustfmt splits an attribute or a statement over deeper lines."""
    depth = 0
    for j in range(start + 1, len(code)):
        line = code[j].strip()
        depth += sum({"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(c, 0) for c in line)
        # An attribute's line, `#[…]` or the `)]` that ends one rustfmt split, ends in `]`.
        if depth <= 0 and line.endswith((";", "}", ",")):
            return j
    return len(code) - 1

def production_allows(text):
    """Returns the allow and expect attributes outside `#[cfg(test)]` items, as a multiset."""
    lines = text.split("\n")
    blanked = code_only(text).split("\n")
    kept, i = [], 0
    while i < len(lines):
        if blanked[i].strip() == "#[cfg(test)]":
            i = item_ends(blanked, i) + 1
        else:
            kept.append(lines[i])
            i += 1
    code = "\n".join(kept)
    found = collections.Counter()
    for match in re.finditer(r"#!?\[\s*(allow|expect)\s*\(", code):
        depth, j = 0, match.start() + 1
        while j < len(code):
            depth += {"[": 1, "]": -1}.get(code[j], 0)
            if depth == 0:
                break
            j += 1
        found[collapsed(code[match.start(): j + 1])] += 1
    return found

MOD_LINE = re.compile(r"^(pub(\([^)]*\))?\s+)?mod\s+(\w+)\s*;")
PATH_ATTRIBUTE = re.compile(r'^#\[path\s*=\s*"([^"]+)"\]')

def test_module_files(commit):
    """Returns the .rs files of modules declared under `#[cfg(test)]`, or under such a module,
    found by following the mod lines down from src/main.rs and src/lib.rs."""
    files = set(git("ls-tree", "-r", "--name-only", commit, "--", "src").split())
    found = set()
    todo = [(root, False) for root in ("src/main.rs", "src/lib.rs") if root in files]
    seen = set()
    while todo:
        path, is_test = todo.pop()
        if path in seen:
            continue
        seen.add(path)
        if is_test:
            found.add(path)
        folder = os.path.dirname(path)
        name = os.path.basename(path)
        children = folder if name in ("main.rs", "lib.rs", "mod.rs") else path[:-3]
        attributes = []
        for line in show(commit, path).split("\n"):
            match = MOD_LINE.match(line)
            if match:
                under_test = "#[cfg(test)]" in attributes
                given = next((m.group(1) for m in map(PATH_ATTRIBUTE.match, attributes) if m),
                             None)
                options = ([os.path.normpath(os.path.join(folder, given))] if given else
                           [f"{children}/{match.group(3)}.rs",
                            f"{children}/{match.group(3)}/mod.rs"])
                for child in options:
                    if child in files:
                        todo.append((child, is_test or under_test))
            if line.startswith("#["):
                attributes.append(line.strip())
            elif line.strip() and not line.startswith("//"):
                attributes = []
    return found

def reasons_of(commit):
    """Returns the reasons a commit needs the line, and an empty list when it needs none."""
    parent = f"{commit}^"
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
        before = table_rows(show(parent, "src/support/source_rules.rs"))
        after = table_rows(show(commit, "src/support/source_rules.rs"))
        added = sum((after - before).values())
        if added:
            reasons.append(f"adds {added} row(s) to ALLOWED_RAW_CALLS")
    rust = [p for p in changed if p.startswith("src/") and p.endswith(".rs")]
    added = {}
    for path in rust:
        before = production_allows(show(parent, changed[path]))
        more = production_allows(show(commit, path)) - before
        if more:
            added[path] = more
    # The module tree is read only when an attribute was added, as it reads every file.
    tests_after = test_module_files(commit) if added else set()
    for path, more in added.items():
        if path not in tests_after:
            for attribute, count in more.items():
                reasons.append(f"adds {attribute} to {path}" +
                               (f" ({count} times)" if count > 1 else ""))
    return reasons

def check(base):
    missing = []
    for commit in git("rev-list", "--no-merges", "--reverse", f"{base}..HEAD").split():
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
A_RS = """#[allow(clippy::unwrap_used)] // cannot fail
fn a() {}

#[cfg(test)]
mod tests {
    fn t() {}
}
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
    ("allow swapped", {"src/a.rs": A_RS.replace("unwrap_used", "disallowed_methods")}, False),
    ("allow split by rustfmt", {"src/a.rs": A_RS.replace(
        "fn a() {}", "#[allow(\n    clippy::expect_used, // cannot fail\n)]\nfn b() {}")}, False),
    ("allow in the tests", {"src/a.rs": A_RS.replace(
        "    fn t() {}", "    #[allow(clippy::disallowed_methods)]\n    fn t() {}")}, True),
    ("allow on a test item", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\n#[cfg(test)]\n#[allow(clippy::expect_used)]\nfn helper() {\n"
        "    #[allow(clippy::disallowed_methods)]\n    let x = 1;\n}")}, True),
    ("allow after a statement rustfmt split, on a test item", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\nfn c() {\n    #[cfg(test)]\n    let x = [1]\n        .iter()\n"
        "        .count();\n    #[allow(clippy::unwrap_used)]\n    let y = 2;\n}")}, False),
    ("allow after a test item's attribute rustfmt split", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\n#[cfg(test)]\n#[allow(\n    dead_code,\n)]\nfn h() {}\n\n"
        "#[allow(clippy::disallowed_methods)]\nfn c() {}")}, False),
    ("allow after a test field that is not the last", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\nstruct S {\n    #[cfg(test)]\n    t: u8,\n    "
        "#[allow(clippy::disallowed_methods)]\n    u: u8,\n}")}, False),
    ("allow after a test item with a string over lines", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\n#[cfg(test)]\nconst T: &str = \"{\n(\";\n\n"
        "#[allow(clippy::disallowed_methods)]\nfn c() {}")}, False),
    ("allow after a test item with a raw C string", {"src/a.rs": A_RS.replace(
        "fn a() {}", "fn a() {}\n\n#[cfg(test)]\nconst C: &CStr = cr#\"a\\\"#;\n\n"
        "#[allow(clippy::disallowed_methods)]\nfn c() {}")}, False),
    ("allow in a test module", {"src/support/source_rules.rs":
                                TABLE + "#[allow(clippy::disallowed_methods)]\nfn x() {}\n"}, True),
    ("renamed with its allows", {"src/a.rs": None, "src/renamed.rs": A_RS,
                                 "src/main.rs": "mod renamed;\nmod support;\n"}, True),
    ("clippy.toml", {"clippy.toml": "disallowed-methods = []\n"}, False),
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
        base = commit({"src/main.rs": "mod a;\nmod support;\n",
                "src/support.rs": "#[cfg(test)]\npub(crate) mod source_rules;\n",
                "src/support/source_rules.rs": TABLE, "src/a.rs": A_RS,
                "clippy.toml": "", "src/keys-1.0.txt": "action One\naction Two\n"}, "base")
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
