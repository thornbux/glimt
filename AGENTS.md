# AGENTS.md

Guidelines for coding agents (and people) adding code to Glimt, a fast, lightweight image viewer
for Linux in Rust/egui, inspired by Geeqie. Read this before changing anything.

The rules live in these files, and each is read before the work it covers:

| File | What it holds | Read before |
|---|---|---|
| [src/files/AGENTS.md](src/files/AGENTS.md) | The disk and its proofs: the one function for each change on disk and each program started, untrusted input, a file operation, the tests of the disk | any change that touches the disk or starts a program, in any folder |
| [docs/CODE_STYLE.md](docs/CODE_STYLE.md) | How the code reads: order in a file, names, comments, functions, errors and panics, lints and raw calls, fixing the root of a class, tests | writing or reviewing code |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | The code layout (a row for each file), and what holds across the parts: threads, state, the file list, text for the user, notices, XMP | adding a module, a part's state, a thread, a view of the list, a text or a notice |
| [docs/FROZEN.md](docs/FROZEN.md) | What is frozen in 1.x and the tests that hold it, the `--remote` answers, renames through tables of old names | changing a setting, an option, a command, a file Glimt owns or a name in `src/frozen-1.0.txt` |
| [docs/RELEASING.md](docs/RELEASING.md) | The release rules, what must be fixed and when, hardening, the limits decided ([docs/adr/](docs/adr/)), and the steps of a release | an audit, a ranking of findings, or a release |

## The rules that are never broken

1. A user's file or its metadata is never lost, changed or written over wrongly, and a failed
   write is told to the user (docs/RELEASING.md, *What must be fixed, and when*;
   docs/CODE_STYLE.md, *Errors, panics and `unsafe`*).
2. An action acts on exactly the files the user picked, never on the shown image in their
   place (*How to add things*, "An action").
3. Every file, folder name, sidecar and socket message is untrusted input (src/files/AGENTS.md,
   "Touching the disk").
4. What is frozen is added to, never taken away or changed in meaning (*Frozen in 1.x*).
5. Every commit passes every check in *Before every commit* on its own, in both builds, the
   translations' tests among them (every new UI text in all fourteen languages, *Language*).
6. A check is never weakened to make it pass (*What an agent decides, and what it asks*).
7. Nothing heavy runs on the UI thread (*Goals that decide every change*).
8. The disk is touched and a program is started only through the one function for each
   (src/files/AGENTS.md: read it before any change that touches the disk or starts a program).
9. A fix lands with a check that fails without it, in the same commit (*Tests*).
10. A release is audited before its tag, until a round finds nothing (docs/RELEASING.md,
    *The rules a release follows*).
11. A branch may be pushed for CI at any time. `main`, a tag, a version bump and the website
    change only when the maintainer asks, or under the standing authorization in
    docs/RELEASING.md (*The rules a release follows*).
12. A check that was not run is reported as not run, never as passed (*What an agent
    decides, and what it asks*).

## Goals that decide every change

- **Fast and snappy, always.** Nothing heavy on the UI thread: decoding, folder listing, file
  operations, mounting and external programs run in background threads and report back over
  `mpsc` channels, with a repaint request. Show the busy pointer while they run (the `busy`
  count, or a `threads::Working` held for the work) when the user started the work and waits
  for it. A look-up that nobody waits for, such as the folder's size in the status bar or the
  list of printers, shows no busy pointer, so the pointer is not busy while the user can go
  on. How each thread says which, and what keeps the window's thread off the disk, is
  in docs/ARCHITECTURE.md, *Threads and the window*.
- **As fast with 500,000 files in a folder as with 10.** No O(n) work per frame, no system call
  per file in the list (use `DirEntry::file_type`), draw lists with `show_rows`, compare file
  names as bytes, and sort by a key that looks at the disk with `sort_by_cached_key`, once for
  each file (`source_rules::sort_keys_that_reach_the_disk_are_worked_out_once`). Test large
  folders with hard links to one image, for example
  `mkdir big && for i in $(seq 500000); do ln a.jpg big/$i.jpg; done` on tmpfs.
- **Little memory.** Decode to screen size; full resolution only when zoomed. Preloading has a
  fixed budget (N images on each side). Measure RssAnon before and after changes that touch
  decoding or caches.
