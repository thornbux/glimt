# Code style

How Glimt's code reads. This file is for anyone who writes or reviews code in Glimt, people and
coding agents alike. [AGENTS.md](../AGENTS.md) says what Glimt must do and how a change is made;
this file says what the code itself looks like, and
[ARCHITECTURE.md](ARCHITECTURE.md) where it goes. Where a check holds a rule, the rule names it.

## Order within a file

Every `.rs` file has its items in this order, so a reader finds things where they expect them:

1. the `//!` doc, then `use`, `mod` and `macro_rules!`;
2. `const` and `static`;
3. types (`struct`, `enum`, `type`, `trait`), each followed by its own `impl`s;
4. one `impl crate::App` block (with `// ---- Part ----` headings inside when it is long), and
   trait impls for `App`;
5. free functions;
6. `#[cfg(test)] mod tests`, last.

`source_rules::items_are_in_order` fails on an item out of place, and on a second
`impl crate::App` block.

A name is imported from the module that defines it (`use crate::files::config::Config`),
never through main.rs's own imports (`crate::Config`). main.rs, too, names its modules by their
path, such as `crate::ui::actions::…` (`source_rules::imports_name_where_defined`).

## Size of a file

A file of more than about 3,000 lines of production code, tests not counted, is a sign that it
holds two things. Split it along what it does before it grows further. This is a number to
watch, not a check.

A large module's tests may live in a file beside it (`file_ops_tests.rs`, taken in with
`#[cfg(test)] #[path = "file_ops_tests.rs"] mod tests;` as the module's last item), so that a
reader of the production code does not scroll past thousands of lines of tests. A file in a
folder of the module's name (`file_ops/tests.rs`) would make `file_ops.rs` a folder's file,
which `source_rules::modules_live_in_their_folder` refuses. The first module moved this way
teaches the source checks to read such a file as tests, which the maintainer approves first.
Small modules keep `#[cfg(test)] mod tests` at their end.

## Comments

Comments say why, or what a reader cannot see from the code, and nothing else. Code without a
comment is the normal case. They are written for someone new to the code, in plain English prose:
short sentences, one thought to a sentence, no punctuation in place of "because", "when" and "so".
All of them were gone through in 0.138.

Not written:

- what the name, the signature or the next line says ("The number of images preloaded" over
  `preload_count`), also on a `pub(crate)` item;
- history ("Before, …"), which git and the CHANGELOG keep. The reason that still holds is written
  as a reason: "A single frame is not enough, as a notice milliseconds later would hide it";
- the callers, or what another function does. The explanation stands in one place, and the others
  name it.

An issue's number stays where the code looks wrong without it.

For example, not this:

```rust
/// Files whose keywords or comment changed since they were indexed: read again, alone,
/// at the next "exif:" search.
```

but this:

```rust
/// The files whose keywords or comment changed after they were indexed. The next "exif:"
/// search reads only these files again, not the whole folder.
```

A doc comment goes on from its item's name and does not say it again: over `check_free`,
"`AlreadyExists` when something is there, a link too". It says what `None`, `false` or an error
means where the name and the type leave that open. The doc comment of a test is the risk it covers
("Risk: …"), in as few lines as it takes, when its name does not say it. Comments fit 100 columns
(`source_rules::comments_fit_the_width`).

A doc comment is written where the signature leaves something out: a contract, an error case, a side
effect, a decided limit.

- **A shortcut with a known limit** (work in the UI thread, a whole file rewritten) gets a
  comment `shortcut: <the limit>; <when to do more>`, so the next reader knows it was chosen.
  A change to the code it names rewrites or removes it, so that it never names a limit that is
  gone or a way out that was turned down.

## Names

Names are written for the same reader: someone new to the code should know what a variable,
function, type or field is or does from its name alone, without reading its body.

- Use whole, everyday words (`selected_paths`, not `sel` or `sp`). Short names are fine for a
  loop counter or a closure's argument that lives a few lines.
