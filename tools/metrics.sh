#!/usr/bin/env bash
# Prints the size of the rules and the code at each TAG (any commit name), one markdown table
# for each, so that a release note shows whether the rules and the code grow faster than the
# features. With two or more tags, each table after the first also compares with the tag before.
#
#   tools/metrics.sh [TAG...]     (no TAG: the last release tag and HEAD)
#
# Each tag is read with `git archive` into a temporary folder, so the checkout is never changed.
# The counts are by line, as the research of AGENTS.md v2 measured them: a line is blank, a
# comment (it starts with `//`, `///` or `//!`) or code. A file's test lines run from its first
# `mod tests {` (and the `#[cfg(test)]` right above it) to its end, and a module that its parent
# declares under `#[cfg(test)]` (source_rules.rs, test_support.rs) is test code as a whole.
# Everything else in src/*.rs is production.
set -euo pipefail

repo=$(git rev-parse --show-toplevel)
if [ $# -eq 0 ]; then
    set -- "$(git -C "$repo" describe --tags --abbrev=0 --match "v*")" HEAD
fi
rules_files='^(.*/)?AGENTS\.md$|^docs/(CODE_STYLE|ARCHITECTURE|FROZEN|RELEASING)\.md$|^docs/adr/[^/]*\.md$'
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for tag in "$@"; do
    git -C "$repo" rev-parse --verify --quiet "$tag^{commit}" >/dev/null ||
        { echo "metrics.sh: no such commit: $tag" >&2; exit 1; }
    mkdir -p "$work/$tag"
    # The rules are every AGENTS.md and the rules documents in docs/, whichever the tag has, so
    # that rules moved out of AGENTS.md are still counted.
    git -C "$repo" ls-tree -r --name-only "$tag" |
        grep -E "$rules_files" >"$work/$tag/.rules" || true
    git -C "$repo" archive "$tag" src $(cat "$work/$tag/.rules") | tar -x -C "$work/$tag"
done

python3 -I - "$repo" "$work" "$@" <<'PYTHON'
import os, re, subprocess, sys

repo, work, tags = sys.argv[1], sys.argv[2], sys.argv[3:]
TESTS_START = re.compile(r'\s*mod tests\s*\{')
FUNCTION = re.compile(r'^(\s*)(pub(\([^)]*\))?\s+)?(const\s+)?(async\s+)?(unsafe\s+)?fn\s+\w+')
TEST_MODULE = re.compile(r'\s*(pub(\([^)]*\))?\s+)?mod\s+(\w+)\s*;')


def read_lines(path):
    with open(path, errors='replace') as f:
        return f.read().splitlines()


def rust_files(root):
    """Returns {path relative to the tag's root: lines} of every .rs file under src."""
    files = {}
    for folder, _, names in os.walk(os.path.join(root, 'src')):
        for name in names:
            if name.endswith('.rs'):
                path = os.path.join(folder, name)
                files[os.path.relpath(path, root)] = read_lines(path)
    return files


def whole_test_modules(files):
    """Returns the files of the modules declared right under a `#[cfg(test)]` line."""
    found = set()
    for path, lines in files.items():
        parent = path[:-3] if not path.endswith(('main.rs', 'mod.rs')) else os.path.dirname(path)
        for above, line in zip(lines, lines[1:]):
            match = TEST_MODULE.match(line)
            if above.strip() == '#[cfg(test)]' and match:
                found.add(os.path.join(parent, match.group(3) + '.rs'))
    return found


def production_end(path, lines, test_modules):
    """Returns the number of production lines at the top of a file, before its tests."""
    if path in test_modules:
        return 0
    start = next((i for i, l in enumerate(lines) if TESTS_START.match(l)), len(lines))
    if 0 < start < len(lines) and lines[start - 1].strip() == '#[cfg(test)]':
        start -= 1
    return start


def function_lengths(lines, end):
    """Returns the length of each fn in lines[:end], from its `fn` line to the `}` at its indent."""
    lengths = []
    for i in range(end):
        match = FUNCTION.match(lines[i])
        if not match or lines[i].rstrip().endswith(';'):
            continue
        indent, j = match.group(1), i
        while j < len(lines) and not (lines[j] == indent + '}' or
                                      (j == i and lines[j].rstrip().endswith('}'))):
            j += 1
        lengths.append(j - i + 1)
    return lengths


def measure(tag):
    root = os.path.join(work, tag)
    files = rust_files(root)
    test_modules = whole_test_modules(files)
    ends = {p: production_end(p, l, test_modules) for p, l in files.items()}
    agents = read_lines(os.path.join(root, 'AGENTS.md'))
    with open(os.path.join(root, 'AGENTS.md'), errors='replace') as f:
        agents_words = len(f.read().split())
    rules_lines = rules_words = 0
    for name in read_lines(os.path.join(root, '.rules')):
        with open(os.path.join(root, name), errors='replace') as f:
            text = f.read()
        rules_lines += len(text.splitlines())
        rules_words += len(text.split())
    rules = files.get('src/support/source_rules.rs', [])
    table = None
    raw_call_rows = 0
    for line in rules:
        if line.startswith('const ALLOWED_RAW_CALLS'):
            table, raw_call_rows = True, 0
        elif table and line.startswith('];'):
            break
        elif table and line.startswith('    ('):
            raw_call_rows += 1
    comment = code = 0
    lengths = []
    for path, lines in files.items():
        for line in lines[:ends[path]]:
            text = line.strip()
            if text.startswith('//'):
                comment += 1
            elif text:
                code += 1
        lengths += function_lengths(lines, ends[path])
    production = sum(ends.values())
    total = sum(len(l) for l in files.values())
    return {
        'ends': ends,
        'production': production,
        'tests': total - production,
        'rows': [
            # `wc -l` and `wc -w` of every AGENTS.md and of docs/CODE_STYLE.md, ARCHITECTURE.md,
            # FROZEN.md, RELEASING.md and docs/adr/*.md together, of those the tag has.
            ('Rules lines (every AGENTS.md and the rules in docs/)', rules_lines),
            ('Rules words (every AGENTS.md and the rules in docs/)', rules_words),
            # `wc -l` and `wc -w` of the root AGENTS.md alone.
            ('AGENTS.md lines', len(agents)),
            ('AGENTS.md words', agents_words),
            # Every line of the file, and every line that is `#[test]` after its indent.
            ('source_rules.rs lines', len(rules) if rules else 'n/a'),
            ('source_rules.rs `#[test]`', sum(1 for l in rules if l.strip() == '#[test]')),
            # The lines that start with `    (` between `const ALLOWED_RAW_CALLS` and `];`: one
            # for each row, also when rustfmt splits it over lines.
            ('ALLOWED_RAW_CALLS rows', raw_call_rows if table else 'n/a'),
            # Each `#[allow(clippy::disallowed_methods` in src, tests included.
            ('`#[allow(clippy::disallowed_methods)]` in src',
             sum('\n'.join(l).count('#[allow(clippy::disallowed_methods') for l in files.values())),
            # Comment lines of the production lines that are not blank.
            ('Comment share of non-blank production lines',
             ('%.1f%% ({:,} of {:,})' % (100 * comment / (comment + code)))
             .format(comment, comment + code)),
            # A production fn's lines from its `fn` line to its closing `}`, without the doc
            # comment and attributes above it.
            ('Production functions of 100-120 lines', sum(1 for n in lengths if 100 <= n <= 120)),
            ('Production functions of exactly 120 lines', sum(1 for n in lengths if n == 120)),
            ('Production functions over 120 lines', sum(1 for n in lengths if n > 120)),
            # Lines of each .rs file, tests included, and its production lines alone.
            ('Files over 5,000 lines', sum(1 for l in files.values() if len(l) > 5000)),
            ('Files over 3,000 production lines', sum(1 for e in ends.values() if e > 3000)),
            ('Production lines / test lines in src', '{:,} / {:,}'.format(production, total - production)),
        ],
    }


def changed_lines(old_tag, new_tag, old, new):
    """Returns the lines added and removed between two tags, each as (production, test)."""
    diff = subprocess.run(
        ['git', '-C', repo, 'diff', '--no-renames', '--no-color', '--no-ext-diff', '-U0',
         old_tag, new_tag, '--', 'src/*.rs'],
        check=True, capture_output=True, text=True, errors='replace').stdout
    added, removed = [0, 0], [0, 0]
    path = None
    for line in diff.split('\n'):
        if line.startswith('diff --git '):
            path = line.split(' b/', 1)[1]
        elif line.startswith('@@'):
            match = re.match(r'@@ -(\d+)(?:,\d+)? \+(\d+)', line)
            old_line, new_line = int(match.group(1)), int(match.group(2))
        elif line.startswith(('---', '+++')):
            continue
        elif line.startswith('-'):
            removed[old_line > old['ends'].get(path, 0)] += 1
            old_line += 1
        elif line.startswith('+'):
            added[new_line > new['ends'].get(path, 0)] += 1
            new_line += 1
    return added, removed


def ratio(a, b):
    return '%.2f' % (a / b) if b else 'n/a'


measured = {tag: measure(tag) for tag in tags}
for i, tag in enumerate(tags):
    m = measured[tag]
    rows = list(m['rows'])
    if i > 0:
        before_tag = tags[i - 1]
        before = measured[before_tag]
        added, removed = changed_lines(before_tag, tag, before, m)
        net_production = m['production'] - before['production']
        net_tests = m['tests'] - before['tests']
        rows += [
            # `git diff --no-renames -U0 -- 'src/*.rs'`, each line placed as production or test
            # by where it stands in the old file (removed) or the new one (added).
            ('Production lines added / removed since ' + before_tag,
             '+{:,} / -{:,}'.format(added[0], removed[0])),
            ('Test lines added / removed since ' + before_tag, '+{:,} / -{:,}'.format(added[1], removed[1])),
            # Production lines removed per production line added.
            ('Deletion ratio since ' + before_tag, ratio(removed[0], added[0])),
            # Test lines added per production line added, gross from the diff, and net from the
            # totals (the research's 0.89 for v0.110.0 to v0.114.0 was the net one).
            ('Test lines per production line added (gross) since ' + before_tag,
             ratio(added[1], added[0])),
            ('Test lines per production line added (net) since ' + before_tag,
             '{} ({:+,} / {:+,})'.format(ratio(net_tests, net_production), net_tests, net_production)),
        ]
    print('### %s\n\n| Measure | Value |\n|---|---|' % tag)
    for name, value in rows:
        print('| %s | %s |' % (name, '{:,}'.format(value) if isinstance(value, int) else value))
    print()
PYTHON