- **The limits a release is held to.** The rule is 1.5 times the last release, and 1.5 times a
  fixed reference, Glimt 0.110.0 (`reference` in `tools/release-tests/run.sh`), so that
  slowdowns that each stay within 1.5 times the release before cannot add up past it: the
  release tests fail when, in a folder of 500,000 files, the first image takes more than 1.5
  times the last release's time or the reference's, or RssAnon is more than 1.5 times the last
  release's or the reference's, or when sorting 3,000 JPEGs by EXIF date takes more than 1.5
  times the last release's time or the reference's. Each is the best of two runs of each
  version, with a slack of 100 ms or 20 MB (`within` in `tests.sh`; docs/RELEASING.md says how),
  and every version runs on the same machine in the same run. They also fail when the median
  frame takes more than 10 ms of the window thread's processor time with all 500,000 files
  selected. The maintainer sets these numbers, and an agent does not change them. The other
  timings and memory figures in the release tests (`note` lines) are only printed, to compare:
  they stop nothing.
- **Simplest thing that works.** No dependency, abstraction, config option or file before it is
  needed. Prefer the standard library, then crates already in `Cargo.toml`, then a few lines of
  code. Heavy formats go through external programs (ffmpeg) rather than linking codecs.

## Behaviour

- Shortcuts and behaviour follow **Geeqie's defaults** (see its keyboard reference). Every
  deliberate deviation goes in the `DIFFERENCES` table in `src/ui/help.rs`, which the Help Manual
  (F1) shows. Remove a row when Glimt starts behaving like Geeqie. The keys are Geeqie's up to
  3.1: where Geeqie 3.2 changed a default key, Glimt keeps its own, and `DIFFERENCES` says so.
- New user-visible features are described in `src/ui/help.rs` (manual, shortcuts, keyboard map)
  and, where relevant, on the website (the `glimt-web` repository, glimt.pario.no). `README.md`
  keeps only what the website does not have: building from source, the optional features'
  table, the runtime dependencies and restoring a backup.

## Frozen in 1.x

What users' settings files, scripts and own files depend on is frozen from 1.0, through all of
1.x, and stays as it is until a 2.0: the command-line options, the `--remote` commands with
their answers and exit codes, the settings file's keys and values, the files Glimt owns, and
the desktop file formats of tools and added formats. Add to them; never take one away or change
what it means. A list of choices grows at its end only (`config::NAMED`). A setting that goes
out of use is still read, and ignored.

What is frozen, the tests that hold it, the answers of `--remote` and how a frozen name is
renamed through a table of old names are in [docs/FROZEN.md](docs/FROZEN.md). Before 1.0 a
frozen name may still be taken away, but only when the maintainer asks; an agent asks first.

## Language

English for everything in the repository: UI text, identifiers, comments, commit messages and
documentation.

The interface ships in fifteen languages: English and the translations in `po/*.po` (Czech,
Danish, German, Spanish, Finnish, French, Icelandic, Italian, Dutch, Norwegian bokmål and
nynorsk, Polish, Brazilian Portuguese and Swedish), listed in `lang::LANGUAGES`. **Every new UI
text, `tr("…")` or `tf!("…")`, is translated into each of the fourteen `po/*.po` files in the
same commit**:
`po/no_nb.po` first, then the others.

- `lang::tests::every_language_has_every_text` fails while a language lacks a text of
  `no_nb.po`, and `translations_keep_placeholders` while a translation drops a `{name}`. A
  `tf!` whose text has a `{name}` it is not given, or that is given a name its text lacks,
  does not compile.
- Keep the key names as the menus show them (Ctrl, Shift, Enter, Esc, Delete), and the
  `%field%` template names unchanged.
- Use only the double quotation marks (`«»`, `“”`, `„`, `”`), one style of quotes in every
  language. The single ones (`‘`, `‚`, `‹`, `›`) are left out by choice, as Inter has them;
  the corner brackets (`「」`) also because Inter lacks them.
- A noun counted with `count` has the forms that its language's `plural_form` picks from: two
  in most languages, three in Polish and Czech (one, few, many).

`po/glimt.pot` is the template for a new language: no_nb.po with every translation empty,
written by `python3 tools/pot.py` (see *Before every commit*).
`lang::tests::the_template_has_every_text` fails while it lacks a text of no_nb.po. A new
language is added with its `.po` file, a line in `lang::LANGUAGES` and, unless its plural
rule is "one and many", its rule in `plural_form` and in the table of
`plural_form_follows_each_po_header`, which fails while a `.po`'s Plural-Forms header is not
there or `plural_form` picks other forms than it says.