- Do not use a private image or a pet word for what the code does. A reader must look up
  `land` ("save a copy and its sidecar") or `hold` ("hold the files back while other work
  changes them"), but not `save_copy_with_sidecar` or `hold_back_while_writing`.
- Name a function for what it does or gives back (`read_sidecar`, `selected_paths`), a `bool`
  as a question that its value answers (`is_hidden`, `has_sidecar`), and a type for what it
  holds. A type that every file operation returns is not named after one of them (`Deleted`).
- One thing has one name throughout: the same word in the type, its fields, its functions and
  the comments.

`Action` variants and the names in `src/frozen-1.0.txt` keep their names, or change only through a
table of old names, as docs/FROZEN.md says.

## Functions

A function is at most 120 lines outside the tests (`source_rules::functions_stay_short`). A
longer one is split into functions named for what each part does, beside it or in the module
of that part. The exceptions are the tables with one arm per action (`Action::english`,
`Action::icon`, `Action::target`, `App::run`). Their arms stay a few lines long, and a longer
arm becomes a method.

Split a function where it does two things, not where it reaches the limit. A helper that is
called once and reads only as "the next 30 lines of its caller" makes the reader jump for
nothing. A function that is exactly at the limit is a sign of a split made for the number.

## Errors, panics and `unsafe`

These rules are enforced: `Cargo.toml`'s `[lints]` deny `unsafe_code`,
`clippy::undocumented_unsafe_blocks`, `clippy::unwrap_used`, `clippy::expect_used` and
`clippy::disallowed_methods` (the raw calls of clippy.toml), and
`source_rules::the_lints_stay_on` fails when one is taken out, lowered, or turned off for a
whole module, `impl`, `trait` or `mod`, also by a lint group (`clippy::style` holds
`disallowed_methods`, `clippy::restriction` the others), in an attribute rustfmt split over
lines, or behind a `cfg_attr` that holds outside the tests. Every line of `[lints]` is deny or
forbid, at any priority, and no `.cargo/config`, workflow or script of the tools lowers them with
a flag (`-A`, `-W`, `--cap-lints`). Every build unwinds a panic: a `panic` setting other than
unwind, which `cargo test` would not notice, fails too, as `catch_panic` catches nothing in a
build that aborts. The tests may unwrap (main.rs allows it for them). `disallowed_methods` is
at deny in Cargo.toml, not only through `-D warnings`, because rustc lets an
`#[allow(warnings)]` turn off a lint at warn but never one at deny. Every attribute outside the
tests that turns it off or lowers it by its name (`allow`, `expect` or `warn`, also as an inner
`#![…]`, beside other lints, in a `cfg_attr` that holds outside the tests, split over lines, or
under its old name `clippy::disallowed_method`, which clippy still takes)
stands in a function that `source_rules::ALLOWED_RAW_CALLS` lists, with one row for each such
attribute and the reason it must make the raw call
(`source_rules::raw_calls_are_allowed_only_where_listed`). That check reads the source as text,
so it does not see an attribute that a macro builds from its fragments, or one that rustfmt
leaves in the middle of a line (under `#[rustfmt::skip]`, or in a macro's definition or call
that it cannot format).

- **A failure is told, never swallowed.** A failed write of the user's data or of Glimt's own
  files goes to `file_io::save_failed`, which prints it and shows it once in the window. The
  result of a writer of file_io is never dropped with `let _ =`, `_ =`, `.ok();` or `drop(…)`
  (`source_rules::write_results_are_not_dropped`): handle it, or pass it on with `?`. Nor is
  the result of a raw change on the disk (`create_dir_all`, `remove_file`, …) or of an image
  encoded, unless a comment on it starting with "Not told:" says why its failure needs no
  telling, such as a write just after it that tells the same failure.
  A background thread tells a failed write through `save_failed` or
  `NoticeSender::send_failed_write`, never as a plain notice, and the window thread through
  `App::tell_failed_write`. Work in `run_in_background` answers with a `Told`, which says
  whether it is a notice or a failed write, and the work of `write_sidecars` returns the text
  of its failure, which `write_sidecars` tells. A function that hands work to a writer thread
  or to `write_sidecars` holds no `notice_sender`, and one that starts a job hands it only to
  `threads::told_work`.
  Both keep the window open when a close
  waited for the writing. A warning about a write that was made is not a failed write: an
  edit that goes on without its lock is told by `file_io::lock_or_tell`, once for each folder
  of locks, so that `--wait` still answers done and a close goes on. The window shows it, and
  each failed write, with `Notice::keep_until_drawn`, under every later notice until it has
  been on the screen for a few seconds, so that none of them hides it.
  A Close is sent only by `App::ask_to_close`, and `guard_close` takes the failed writes
  before it lets one through
  (`source_rules::a_close_takes_the_failed_writes_first`).
- **An `unwrap` or `expect` outside the tests** is only where it cannot fail, with
  `#[allow(clippy::unwrap_used)]` (or `expect_used`) on that one statement and the reason on
  the same line. Elsewhere use `?`, a default, or an error the user is told.
- **A mutex is locked with `threads::lock_even_if_poisoned`**, the one way (clippy refuses
  `Mutex::lock`).
- **A panic in a background thread is caught in one place**, `threads::catch_panic`, around
  each file a worker reads or writes, so a broken file costs only that file
  (`source_rules::panics_are_caught_in_one_place`). When it returns `None` for a write, that is
  a failed write like any other, told to the user. A thread that writes (one that holds a job,
  the count of writing or an Undo on the way) runs through `run_in_background` or
  `threads::told_work`, which tells a panic that escaped the files' own catches as a failed
  write, and counts as writing until it has told
  (`source_rules::writing_threads_tell_what_they_did`).
- **Every `unsafe` block has `#[allow(unsafe_code)]`** on that one statement or function, and a
  `// SAFETY:` comment that says why the call is sound. New `unsafe` needs a reason that no safe
  API covers, in the standard library or in a crate already in `Cargo.toml`. A function of the
  C library is called through `libc`, never declared by hand in an `extern "C"` block, whose
  types are a guess (`unsafe_code` refuses the block).

## Lints and raw calls

`clippy.toml` has the whole list, each call with the way to use instead. A place that must do
otherwise gets `#[allow(clippy::disallowed_methods)]` on the one statement (or arm of a
`match`) that makes the raw call, never on the whole function, so that a raw call added beside
it needs an allow of its own. Its reason goes on the same line or the next, and a row in
`source_rules::ALLOWED_RAW_CALLS` names its function and gives the same reason. There is one
row for each such allow outside the tests, and `raw_calls_are_allowed_only_where_listed`
fails on an allow without its row, also in a function that is listed already, and on an
allow that stands on a whole function. A new row is a new exception, which the maintainer
approves (AGENTS.md, *What an agent decides, and what it asks*).

## Fix the root, once, and right the first time

Findings come in classes, and a class fixed one symptom at a time comes back. After an audit
or review, the findings are grouped by what lets them happen before anything is fixed: a rule
held in two places, a way in that goes around the one function for it, a setting of the view
that reaches what is written to a file, an action that does not say which file it acts on, a
new view of the list that misses what every view needs. Each class is then fixed where it
starts, in the one shared place. The branches of a release follow the classes, not the findings.
New features are built the same way: what they share with the rest goes through the shared
place from the start.

The root is fixed in the types, the data model or a function's contract, so that the wrong
state cannot be written at all, and never hidden where it showed with an `if` check or
`unwrap_or`:

- an `enum` in place of a `bool` flag or of an `Option` that means two things;
- a newtype that only the checked way in can make, such as `file_io::StepError` and
  `file_io::PickedFiles`, taken by every function that needs the check done;
- a proof that only the step it stands for makes, taken by the act it allows:
  `file_io::Checked`, made by the look at the file or by a maker that names its reason (each
  act on a user's file),
  `file_io::SameFile`, made by the look that opens both names (a second name removed), the
  `#[must_use]` `file_io::Renamed`, made by the rename (handed to its folder's sync), and
  `list::ListedIdentity`, made by the listing (a file picked in the list);
- a core without I/O that the rest calls, so that its rule is tested on values. New logic that
  changes files decides as a pure function on values (a plan, as `job_decisions` does) and a
  separate part carries it out;
- an answer from the disk with "cannot tell" as a case of its own (`file_io::Look`,
  `StepError`), never folded into yes or no.

A type is not added when the value is made in one place and used in one place, when no caller
could mix it up with another value of the same type, or when it only renames a standard type.
Typestate and builders are for values with real states or many optional parts, not for a
struct built once.

A test or a `source_rules` check that fails when new code opens the class again is the fix only
where no type can hold the rule, and the commit says why. A check that reads the source as text is
slipped past by a spelling it does not know, and its gaps came back as findings in release after
release. A class that such a check holds today moves into a type as structural work in a minor
release, when its code is changed. A check goes only when the type closes every way around it that
the check caught. A way that needs a new `#[allow]` or a new exception counts as closed, because the
maintainer approves each one first (AGENTS.md, *What an agent decides, and what it asks*). The lint
`disallowed_methods` is at deny, which no `#[allow(warnings)]` reaches, and
`source_rules::raw_calls_are_allowed_only_where_listed` stops each new
`#[allow(clippy::disallowed_methods)]`, in the spellings it reads (*Errors, panics and `unsafe`*),
until the maintainer approves its row in `ALLOWED_RAW_CALLS`. For each other way, write that way out
and see that it no longer compiles.

So the number of text checks goes down over time, never up: a new `source_rules` check, or a
widening of one for a new rule, is asked for first (AGENTS.md, *What an agent decides, and what it
asks*) with the reason no type, lint (`clippy.toml`, `#[must_use]`) or module privacy can hold the
rule. A rule that names "the one place" for something is held by making the raw call private to that
place's module where Rust allows it, rather than by a list of homes.

A fix is right the first time when it closes every way in. Before the change, list each path
that reaches the code it guards (its callers, the actions and `--remote` commands that end
there, the background threads and the moments between a start and its answer) and check the
fix against each.

A class is the reason the bug could happen, not the forms an audit listed. A fix that covers
only the listed forms (three kinds of chunk where the file can hold five) leaves the class
open. Where a class lives in how the system behaves when it runs (a share that answers wrongly,
a file written while it is read, a kill between two steps), no check of the source can catch
it. Its check is then a release test that makes the failure happen.

## Tests

A test's comment says which risk it covers. The steps of the test are read from
its body and its helpers, not retold in a paragraph above it.

The window's logic (the list, the selection, file operations and what follows them) is tested
without a window: `crate::support::test_support::app_on(dir)` makes an `App` on
`egui::Context::default()` with settings of its own, listed, in milliseconds. A fix there gets
such a test, in the tests of the module the fix is in, not in main.rs
(`source_rules::tests_sit_beside_their_code`).

- **Non-trivial logic** (a parser, a loop with edge cases) gets one small `#[test]` that fails
  if it breaks. A test's files go into the folder that `test_support::temp_dir()` gives, which
  no other test has and which removes itself (`source_rules::tests_get_their_folders_from_temp_dir`).
  Images whose content does not matter come from `save_images`, picked files from
  `with_fingerprints`, and a wait for work in the background is `wait_until`, which fails the test
  by itself when the work never comes. An image's size is given, as a test may tell two images
  apart by it.
- **A parser of file contents** also gets a `survives_broken_*` test that feeds it
  `crate::support::test_support::broken(sample)`: 2,000 damaged forms of a good input in every
  run, and five million every Sunday (`.github/workflows/parsers.yml`, `GLIMT_FUZZ`). Each
  file that reads outside text (a file read whole, a program's output, a line from the socket)
  has such a test of its own, or names the test that feeds its parser elsewhere in a comment
  on the read (`source_rules::outside_text_is_read_by_parsers_fed_broken_input`).

The tests of the disk (a share played by `SimulatedShare`, a kill played by `KilledJob`, and
mutation testing) are in [src/files/AGENTS.md](../src/files/AGENTS.md), *Tests of the disk*.

A fix in the window code that a unit test cannot reach (painting, keys, clicks) gets a check in
`tools/release-tests/tests.sh`. The check does the steps with keys, `--remote` and clicks by
text (`menu File "Open With"`, found through the `test-hooks` build's
`glimt --remote where LABEL`), and reads the result from the files or from a colour in a
screenshot. A button or selectable row is drawn through the `menus` helpers, which note where
it is, because clippy refuses egui's own; another widget the tests need gets a `noted(…)` call.
`where` finds only a text noted whole in that frame, so a check that waits for a text names the
`noted` call that gives exactly it; otherwise it waits for ever, on the new build too.
Use screen coordinates only where a click's place is the point. Run the check against the last
release as well, to see that it fails there.

New thumbnails are saved to the shared cache by default (`save_thumbnails`). Test with a
separate `HOME` and `XDG_CACHE_HOME`, so test runs leave nothing in the real cache.

When behaviour changes on purpose, and when a test fails now and then, AGENTS.md's *Tests* says
what is done.
