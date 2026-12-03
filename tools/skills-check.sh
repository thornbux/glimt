#!/usr/bin/env bash
# Checks that the code names in the local skills still exist. Every span in backticks that is a
# name or a path of names (`file_io::Checked`, `read_for_an_edit`), six characters or longer and
# with `_`, `::` or a capital inside, is looked up as a whole word in src/ and
# tools/release-tests/tests.sh; for a path, its last name is looked up. It prints each name not
# found, with its skill and line, and exits 1 when one is. A name that is no code of Glimt's (a
# tool's name, a lint) is listed in NOT_CODE below with its reason.
#
# The skills are not in git (.claude/ is ignored), so they are read from the main checkout's
# .claude/skills, or from the folder given. It exits 2 when that folder is missing or holds no
# */SKILL.md, so that a wrong folder does not pass with nothing checked.
#
# Usage: tools/skills-check.sh [SKILLS_FOLDER]
set -euo pipefail
cd "$(dirname "$0")/.."
skills=${1:-$(git worktree list --porcelain | sed -n '1s/^worktree //p')/.claude/skills}
if [ ! -d "$skills" ]; then
    echo "no skills folder at $skills" >&2
    exit 2
fi

python3 -I - "$skills" <<'EOF'
import pathlib
import re
import sys

# Names a skill may give that are not Glimt's code, each with its reason.
NOT_CODE = {
    "SendMessage": "a tool of Claude Code",
    "dry_run": "an input of the release workflow",
    "let_underscore_must_use": "a lint of rustc",
    "clippy::fn_params_excessive_bools": "a lint of clippy, not on",
    "clippy::struct_excessive_bools": "a lint of clippy, not on",
}
identifier = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(::[A-Za-z_][A-Za-z0-9_]*)*(\(\))?")
shaped = re.compile(r"_|::|[a-z][A-Z]")

def words_of(text):
    return set(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", text))

words = set()
# The words of each module's file, so that `file_io::name` is looked up in file_io.rs.
module_words = {}
for path in pathlib.Path("src").rglob("*"):
    if path.suffix in (".rs", ".txt"):
        found = words_of(path.read_text(encoding="utf-8"))
        words |= found
        module_words.setdefault(path.stem, set()).update(found)
words |= words_of(pathlib.Path("tools/release-tests/tests.sh").read_text(encoding="utf-8"))

missing = []
skills = sorted(pathlib.Path(sys.argv[1]).glob("*/SKILL.md"))
if not skills:
    print(f"no */SKILL.md in {sys.argv[1]}", file=sys.stderr)
    sys.exit(2)
for skill in skills:
    for number, line in enumerate(skill.read_text(encoding="utf-8").split("\n"), 1):
        for span in line.split("`")[1::2]:
            if not identifier.fullmatch(span) or len(span) < 6 or not shaped.search(span):
                continue
            parts = span.removesuffix("()").split("::")
            name = parts[-1]
            # A path whose first part names a module is looked up in that module's file.
            known = module_words.get(parts[0], words) if len(parts) > 1 else words
            if name not in known and span not in NOT_CODE:
                missing.append(f"{skill.parent.name}:{number}: {span}")
for entry in missing:
    print(entry)
print(f"{len(missing)} names of the skills not found in the code.")
sys.exit(1 if missing else 0)
EOF