The translations are written by the agent that adds the text, in all fourteen languages. Only
Norwegian bokmål (`po/no_nb.po`) is read by a native reader, the maintainer. So a new or
changed text is written in all fourteen languages as before, but its entry is marked
`#, fuzzy` (on the line before its `msgid`) in every language except `no_nb.po`, until a native
reader has read it. Glimt shows a fuzzy translation like any other (`lang::parse`), and
`lang::tests::only_norwegian_bokmal_is_read_by_a_native_reader` fails on an entry of another
language without the mark, and on one of `no_nb.po` with it. The tests check only that each text
is there and keeps its placeholders, not that it reads well. The maintainer decides who reads
which other language. An agent changes another text's translation only when it is wrong, and
says so in the commit message.

## How to add things

- **An action:** add a variant to `Action`, `action Name` at the end of `src/keys-1.0.txt`,
  its menu label in `Action::label`, and a key in `SHORTCUTS` if Geeqie has one. Put Shift and
  Ctrl+Shift combinations before the plain key, because egui ignores an extra Shift when it
  matches a key. Handle the action in `App::run`, and add it to a menu with `menu_item` or
  `menu_toggle`.
  - Name what it acts on in `Action::target`: the selection (`App::targets`), the shown image,
    or no file. A menu about the selection, such as the file list's right-click menu
    (`file_menu`), offers only actions on the selection.
  - `targets()` returns `None` when the search hides every selected file, and the action then
    stops: the shown image must not stand in for the files the user picked.
  - The function that acts on the selection takes a `selection::Targets`, which only
    `targets()`, `asked_targets()` and `select_for_action` make. Its caller asks for it, or
    the menu item asks where it acts. Its places hold only for the frame they were made in, so
    a wait carries `PickedFiles`, `Asked` or the paths themselves, never a `Targets`.
  - A feature or dialog that selects the files it acts on (Find Duplicates, Check Images,
    Rename Many) does so with `select_for_action`, which refuses while the search hides any of
    them.
- **A setting** (asked for first, as it is frozen once released): one line
  `name: Type = default` in `config!`; values are read with `FromStr`
  and written with `Display`. Add a checkbox in Preferences, and clamp ranges in
  `Config::parse`. Settings stay in `Config` even when their feature is not built in, so saving
  never drops them. A setting that has a setter (`set_…`, or `toggle_setting` for a View
  toggle) is changed only through that setter, also from Preferences, so that whatever else the
  menu does happens there too (`source_rules::settings_change_through_their_setters`).
- **A format:** built in when the `image` crate reads it with no new dependency (its feature in
  `Cargo.toml`, the extension in `listing::EXTS`, a test in `decode.rs`). Otherwise it is an
  added format in `examples/formats` (read by `src/images/added_formats.rs`) with a check in
  `tests.sh`, not code or a dependency in Glimt.
- **An optional feature** (chosen when building, not a tool): a Cargo feature in `[features]`
  (also add it to `full`, which `source_rules::full_has_every_feature` checks), a module or
  extension list behind `#[cfg(feature = "...")]`, and its settings shown in Preferences only
  when built in. Never break the default build. "Tool"
  means only the desktop files in Edit → Tools, and "added format" only those in
  `glimt/formats`. They were once plugins and decoder plugins, whose old folders 0.96.0 no
  longer reads.
- **A file operation** (one that starts a job or background work) joins the contract in
  file_ops.rs's tests and keeps a job log: src/files/AGENTS.md, *A file operation*.
- **State for a feature, background work, a new way to show the list, state indexed into the
  file list, a notice and an XMP property** each follow what docs/ARCHITECTURE.md says under
  its name: the part that owns the state, `threads::spawn` with a `Receiving<T>`, what every
  view of the list needs, `List` for what means "this file", `self.notice.give`, and
  `xmp_packet::top_level_properties`.
- **A command-line option or `--remote` command** (asked for first, as it is frozen): its line
  in `START_OPTIONS` or `COMMANDS`, its reading in `Start::parse` or `remote_command`, its name
  at the end of `src/frozen-1.0.txt`, the man page `docs/glimt.1`, and the help.
- **A user-visible change** gets a line under `[Unreleased]` in `CHANGELOG.md`, in its own
  commit. A line about behaviour is written from the paths the change was checked against,
  each case as the code does it, no more and no less.
- **A UI text:** in `tr("…")` or `tf!("…", name)`, with its translation in every `po/*.po`
  (see Language). Text for the user is a `format::ShownText`: `tr` and `tf!` return one, and
  every place text reaches the user takes one (the `menus` helpers, `DrawShown`, `ShownTip`,
  `ShownChoice`, `ShownHint`, `ShownSlider`, `ShownUnit`, `ShownLayout`,
  `PaintShown`, `window`, `collapsing`, `rich`, `single_line`, `titled` and `spoken`,
  `Notice::give`, `Failure`, `Told::Notice`, `NoticeSender::send`, the title). egui's own
  text calls are in `clippy.toml`, except what clippy cannot name, which review holds as a
  class: every pub field and enum variant of egui that holds text (the window title,
  `ViewportBuilder::title`, first), and every `From` into `WidgetText`, `RichText`, `Atom` or
  `AtomKind`. When egui is updated, its
  text-taking API is listed again from its source, as the comment above those entries says,
  and each new call is refused there. How a text for the user is made, and a cause or a
  path in it, is in docs/ARCHITECTURE.md, *Text for the user*.
- **A test** of non-trivial logic, and a `survives_broken_*` test of a parser of file contents:
  docs/CODE_STYLE.md, *Tests*.
- **Touching the disk or starting a program** goes through one function each, and `clippy.toml`
  refuses the raw calls: src/files/AGENTS.md, which says which function and which proof each
  act takes. A raw call that must stay gets an `#[allow]` and a row of `ALLOWED_RAW_CALLS`
  (docs/CODE_STYLE.md, *Lints and raw calls*).

## Dependencies

A new crate is the last choice: the standard library comes first, then a crate already in
`Cargo.toml`, then a few lines of code, and a heavy format goes through an external program
(*Goals that decide every change*). A crate that is still needed must:

- have a license compatible with MIT (*License*);
- be maintained, with recent releases, and have no advisory in `cargo audit`;
- bring few crates of its own (count what it adds to `Cargo.lock`);
- use no `unsafe` beyond what its job needs (a parser of file contents needs none).

The commit that adds it says what it was weighed against: the lines of code or the external
program it saves.

## Fix the root

A class of findings is fixed once, at its root, in the types, the data model or a function's
contract, never hidden with an `if` check or `unwrap_or`. A new `source_rules` check comes only
where no type, lint or module privacy can hold the rule, and is asked for first. The whole rule
is in docs/CODE_STYLE.md, *Fix the root, once, and right the first time*.

## Before every commit

```sh
cargo fmt
cargo clippy --profile quick --all-targets -- -D warnings
cargo test --profile quick
cargo clippy --profile quick --all-targets --all-features -- -D warnings
cargo test --profile quick --all-features
python3 tools/sbom.py             # sbom.cdx.json and THIRD-PARTY-LICENSES.txt, from Cargo.lock
python3 tools/flatpak-sources.py  # flatpak/cargo-sources.json, the Flatpak's crates
python3 tools/pot.py              # po/glimt.pot, after a text is added or changed
```

- **A branch per feature or fix**, named after it (`flatpak`, `slideshow-transitions`), made
  from the release branch `release-X.Y.Z` and merged into it, so that a release gathers several
  changes. The release branch goes into `main` when the release is made (docs/RELEASING.md).
- **One feature or fix per commit.** Formatting-only changes in a commit of their own.
- **A change of structure says in its commit message how many lines it added and removed**,
  so that growth that is not a feature is seen when it happens.
- **Every commit passes every check above on its own**, in both builds. A commit that breaks
  the build or a test, fixed only by the next commit, cannot be bisected or reverted on its own,
  so amend it before it is pushed.
- **A fix lands with its check in the same commit:** a unit test, or for the window code a
  section in `tools/release-tests/tests.sh` that fails on the release before it. A fix without
  one is not finished; a fix nobody checked has been the next release's regression more than
  once.
- Use `--profile quick` (Cargo.toml) for clippy and tests. It is optimised like the release, so
  the tests' timings hold, but it builds in many parts and incrementally, so a small change
  builds in a fraction of the time. A debug build as well would double the space in `target/`.
- CI also runs `cargo check` in both builds with the oldest Rust that `rust-version` in
  Cargo.toml names, and so does `tools/check.sh`, so use no standard library function newer
  than that. CI runs `cargo fmt --check`, and builds with `--locked`, so a Cargo.toml changed
  without its Cargo.lock fails.
- `tools/check.sh` runs the five cargo checks above in Docker (`rust:1` with mold and sccache),
  and a `cargo check` in both builds with the Rust of `rust-version`, as CI does. Use it on a
  computer without cargo, or for several worktrees at once. CI runs the same checks on every push to any branch.
  Read its exit status directly, not through a pipe such as `| tail`, which hides a failed
  check.
- Each checkout keeps a build folder of a few GB in the Docker volume `glimt-target`. The first
  `tools/check.sh` in a new checkout, and `tools/check.sh --clean`, remove the build folders of
  worktrees that are gone and of clones of this repository elsewhere. So run it from a worktree
  of this repository; in a separate clone, or for `--clean`, ask first.

### Tests

How the window's logic, a parser and the window code are tested is in docs/CODE_STYLE.md,
*Tests*, and how a share that drops and a kill between two steps are played, and the mutation
tests, in src/files/AGENTS.md, *Tests of the disk*.

When behaviour changes on purpose, the existing test that holds it is changed to the new
behaviour, rather than a new test added beside it. A test or release-test section that fails
now and then, also only on CI's slower runners, is a bug of the test or of Glimt, never noise.
It waits for the event it needs, never for a time, and a longer wait, a retry or a looser
assertion is no fix. Its cause is found first.

## What an agent decides, and what it asks

An agent decides on its own, within its task and these rules: the code, its tests and
comments, the names, the commits on its own branch, and how a finding ranks against *What must
be fixed, and when* (docs/RELEASING.md).

It asks the maintainer before it:

- changes `main`, tags, bumps the version or changes the website, unless the standing
  authorization in docs/RELEASING.md covers it; a branch of its own may be pushed for CI at any
  time;
- decides or changes a limit (docs/RELEASING.md, *Limits that are decided, not chased*,
  and docs/adr/);
- weakens a check: removes or loosens an assertion, takes a line out of `src/frozen-1.0.txt`
  or `src/keys-1.0.txt`, raises a limit of the tests, changes `clippy.toml`, or adds an entry to
  a check's list of exceptions (`OUTSIDE`, a `source_rules` list, `#[allow(…)]`, a row of
  `ALLOWED_RAW_CALLS`, which every new `#[allow(clippy::disallowed_methods)]` needs). A new
  exception that the rules allow carries its reason, said again in the commit message, and
  after the maintainer's yes the line `Approved-by: maintainer`, which CI asks for
  (`tools/approved-check.sh`);
- adds a new `source_rules` check or widens one to a new rule (*Fix the root*: a type, a lint
  or module privacy comes first);
- force-pushes, rewrites pushed history, or resets work it did not make;
- adds a dependency, a setting, a command-line option or a `--remote` command, because each is
  frozen once it is released; its name is checked against the frozen file's names of the same
  kind, so that one thing has one name before it is released;
- changes behaviour that follows Geeqie or that users rely on;
- removes what it did not make: a branch, a worktree, or the build folders of other checkouts
  (`tools/check.sh --clean`, or a first check in a separate clone).

It reports honestly:

- A check that was not run (no Docker, no X display, no time) is reported as not run, never as
  passed. Read a check's exit status directly.
- A finding that does not hold against the code is reported as such, and not "fixed".
- A test is shown to fail without its fix before the fix is called done.
- A finding outside the task is reported, not fixed on the side.

The checks run in a worktree of this repository, never in a copy made with `git archive`. Git
does not know such a copy, so what it checks is no commit, and its build folder of a few GB is
removed by the next check of any other checkout.

## Privacy

Screenshots and examples must never show the maintainer's own folders or files.
`tools/screenshots/run.sh` makes them from generated pictures in a virtual X display. After a
change to the look, run it and compare with `git diff`. The website copies `docs/screenshots/`.

## License

MIT, copyright Hans-Henry Jakobsen. New dependencies must have a license compatible with MIT;
check `sbom.cdx.json` after adding one.
