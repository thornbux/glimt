# AGENTS.md

Guidelines for coding agents (and people) adding code to Glimt, a fast, lightweight image viewer
for Linux in Rust/egui, inspired by Geeqie. Read this before changing anything.

## The rules that are never broken

1. A user's file or its metadata is never lost, changed or written over wrongly, and a failed
   write is told to the user (*What must be fixed, and when*; *Errors, panics and `unsafe`*).
2. An action acts on exactly the files the user picked, never on the shown image in their
   place (*How to add things*, "An action").
3. Every file, folder name, sidecar and socket message is untrusted input (*How to add
   things*, "Touching the disk").
4. What is frozen is added to, never taken away or changed in meaning (*Frozen in 1.x*).
5. Every commit passes every check in *Before every commit* on its own, in both builds, the
   translations' tests among them (every new UI text in all fourteen languages, *Language*).
6. A check is never weakened to make it pass (*What an agent decides, and what it asks*).
7. Nothing heavy runs on the UI thread (*Goals that decide every change*).
8. The disk is touched and a program is started only through the one function for each
   (*How to add things*, "Touching the disk").
9. A fix lands with a check that fails without it, in the same commit (*Tests*).
10. A release is audited before its tag, until a round finds nothing (*Releases*).
11. A branch may be pushed for CI at any time. `main`, a tag, a version bump and the website
    change only when the maintainer asks (*Releases*).
12. A check that was not run is reported as not run, never as passed (*What an agent
    decides, and what it asks*).

## Goals that decide every change

- **Fast and snappy, always.** Nothing heavy on the UI thread: decoding, folder listing, file
  operations, mounting and external programs run in background threads and report back over
  `mpsc` channels, with a repaint request. Show the busy pointer while they run (the `busy`
  count, or a `threads::Working` held for the work) when the user started the work and waits
  for it. A look-up that nobody waits for, such as the folder's size in the status bar or the
  list of printers, shows no busy pointer, so the pointer is not busy while the user can go
  on. Every thread says which when it is started with `threads::spawn`, by its `Busy`: it holds
  the pointer (`Busy::Pointer`, a `Working`), or names what shows it (`Busy::ShownBy`, such as
  the answer of an `AnswerSender` or the state that waits for it), or gives the reason it shows
  none (`Busy::NoPointer`); work that writes starts with `threads::spawn_told`
  (`source_rules::threads_show_the_busy_pointer_or_say_why_not`), because
  `--remote … --wait` answers when the busy count is down. The UI thread does not even look at a
  user's file or folder (a stat, a real path, a read), because on a share that stopped
  answering that waits for ever and the window hangs.
  Glimt's own files are no exception, because a home folder can be on such a share too: they
  are read before the window opens (`main`) or in a thread.
  `source_rules::the_window_thread_never_waits_for_the_disk` finds such a call in the functions
  of `App` and of its parts, and a wait for a program or a decode too, also through every
  function of the crate that reaches one, however deep, and lists the few that stay with their
  reasons.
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

Before 1.0 the maintainer may still take a name or format away that should not go into 1.0. The
tests below hold the names until then too, so such a change takes its line out of the frozen
file, and an agent asks before it does (*What an agent decides, and what it asks*). A file
Glimt owns that a kill can leave behind (a plan or log cut short) is still put right once by the
release that drops its format, so that no user's file or mark is lost in the upgrade.

`src/frozen-1.0.txt` pins these names, taken from the code's own tables:

- the settings' keys (`setting` lines); the values of each `config::NAMED` list in order
  (`value` lines, as are the values that follow); the values of `sort`
  (`SORTS`), `layout` and `slideshow_one_image_at_a_time` (`LAYOUTS`, also `--layout`'s),
  `rendering_intent` (`INTENTS`), `input_profile`'s built-in words (`INPUT_PROFILES`),
  `print_paper` (`PAPERS`), `print_orientation` (`ORIENTATIONS`), `print_printer`'s own values
  (`print::SYSTEM_DIALOG` and `PDF_FILE`), `theme` (the built-in themes) and `language`
  (`LANGUAGES` and `lang::ENGLISH`); the window state's keys (`state` lines, from
  `WindowState` and `LAST_FOLDER`);
- the `--remote` commands and the words of their choices (`remote` lines, with `on|off`, from
  `COMMANDS`), the actions `--remote run` takes (`script` lines, from `SCRIPT_ACTIONS`, which
  only grows), and the exit codes (`exit` lines): `--remote`'s `cli::DONE` and `remote::NOT_TAKEN`, `NOT_SENT` and `NOT_DONE`,
  and those of `--check-config` and `--back-up` (`cli::CHECK_CONFIG_PROBLEMS`,
  `BACK_UP_FAILED`, `BACK_UP_NO_FOLDER`);
- the command-line options of `START_OPTIONS` with `--remote` and `--remote-all` (`option`
  lines);
- the keys of the lines that `--remote info` prints (`info_key` lines, from
  `remote::info_keys`: `INFO_KEYS`, and `exif.` with each field of `exif::FIELDS`);
- the `%field%` names of the templates (`field` lines). Each is checked to be filled, for a test
  image, in the templates it belongs to: the full screen info and the print caption (`name`,
  `path`, `position`, `dimensions`, `marks`, `keywords`, `comment`, `file_size`, and the field
  of each EXIF row of the info panel, `exif::FIELDS`, whose labels are UI text that a field
  does not follow), the window title (`name`, `path`, `folder`, `app`) and the page
  header and footer (`page`, `pages`). `%%` is a `%` in each of them;
- the keys of a theme file (`theme_key`, from `Theme::file_from`, each read by
  `Theme::parse`);
- the files and folders Glimt owns (`file` lines, from `config_path` and the other functions
  that name them, `LOCK_FILE`, `remote::glimt_folder_in`,
  `remote::socket_name` and `FOCUSED_FILE`);
- the names of the lock files, frozen like the files (`file` lines, from `file_io::lock_beside`,
  `remote::socket_lock` and `xmp::LOCK_FOLDER`), and which of the sidecars' lock files a
  sidecar takes (`sidecar_lock` lines, from `xmp::LOCK_FILES`, `lock_file_number` of
  `sidecar_hash` and `xmp::lock_file_path`). Windows of two versions that
  run at once must take the same lock for one file, or both read it and the last write drops
  the other's change. A plan of Rename Many, a move log and a delete log are each locked as
  the file itself, which tells one still running from one cut short. Every lock is a flock
  (`lock_kind` lines, for a lock file of `file_io::open_and_lock` and for a job log, which a
  plan of `journal::start_journal`, a move log of `start_move_log` and a delete log of
  `start_delete_log` each are): a lock of another kind (fcntl) would keep every name and
  exclude nothing. The folders of the logs of Glimt 0.92 and older (`renames/`, `moves/` and
  `deletes/`, with their lists beside them) were taken out in 0.95, which no longer reads them;
- the words of a job log (`job_record` lines, from `job_log::HEADER`, `VERSION`, `JOB_KINDS`
  and `RECORD_KINDS`), and the kind of its lock (`lock_kind job log`, of `JobLog::start`);
- the words of the groups in the sharing file (`sharing` lines, `Group::key`), and the names
  of the single tags and parts it holds (`sharing_tag` lines, from
  `shared_copy::names_of_single_tags`): each EXIF tag's name, one of each form a tag or part
  without a name of its own gets ("Image 0x…", "JPEG APP…", "PNG chunk …"), and the parts'
  names.
- the words of a search (`search_term` lines, from `search::PREFIXES` and `search::OPERATORS`,
  which the parser reads): `exif:`, `re:`, `mark:`, `stars:` and `date:`, and `-`, `|`, `(`
  and `)`. Their meaning is frozen with them: `exif:` searches the keywords and comments too,
  `stars:N` finds N stars or more, and `mark:N` finds mark N exactly.

The tests that hold this:

- `config::tests::frozen_names_are_kept` fails when a pinned name is taken out, renamed or no
  longer filled, when a `NAMED` list gains a value anywhere but at its end, and until a new
  name is added at the end of the frozen file.
- `the_parser_takes_every_frozen_option` fails when an option that the help lists is taken
  neither by `Start::parse`, nor by `cli::answer_without_window` (through
  `cli::Command::named`), nor by `--remote`.
- `a_tools_desktop_keys_and_codes_are_kept` and `a_formats_desktop_keys_and_codes_are_kept`
  hold the desktop files of tools and added formats. An added format is read under
  `[Glimt Format]`, and the `%` codes other than `%f %F %u %U %%` are reserved for later.
- `keeps_what_it_does_not_understand`: the marks file keeps mark bits and lines it does not
  understand, when a line has two fields and a path, so a later Glimt can add to it.
- The `keys=` format is pinned by `src/keys-1.0.txt` and its test: every action (also one
  without a default key) and every default key, each line with its kind (`action Delete`,
  `key Delete`), which the test checks each on its own. So never rename an `Action` variant or
  change a key's name, except through the tables of old names below. A new action goes at the
  end of that file as `action Name`, and the test fails until it is there.

Every `--remote` command gets an answer. A query is answered with what it asks for. Any other
command is answered with nothing when it was done, and with `not done: <reason>` when it was
not: a `run` refused while a dialog is open or a field has the focus, an action that
`App::why_refused` refuses, or a command or choice the window does not know.
The client then exits with `NOT_DONE` (3). A window from a version before these answers closes
the connection without one, which the client takes as done. "Done" means that the command was
taken; with `--wait` the client sends it after the word `wait`, and the window answers only when
its work has ended, `done` or `not done: <reason>` when a write failed meanwhile
(`answer_awaited_outcomes`).

In a kiosk, `--remote` stays the operator's control. A kiosk refuses only the actions it does
not allow (`KIOSK_ACTIONS`): turning full screen on or off, and a `run` of any other action.
It does `next`, `previous`, `first`, `last`, `slideshow`, `random`, `open`, `subfolders`,
`title`, `name`, `identify`, `quit` and the queries. `a_kiosk_takes_the_operators_commands`
pins this, and a new command is decided there.

How the window itself reads each `--remote` command is pinned too: `remote_command` matches
the words a second time, apart from `COMMANDS`, and `the_window_takes_every_listed_command`
sends it every command and choice that `COMMANDS` lists, and fails on one it does not know.

No test pins the following, so they are kept by hand:

- what the commands print;
- the formats inside the files Glimt owns: `key=value` read by name, the marks file's
  `bits\tstars\tpath`, the keyword tree's `A|B|C`, a path to a line;
- the reserved `%` codes of `Exec`, which the manual names.

Glimt 0.96.0 dropped every old name that 0.74.0 to 0.80.0 had renamed (the settings' and
window state's keys, the actions, `--remote prev`, a theme, the folders `plugins` and
`decoders` and the header `[Glimt Decoder]`). Glimt 0.107.0 renamed a few more before 1.0
(`sort=date`, `show_subfolders`, `remember_dir`, the state's `last_dir` and the action
`ThumbnailGrid`): each is read once, by `config::old_names_mapped` and `parse_last_folder`, so
that no user loses a choice in the upgrade, and written only under its new name. From
1.0 on, a frozen name that misleads its reader is renamed only through a table of old names,
one for each kind of name, beside the code that reads it. The first rename of a kind adds its
table, and with it:

- Glimt reads the old name too, forever, and writes only the new one. When a settings or state
  file holds both, the new one counts.
- The old line stays in the frozen file and the new name is added at its end. The frozen test
  is taught to accept an old name only when its table maps it to a name that is read now, and a
  test checks that no old name is a name now, so a later name cannot be read as another.
- A built-in theme's old name stays the user's when a theme file of the user's has it, and Save
  as Theme refuses an old name.
- A folder is created only under its new name, and opened under its old one while only that
  one is there, as the user's files are there.
- A retired setting keeps its key. Its value is read once into the setting that took its place,
  and from then on it is written as its default.
- Every old value is mapped in one function, which `Config::parse`, `parse_checked` and the
  save's `merged` all call.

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

## Code layout

`src/` holds main.rs (the app and its frame), cli.rs (the command line) and eight folders, in the
order a reader meets them: `model/` (what is open), `viewer/` (the image shown), `ui/` (the window
around it), `features/` (the features with a window of their own), `images/` (from a file to pixels
and back), `metadata/` (what is said about an image), `files/` (how files change on disk) and
`support/` (what the rest is built on). Each folder has a file of the same name beside it that
holds only its `mod` lines, and a new module goes into the folder of what it does
(`source_rules::modules_live_in_their_folder`).

| File | What a reader finds there |
|---|---|
| `src/main.rs` | `App` and its parts, starting up, the frame (`eframe::App`) and `main()` |
| `src/cli.rs` | The start options (`START_OPTIONS`) and the commands answered without a window |
| `src/model.rs` | **The model/ folder:** what is open: the file list, folders, collections, search, selection |
| `src/model/list.rs` | `List`, the file list and every state indexed into it; `LoadedImage`, an image decoded for the view |
| `src/model/folder.rs` | Opening and listing folders and collections, following changes, the status bar's sizes |
| `src/model/selection.rs` | Moving through the list, and the selection |
| `src/model/listing.rs` | Image extensions (`EXTS`), reading a folder or tree, sorting (`Sort`) |
| `src/model/saved_list.rs` | The saved file lists: a folder's list kept in `$XDG_CACHE_HOME/glimt/lists`, shown at once when it opens again |
| `src/model/collections.rs` | Collections: Geeqie `.gqv` files of images from any folders |
| `src/model/search.rs` | The search and its terms, and the EXIF index |
| `src/viewer.rs` | **The viewer/ folder:** the image area and what is done to the image shown |
| `src/viewer/slideshow.rs` | The slideshow |
| `src/viewer/view.rs` | The image area: decoding, zoom, panes (`LAYOUTS`), Compare, painting, the notice (`Notice`) |
| `src/viewer/crop.rs` | Edit → Crop |
| `src/viewer/save_as.rs` | File → Save As, and `App::shown_copy`, the copy of the image as shown |
| `src/viewer/pan.rs` | Pan view: the list by day, the timeline and the calendar |
| `src/ui.rs` | **The ui/ folder:** the window around the image |
| `src/ui/actions.rs` | `Action`, its labels, `SHORTCUTS`, the user's own keys, and `run`, which does each action |
| `src/ui/dialogs.rs` | The file chooser (zenity or kdialog) and the small dialogs |
| `src/ui/file_list.rs` | The side panel: folder list, file list or icon grid, thumbnails, the status bar |
| `src/ui/info_panel.rs` | The info panel (Ctrl+K) and what it edits |
| `src/ui/menus.rs` | The menu bar, the toolbar, and the helpers every menu is drawn with (`menu_item`) |
| `src/ui/window.rs` | The window's size, place and title, and the screen saver kept off |
| `src/ui/workers.rs` | The thumbnail workers, and what each frame collects from background work (`poll_background`) |
| `src/ui/accessibility.rs` | Optional screen reader support (AccessKit) |
| `src/ui/help.rs` | Help Manual, Keyboard Shortcuts, Keyboard Map, About, `DIFFERENCES` |
| `src/ui/preferences.rs` | Edit → Preferences |
| `src/ui/theme.rs` | The look: fonts, themes (`themes/*.theme` and the user's own), the desktop's style |
| `src/features.rs` | **The features/ folder:** features with a window or a job of their own |
| `src/features/check.rs` | File → Check Images |
| `src/features/copy_for_sharing.rs` | File → Copy for Sharing: its dialog and its job |
| `src/features/duplicates.rs` | Find Duplicates |
| `src/features/tools.rs` | Tools (Geeqie's plugins): desktop files whose command runs on the selected files |
| `src/features/print.rs` | Printing: a PDF of the images, sent to `lp` or saved |
| `src/features/remote.rs` | `--remote`, `--remote-all` and `--name`: the socket, `COMMANDS`, the sender and the listener |
| `src/images.rs` | **The images/ folder:** from a file to pixels and back |
| `src/images/decode.rs` | A file to pixels at the size shown, the shared decode budget, and `read_limited`, the one way a file is read whole |
| `src/images/svg.rs` | SVG and SVGZ (feature `svg`), drawn in a child process with limits |
| `src/images/added_formats.rs` | Added formats: programs in `glimt/formats` that turn other formats into images |
| `src/images/colour.rs` | Colour management: ICC profiles, the screen profile, the rendering intent |
| `src/images/save.rs` | Saving a turned image or a copy with its metadata (`save_copy_with_sidecar`, `Derived`) |
| `src/images/shared_copy.rs` | Copy for Sharing's copies: the parts of a file kept byte for byte, with new EXIF and XMP |
| `src/images/raw.rs` | Camera RAW: the largest embedded JPEG preview |
| `src/images/thumbs.rs` | The freedesktop thumbnail cache (`~/.cache/thumbnails`) |
| `src/images/video.rs` | The optional video feature |
| `src/metadata.rs` | **The metadata/ folder:** what is said about an image |
| `src/metadata/exif.rs` | The EXIF (TIFF) reader, and writing a JPEG's orientation |
| `src/metadata/lightroom.rs` | Import Lightroom Catalog, through `sqlite3` |
| `src/metadata/marks.rs` | Marks 1–6 and stars, kept in `$XDG_DATA_HOME/glimt/marks`, and the move of the file from `$XDG_STATE_HOME` |
| `src/metadata/xmp.rs` | XMP sidecars: keywords, comment, alt text, stars; sidecars that follow their files |
| `src/metadata/xmp_packet.rs` | An XMP packet (`Packet`), whose bytes only its walk reads: the top-level properties, and the edits that take one out or add one |
| `src/files.rs` | **The files/ folder:** how files change on disk |
| `src/files/config.rs` | `Config` (the `config!` macro), the window state, the XDG paths, and the paths of Glimt's own files that may be removed (`OwnPath`) |
| `src/files/backup.rs` | File → Back Up and `--back-up` |
| `src/files/file_ops.rs` | File operations as jobs with progress and Stop (`Job`), and Undo |
| `src/files/transfer_plan.rs` | What a Move, a Copy and the Undo of a Move decide for each photo and its sidecars, as pure functions without I/O: how each sidecar follows (`sidecar_step`), what is done after a sidecar could not follow (`after_failure`), which RAW files of a name stem leave (`Leaving`), and how a job counts and tells what became of a photo (`PhotoOutcome`) |
| `src/files/transfer_steps.rs` | The carrying-out of a Move, a Copy and the Undo of a Move: `put_files` and `move_back`, the one loop over their photos (`put_photos`), and a photo's sidecars following it or its way back (`follow_or_go_back`), each step through file_io as transfer_plan.rs decides |
| `src/files/file_io.rs` | The one way each change on disk is made (also `sync_folder_of`), the writer threads (`write_later` for Glimt's own files, `write_later_in_user_folders` for collections), `save_failed` |
| `src/files/trash.rs` | The trash, and putting a file back for Undo |
| `src/files/external.rs` | Starting programs (`command`, `host_command`), and ffmpeg, gio and Open With |
| `src/files/portal.rs` | The desktop portals through zbus (feature `portals`) |
| `src/files/job_log.rs` | The job log in `jobs/`: one file for each job that changes files, with a header, a version and typed records, its writer and its parser, the paths a log is removed by (`JobLogPath`, made only from the folder of the logs, `JobsFolder`, and by `JobLog::start`), and the old logs' folders of Glimt 0.92, removed when empty (`clear_old_log_folders`) |
| `src/files/job_decisions.rs` | What a start decides about a job log that a kill left, as pure functions without I/O: from the log's records and what the start saw on the disk (`Observations`, gathered by `journal::observe`) to what is done, and the one rule that tells the disk and folder a log noted (`disk_of`, `folder_of`) |
| `src/files/journal.rs` | Rename Many's steps on disk, put right at the next start after a crash, a Move's log, by which the marks and collections follow the files moved before a kill, and a delete's log, by which the marks of the files deleted before a kill are forgotten |
| `src/support.rs` | **The support/ folder:** what the rest is built on |
| `src/support/test_hooks.rs` | The release tests' hook (feature `test-hooks`): where a widget was drawn (`noted`) |
| `src/support/test_support.rs` | What tests start from: `app_on`, `contract_folder`, `broken`, `SimulatedShare`, whose rules answer file_io's raw calls before the disk and after it, `KilledJob`, a job killed in a child process at each moment and the next start after it, and `Seeded`, the numbers of a seed for `broken` and the property tests' cases |
| `src/support/threads.rs` | Threads: how many for each kind of work, `Receiving`, `AnswerSender`, `catch_panic` |
| `src/support/format.rs` | Text for the user: sizes, counts, times, templates |
| `src/support/lang.rs` | The languages: the `.po` files, `tr`/`tf!`, the plural rules |
| `src/support/source_rules.rs` | Tests of the source itself, the rules of this file kept by tests |
| `po/` | The translations, one `.po` file per language, and `glimt.pot`, the template for a new one |
| `themes/` | The built-in themes |
| `assets/` | Icons, the desktop and AppStream files, the fonts and their licenses |
| `SECURITY.md` | How to report a vulnerability, and what counts as one |
| `docs/` | `RELEASING.md` (the release runbook), the man page `glimt.1`, `screenshots/`, and `architecture/`: diagrams of the code (update them when what they name changes) |
| `examples/formats/` | Added formats: desktop files and their scripts |
| `examples/tools/` | Tools: desktop files and their scripts, and `test-model.py`, a stand-in model |
| `flatpak/` | The Flatpak manifest, and `cargo-sources.json`, the crates it builds from offline |
| `tools/check.sh` | Runs the checks before a commit in Docker |
| `tools/metrics.sh` | Prints the size of AGENTS.md, source_rules, the comments, the long functions and files, and the lines added and removed, as a table for each tag given, for the release note |
| `tools/mutants.sh` | Runs cargo-mutants in Docker on the code that decides about the user's files, or on the files named |
| `tools/sbom.py` | Writes `sbom.cdx.json` and `THIRD-PARTY-LICENSES.txt` |
| `tools/flatpak-sources.py` | Writes `flatpak/cargo-sources.json` from `Cargo.lock` |
| `tools/package-smoke.sh` | The release workflow's smoke test of the AppImage and the Flatpak bundle |
| `tools/pot.py` | Writes `po/glimt.pot` from `po/no_nb.po` |
| `tools/flathub-manifest.py` | Writes the Flathub repository's manifest for a release tag |
| `tools/release-tests/` | `run.sh` builds this and the last release in Docker; `tests.sh` checks them under Xvfb |
| `tools/screenshots/` | `run.sh` makes `docs/screenshots/` of generated pictures, and `pictures.sh FOLDER` makes those pictures in a new or empty folder, for a test or a screenshot that needs them |

### Within a file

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

Comments say why, or what a reader cannot see from the code. They are written for someone new
to the code, in plain English prose: whole sentences with a subject and a verb, with the
articles kept, and one thought to a sentence. Many older comments use a clipped style, where a
semicolon or colon joins a fragment (`…; None for no search.`) and punctuation stands in for
"because", "when" and "so". New and changed comments do not. An older comment is rewritten in
the new style when the code it describes changes, not on its own.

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

The doc comment of a function starts with what the function does. When its name does not make
the result plain, a sentence starting with "Returns" says what it gives back, and when it gives
back `None`. Comments fit 100 columns (`source_rules::comments_fit_the_width`).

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

Older names that broke this were renamed in 0.74.0.
`source_rules::retired_names_stay_gone` keeps them out of the code; its list gives each old
name with the one that took its place. `Action` variants and the names in `src/frozen-1.0.txt` keep
their names, or change only through a table of old names, as *Frozen in 1.x* says.

A function is at most 120 lines outside the tests (`source_rules::functions_stay_short`). A
longer one is split into functions named for what each part does, beside it or in the module
of that part. The exceptions are the tables with one arm per action (`Action::english`,
`Action::icon`, `Action::target`, `App::run`). Their arms stay a few lines long, and a longer
arm becomes a method.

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
  file_ops.rs's tests. It gets an entry in `contract_ops()` that says what it does to the
  contract's folder and what must hold afterwards (the file, its sidecar, its stars, held back
  while other work changes its files), and its function is listed under that entry's name in
  `IN_CONTRACT`. `every_file_operation_is_in_the_contract` fails until the function is there,
  or in `OUTSIDE` with the reason it is not, and also when a name in `IN_CONTRACT` has no entry
  in `contract_ops()`. Its function starts a job log (`JobLog::start`, through one of the
  `start_…` functions of `journal`), so that a kill halfway leaves no marks, stars or collection
  entries at the old names, or `KEEPS_NO_JOB_LOG` says why it needs none
  (`every_operation_in_the_contract_keeps_a_job_log`). An operation that leaves an Undo takes
  `undo_on_the_way` when it starts and hands the token on with its Undo (`ReportedUndo::New`,
  `RenameOutcome`), and the window sets a new Undo only through `FileOperations::set_new_undo`,
  which takes the token. So Ctrl+Z waits until the Undo is in place, and the types hold it. The
  rest of an Undo that Ctrl+Z itself took and could not finish is kept through `keep_remainder`,
  which needs no token, as nothing waits for it.
- **State for a feature:** a field in the struct of the part it belongs to (`self.slideshow`,
  `self.folder`, `self.file_operations`, …), or a struct of its own in the feature's module,
  held by one field in `App`. Never loose fields in `App` (`source_rules::app_stays_small`).
  The parts' fields are private: other modules call their methods, named for what they do
  (`self.slideshow.toggle_pause()`, `self.panel.is_hidden()`), and never write their fields.
  `source_rules::parts_keep_their_fields` checks every part of `App`, `self.folder` and
  `self.list` among them: each struct of the crate that a field of `App` holds, so a new part
  is checked without being listed.
- **Background work:** start a thread with `threads::spawn` (clippy.toml refuses
  `std::thread::spawn` and `thread::Builder::spawn`), send the result over a channel stored in `App` as a
  `Receiving<T>` (never a bare `Option<Receiver>`), and take it in `update` with `take`, `next`
  or `wait`, which also tell, once, when the thread is gone. A pool's workers judge a
  job by its file, never by its place in the list, which a listing moves while the jobs wait
  (`source_rules::worker_pools_judge_jobs_by_their_files`). An answer that the window
  must still act on (a report, a path looked up, a file saved) goes through a
  `threads::AnswerSender`, whose answer keeps the busy pointer on until the window has handled
  it, so the window never sees no work running in between
  (`source_rules::answers_keep_the_busy_pointer`). egui takes clipboard and
  other output only during a frame, so hand results to the UI thread instead of calling the
  context from a worker. A mutex is locked only with `threads::lock_even_if_poisoned` (clippy
  refuses `Mutex::lock`), because a panic that `catch_panic` caught may have poisoned it. Do
  not hold a lock across a `catch_panic`, a channel send or a wait
  (`source_rules::locks_are_never_held_across_a_wait`). Two windows share only the files that
  `file_io::edit_shared` writes, and the socket. A thread that nobody waits for, and every
  worker pool, makes each look at or read of the user's files through the gate,
  `listing::ReadsFirst` (`before_work_nobody_waits_for`), which on a share waits for the
  images the window waits for, as a share such as gvfs serves one call at a time
  (`source_rules::background_reads_on_a_share_go_through_the_gate`). The wait comes before the
  first read, also inside every function the thread calls.
- **A new way to show the list** (such as the grid in the image area, G) gets what every view
  of the list needs. The first grid missed these through five audit rounds:
  - its form from `file_list`'s parameters, never from the settings inside the functions that
    draw it, because two views can be drawn at once
    (`the_list_is_drawn_in_the_form_its_caller_asks`);
  - its keys read only while no dialog is open and no text field has the focus (`typing` in
    `read_keys`), and before the shortcut that would take them;
  - a screen reader's text: each row or cell through `speak_item`, and the shown image read
    out with `speak_image` when the view takes the image area's place
    (`every_clickable_widget_drawn_by_hand_speaks`);
  - a menu item shown ticked when choosing it would turn the view off, and not otherwise;
  - the notices drawn over it, as over the image;
  - drag and drop, the rubber band and the scroll to the shown image (`Panel::start_frame`)
    handled once per frame, whichever views are drawn;
  - a double-click or key that opens a file opens the one clicked, also with Ctrl or Shift;
  - a check in `tests.sh` for each of these, which compares with a screen at rest
    (`settled`), not with a shot taken while thumbnails are still coming in.
- **State indexed into the file list** (a `usize` or a set of them that means "this file")
  goes into `List` (list.rs), never into `App`. A new list is a new `List`, so such state
  cannot outlive the list it was made for. What should follow a file to the new list is carried
  over in `List::replacing` (the selection by name and identity, the panes and the last slide
  by name) and `replace_list` (the decoded images and the decodes on their way, by name, each
  checked against the file it finds), so a name that another file has taken since keeps nothing
  of the file it held. `List::replacing` and `List::remove` name every field, so a new one does
  not compile until it is given its fate in both. New code that keeps a file past the frame it
  was found in (across a wait, a thread, a listing) carries the file's name and identity
  (`list::FileId`, found again with `List::places_of`, or `PickedFiles`, `ListedFile`), never its
  place in the list: places went stale in #285, in `Targets` and in 0.105's lost keyword edit.
- **A command-line option or `--remote` command** (asked for first, as it is frozen): its line
  in `START_OPTIONS` or `COMMANDS`, its reading in `Start::parse` or `remote_command`, its name
  at the end of `src/frozen-1.0.txt`, the man page `docs/glimt.1`, and the help.
- **A user-visible change** gets a line under `[Unreleased]` in `CHANGELOG.md`, in its own
  commit. A line about behaviour is written from the paths the change was checked against,
  each case as the code does it, no more and no less (0.110's line about `--wait` took three
  audit rounds: it said too little, then too much).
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
  and each new call is refused there. Only the
  ways in that `ShownText`'s doc lists make one: a translated text, a name or path, a number,
  a text read from a file (`from_file_text_on_one_line` where it shows on one line,
  `from_file_text` where a panel shows it whole), and `ShownText::untranslated` for a text
  that has none, such as "…" or a key's name. A placeholder of `tf!` takes a `Shown`: a
  `ShownText`, a number or an error type (`std::io::Error`, `StepError`), never a `String` or
  a `str`. A function whose error reaches the user returns its cause as a `ShownText`, never
  a `String`: a library's error through `ShownText::of_error`, a program's or a library's
  message through `of_message` (both write line breaks and marks of direction as escapes),
  and a cause with no words of its own through `untranslated!` (a name or a program joined to
  the system's or a library's error, `"{name}: {e}"`, or a command line to type), which fills
  its `{name}`s as `tf!` does and is for causes only, never for words of the interface. A
  cause with English words of its own is a `tf!`, unless code reads those words, as scripts
  read `--remote`'s answers, where it stays English. New code never reads text meant for the
  user to decide anything: the reason is a type, and the text is made from it, as
  `decode::DecodeError` carries a decode's reason beside its cause (#338). A file's
  or folder's name or path in it, or in a label, goes through
  `format::escaped_name` (or `App::name`, `file_io::shown_path`, which use it), which writes
  line breaks and marks of direction as escapes, so a planted name cannot add lines of its own
  to a question. `display()` is used nowhere; a path's text for another use is its
  `to_string_lossy`, which never reaches text for the user, also through a `let`, a `format!`
  or a function that returns it (`source_rules::names_are_shown_through_one_function`). What
  reaches the user is one list, `source_rules::texts_for_the_user`, which every check that asks
  so reads: a widget, a `tf!`, a notice, a failure, a screen reader, the title, a print, an
  error returned, and every function of the crate that tells the user what it is given, found
  in the code by what it takes and where it passes it on.
- **A notice** (the message over the image) is given with `self.notice.give(text)` and taken
  away with `self.notice.clear()`, never assigned. That way each notice gets a new number, by
  which a screen reader knows that the same text was given again
  (`source_rules::notices_are_given_through_their_setter`). Something that went wrong or was
  refused is a `view::Failure`, given with `self.notice.give_error(failure)`, or from a thread
  with `NoticeSender::send_error`, and is drawn with a red stripe and a warning sign. A function
  that words a failure returns a `Failure` (`Failure::from(text)`, or `Failure::because(heading,
  cause)`, whose cause is drawn smaller under it), never a `String`: only the setters of errors
  take a `Failure`, so a caller cannot give it as an ordinary notice. A `Failure` becomes a
  text again only as a `String` (`Failure::answer_text`, for `--remote … --wait`), which no
  notice and no `tf!` takes. A text of an error that is not yet a `Failure` is found by its
  words (`source_rules::errors_are_not_given_as_ordinary_notices`).
- **Non-trivial logic** (a parser, a loop with edge cases) gets one small `#[test]` that fails
  if it breaks. Tests clean up the files they create, under temporary names of their own
  (`source_rules::tests_use_temporary_names_of_their_own`).
- **A parser of file contents** also gets a `survives_broken_*` test that feeds it
  `crate::support::test_support::broken(sample)`: 2,000 damaged forms of a good input in every
  run, and five million every Sunday (`.github/workflows/parsers.yml`, `GLIMT_FUZZ`). Each
  file that reads outside text (a file read whole, a program's output, a line from the socket)
  has such a test of its own, or names the test that feeds its parser elsewhere in a comment
  on the read (`source_rules::outside_text_is_read_by_parsers_fed_broken_input`).
- **An XMP property** is read, taken out or changed only where `xmp_packet::top_level_properties`
  finds it, at the top of a Description, never by a search of the packet for its name, which
  also finds another document's inside xmpMM:Pantry
  (`source_rules::xmp_properties_are_found_at_the_top_level`, which finds such a search in
  every spelling: a method of `str` or a slice, a window compared, `memmem`, and a function
  that passes its own parameter on to one of these). Every walk over a packet passes over
  comments, CDATA sections and processing instructions through
  `xmp_packet::not_element_length`, also the reading of its namespace declarations
  (`source_rules::packet_walks_pass_over_markup_that_is_no_element`).
- **Touching the disk or starting a program** goes through one function each, and
  `clippy.toml` (`disallowed-methods`) refuses the raw calls, so `cargo clippy` fails on a
  bypass:
  - read a file whole with `decode::read_limited` / `read_text` (a size cap, no pipe or device),
    and open one with `decode::open_regular` (no pipe or device);
  - read a line from a socket or a program with `decode::read_line_limited`, and copy from a
    reader with `decode::copy_limited`, each up to a bound, because a reader with no end would
    fill the memory (clippy refuses `read_line`, `read_until`, `lines`, `split`, `bytes` and
    `io::copy`);
  - decode an image only through `decode::from_decoder`, `from_memory` or `scaled`, which
    check `fits_decode_limit` before any pixels are made. What a decode reads whole, a file or
    a program's output, is held in a `decode::DecodeInput`, which takes it from the decodes'
    budget and counts it beside the pixels: a file before it is read (`DecodeInput::read`),
    ffmpeg's frame, capped by the box shown, before ffmpeg starts (`DecodeInput::reserve`), and
    an added format's image as its program writes it (`DecodeInput::grow_to`), so that no
    program holds more of the budget than it has written. `from_memory` and `scaled` refuse bytes
    that no `DecodeInput` of their thread holds, and `from_decoder` a decoder over a `Cursor`
    while the thread holds no counted input. A file of an image read whole for anything else,
    its metadata or a copy, is read in a decode job (`start_decode_job`): there `read_limited`
    and `image_reader` (whose JPEG decoder reads the file whole) count it until the job ends,
    and outside one they refuse an image's file;
  - write a file whole or not at all:
    - a new file with `file_io::create_file`;
    - a file of the user's (a copy saved over one, a sidecar) with `replace_what_was_read`, or
      `replace_what_was_read_with` for a step before its rename (Save As sets the replaced
      file's sidecar aside there), each given the fingerprint of the file read or asked about.
      It is written only while the name still holds that file, so another program's change
      after the read is never lost, and a name that held nothing gets no file put there since.
      When the name is a symbolic link, it replaces the link itself, not the file the link
      points to, and it refuses a read-only file. The replace without a look,
      `replace_name_with`, is file_io's own (`replace_name` in the tests);
    - Glimt's own files with `replace_file` or `write_atomic`, which follow a symbolic link and
      write its target (`source_rules::only_glimts_own_files_are_written_through_links` lists
      where these are used);
    - a file that several windows share with `file_io::edit_shared`, which locks, reads,
      changes and writes it as one step (clippy refuses `file_lock` elsewhere);
  - open a lock file and wait for its lock with `file_io::open_and_lock`, and lock a file
    without waiting (a plan of Rename Many, a log of Move) with `open_if_unlocked`. Both open
    it for writing, which a flock on NFS needs, and never truncate it, follow a link or wait on
    a pipe planted in its place (clippy refuses `File`'s `lock`, `try_lock` and their shared
    forms, and `libc::flock`, `lockf` and `fcntl`);
  - work in a folder that other users can write (a trash at a disk's top) through the folder
    opened, with `file_io::open_folder_not_through_link` and `path_through`. Such a path,
    `/proc/self/fd/N/…`, is used only in file_io and the trash, which show every path with
    `file_io::shown_path`, by the folder's own name, and the mount table is asked about it by
    that name too (`source_rules::paths_through_a_descriptor_are_shown_by_their_names`);
  - change a file the user picked in the list (its sidecar, marks, a delete, a rename, a
    tool) only through a `file_io::ListedFile` (`App::listed_file`), checked with
    `ListedFile::check` right before the change, in the thread that makes it, so that a name
    another window or program has given another file since the listing is left alone.
    `ListedFile::new` takes a `list::ListedIdentity`, a row that only the list makes, with the
    row's path and identity together (`List::listed_identity`, `List::listed_file`), and no path
    of its caller's. The list's rows are what the window opened and listed: what gives a list
    rows of its caller's (`List::replacing`, `List::rename`, `App::replace_files`), or tells that
    a listing checked them (`List::set_unchecked_entries`, `List::note_listed_whole`), is the
    model's own (`pub(in crate::model)`), and a saved list's rows (`App::take_saved_list`) are
    entries that no listing has checked. An edit of the info panel is made by
    `ListedFile::read_for_an_edit` from the `file_io::IdentityRead` that its read looked up
    before the read, with the path it looked at, judged by the list's row of that path: the row
    of another path makes no file of it, and the panel reads the file again when it is shown.
    `ListedFile::settled_on` refuses another path's row too. A file that no list knows (a
    Lightroom catalog's photo, a file an Undo put back) is given by its path alone only
    through `ListedFile::not_from_the_list`, which names its reason (`Unlisted`). A `ListedFile`
    of an entry no listing has checked yet (a saved list's row, a collection's entry,
    `ListedAs::UncheckedEntry`) passes no check. What the list knows of an edit's entries is
    asked when the edit is saved (`write_sidecars`), never a judgement made when it was read;
  - rename with `file_io::rename_never_over` (never over a file), move with `move_never_over` and
    copy with `copy_never_over` (never `std::fs::copy`). A copy leaves its source, so it takes no
    proof of the name it copies and renames nothing that a later step counts on. A rename and a
    move return a `#[must_use] file_io::Renamed`, which is handed to its folder's sync. A rename that a later step counts on (an unlink, a
    plan removed) is first made lasting with `renamed.sync_folder_of`, which syncs its folder,
    or taken into a `file_io::PendingSync` (`pending.add`), whose `into_syncs` gives the
    `FolderSyncs` that syncs each folder of the batch once. A rename that nothing after it counts on says so in the code, with
    `renamed.stands_alone(StandsAlone::…)` and its reason. `write_beside` and `move_never_over`'s move
    to another disk sync themselves; a plain copy and a thumbnail
    (`write_beside_without_folder_sync`) do not, as nothing counts on them.
    `source_rules::renames_that_later_steps_count_on_are_synced` holds what the type cannot (a
    `Renamed` dropped with `let _ =`, a batch never ended with `into_syncs`) and lists what
    stands alone outside the type: the ways that hand their `Renamed` to their callers, and the
    thumbnail's raw rename. A name is never removed on the belief that another name still
    holds the file, as a share that lost its answer still shows a removed name from its cache:
    a step that failed is undone unless `file_io::may_have_been_done` says it may have been done, a
    name linked by `rename_never_over` is taken back only when `unlink_was_refused` says the
    unlink surely removed nothing (an unknown error keeps both names), and a second name goes
    only through the `file_io::SameFile` that `file_io::same_file_by_opening` returns
    (`SameFile::remove_second_name`, `source_rules::no_name_is_removed_on_a_cached_look`). Whether a failed step was done is
    judged only by its error in `may_have_been_done` and by the names in `done_after_all`,
    whose rename `rename_never_over` looks at its file right before it and is not tried when
    that look fails. So the steps of file_io (`rename_never_over`, `move_never_over`, `copy_never_over`,
    `move_never_over_until_stopped`, `copy_never_over_until_stopped` with the `take_its_name`
    and `take_back` of the `file_io::CopyMade` it returns, `put_file_back`, and
    `journal::rename_step`) return a
    `file_io::StepError`, whose number and kind only file_io sees: a caller asks it
    (`may_have_been_done`, `found_nothing`, `is_name_taken`, `crosses_devices`,
    `is_interrupted`, `is_name_too_long`, and `where_the_file_is`, which looks at both names),
    and a new question is a new method there. Passed on as an `std::io::Error`, it has no
    number and no kind of a lost answer, and `may_have_been_done` still judges it by the error
    inside. What the type cannot hold is checked: no code outside file_io names an error number
    that `may_have_been_done` judges by, as a plain unlink's error is no `StepError`, and no
    function outside file_io that calls a step, or is given a `StepError`, a `Restoring` or an
    `std::io::Error`, looks at a name with `is_surely_gone`, `is_surely_there` or
    `is_followed_to`. A look it needs for something else goes in a function of its own
    (`source_rules::steps_are_judged_done_in_one_place`);
  - delete, trash, move, rename or replace a user's file only after a look that it is still
    the file picked or read. Files picked before a wait (a question, a prompt, the file
    chooser) are carried as `file_io::PickedFiles`, whose fingerprints are taken in the
    background while the user waits, and the act's thread checks each file with
    `still_the_one_picked` just before it acts. Each act takes the name it changes as the
    `file_io::Checked` that look returns, or that a maker naming its reason makes from a token
    that only the module of that reason makes (`Checked::sidecar_found` from
    `xmp::FoundSidecar`, which xmp makes for a sidecar it finds beside its photo, or by name for
    a photo given as the `Checked` of its look, `step_of_a_plan` from `journal::PlanStep`,
    `in_the_trash` from `trash::InTheTrash`, `put_aside` from the `file_io::PutAside` of
    `put_aside`, `noted_aside` from `journal::NotedAside`, `old_marks_file` from
    `marks::OldMarksFile`), or that file_io
    hands its caller for a name it made itself (`write_beside`'s temporary name).
    A file is deleted for good only with `file_io::remove_checked`. A name picked to save at
    carries the fingerprint of the file there, and is written with
    `file_io::write_picked_name`. Glimt's own files are removed with `file_io::remove_own`,
    which takes a `config::OwnPath` that only config.rs makes, in the functions that name those
    files, or by a raw call whose `#[allow]` reason starts with "Glimt's own:", which a row of
    `source_rules::ALLOWED_RAW_CALLS` holds. The types hold this, and no source check reads
    it: each act takes a `Checked`, Rename Many takes the `PickedFingerprints`, and a file of
    the user's is replaced only through a form that is given what was read or asked about. A
    review still looks for what the types let through: a `PickedFiles` or a fingerprint taken
    right at the act, which any look then passes, `ListedFile::moved_to` and
    `App::rename_in_list`, which keep what the list knew of a file at the new name a job of the
    window reported (Rename Many's waiting writes, the info panel's edit after a Move, a Move in
    a collection, the shown file of a rename), so that a file the list knows by no identity
    passes with no look at any name given there, `List::forget_identities`, by which the list
    knows the files that Glimt wrote anew (`App::files_changed`) by no identity until the next
    listing, so that they pass with no look, `ListedFile::not_from_the_list`, whose places
    `source_rules::a_path_alone_is_given_only_where_no_list_knows_the_file` holds, the
    `model::folder::Folder` given to `List::listed_identity` and `List::listed_file`, whose
    folder open the row's name is joined to, which is the window's own and follows a folder that
    a job of the window renamed (`Folder::dir_renamed`; `Folder::new` opens none), file_io
    itself, which builds `Checked`, and the module of each token (xmp, the
    trash, journal, marks), which makes its own, and Rename
    Many's plan: `journal::start_journal_with_marks` takes any renames, and
    `Journal::rename_step`, `journal::undo` and `journal::finish` carry them out with a
    `PlanStep` that journal makes, whose callers today are the plan's own (closed by Rename
    Many's plan core, 0.117). A job log, a plan
    of Rename Many or a folder of the old logs found without one goes only through
    `file_io::remove_job_log`, which takes its path as a `job_log::JobLogPath`, which only
    job_log makes (`JobLog::start`, and the start's readers of the `job_log::JobsFolder` that
    `jobs_dir` gives), so that no file of the user's goes as a log, and a `job_log::Sure` that
    only a sure answer (`job_log::AtStart`) makes, so a start that cannot tell keeps the log.
    The types hold which path goes, and no source check reads that: `remove_own` takes no log,
    and a raw removal needs a row of `ALLOWED_RAW_CALLS`. Where the `Sure` is made and
    `remove_job_log` is called (job_log and journal only) is still held by
    `source_rules::a_running_jobs_log_goes_only_through_the_end_of_its_job`, as `Sure::of`
    takes any answer. A review still looks for what the types let through: a new function of
    config.rs that names the folder of the logs or a log as an `OwnPath`, which `remove_own`
    then removes without its `Sure`, a new function of job_log that makes a `JobsFolder` or a
    `JobLogPath` of any path, and file_io itself, whose private `remove_own_path` takes any
    path;
  - ask whether a name is there with `file_io::is_surely_gone` or `is_surely_there` (or
    `is_followed_to` for a file that a record says was moved there: only NotFound leaves its
    marks behind, and a failed look keeps them with it and is told), whether
    it is a file or a folder with `is_surely_file` or `is_surely_dir`, and whether it is a link
    with `is_link`, never with `exists()`, `Path::is_file`, `Path::is_dir`,
    `metadata(…).is_err()`, `.is_ok()`, `let Ok(m) = metadata(…) else`, a `matches!` over a
    look, or a look at the metadata asked its kind without passing its error on with `?` (such
    as `.is_ok_and(|m| m.is_dir())`), which take a share that dropped for a moment for a file
    that is gone. Only NotFound means gone (`source_rules::gone_means_not_found`, which reads a
    `Look` folded into a yes or no; clippy.toml refuses the raw looks). Any other look at a name, for its kind or a value
    such as its size or time, is `file_io::look_at` (the name itself) or `look_through`
    (through a link), which answer a `file_io::Look`: `Gone` (NotFound), `There` with what the
    look read, or `CannotTell` with its error. Its `metadata()` gives a value of the file. A
    match on it names each answer, never `_ =>` or `let Look::There(…) else`. clippy.toml refuses
    the raw looks (`std::fs::metadata`, `symlink_metadata`, and `Path`'s `metadata`,
    `symlink_metadata`, `exists`, `try_exists`, `is_file`, `is_dir` and `is_symlink`) outside
    `file_io::look`. A look at a file already open is `file_io::look_at_open`, a look at an entry
    of a folder read is `look_at_entry`, and an entry's kind alone, which needs no look at the
    name, is `entry_kind`. Each answers a `Look` too, and clippy.toml refuses the raw calls
    (`File::metadata`, `DirEntry::metadata` and `DirEntry::file_type`);
  - start one of Glimt's own programs with `external::command` or `stoppable_command` (inside
    a Flatpak's sandbox), and one of the user's with `host_command` or `stoppable_host_command`
    (on the host). Wait for it only with `run_limited`, `short_output_of`, `output_of` or a
    `Watchdog`, never with `.output()` or `.status()`;
  - make a copy of the shown image from `App::shown_copy`, and save it with
    `save::save_copy_with_sidecar`.

  Every file, folder name, sidecar, collection, `.lrcat` and socket message is untrusted: what
  is read from it has a size cap, a path taken from it is checked to stay where it should, and a
  program is given it as an argument, never as part of a shell script's text (SECURITY.md).
  A value or name written on a line of Glimt's own files is left out by its writer when
  `config::fits_on_a_line` refuses it, as its second line would be read as another entry (a
  theme file's name once set `delete_to_trash=false`). The settings write such a value as its
  default. `config::tests::every_file_of_lines_keeps_line_breaks_out` fails on a file Glimt
  owns until it names the test of its writer, or why no value of it can break a line.

  `clippy.toml` has the whole list, each call with the way to use instead. A place that must do
  otherwise gets `#[allow(clippy::disallowed_methods)]` on the one statement (or arm of a
  `match`) that makes the raw call, never on the whole function, so that a raw call added beside
  it needs an allow of its own. Its reason goes on the same line or the next, and a row in
  `source_rules::ALLOWED_RAW_CALLS` names its function and gives the same reason. There is one
  row for each such allow outside the tests, and `raw_calls_are_allowed_only_where_listed`
  fails on an allow without its row, also in a function that is listed already, and on an
  allow that stands on a whole function. A new row is a new exception, which the maintainer
  approves (*What an agent decides, and what it asks*).
- **A shortcut with a known limit** (work in the UI thread, a whole file rewritten) gets a
  comment `shortcut: <the limit>; <when to do more>`, so the next reader knows it was chosen.
  A change to the code it names rewrites or removes it, so that it never names a limit that is
  gone or a way out that was turned down.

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
  types are a guess (`source_rules::foreign_functions_come_from_libc`).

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

## What must be fixed, and when

Audits always find more; this is the bar their findings are ranked against, so a release is
not spent polishing whatever the last one dug up. Seven early releases had 264 fixes for 30
features, a third of them fixes of fixes, none reported by a user.

- **Must fix** — blocks a release, and is the only reason for a dot release:
  - a user's file lost, changed or written over wrongly, or its metadata (sidecar, marks and
    stars, collection entry) lost or put on another file;
  - a crash, or a window or operation that hangs, in normal use;
  - a wrong result in normal use: another file shown, saved, moved or deleted than the one
    meant, a feature that does not do what it says;
  - a security hole with a realistic way in: a file or folder that came with a download,
    another user on the computer, a program that can reach Glimt's socket.
- **Should fix** — goes into the next minor release: slowness at the scale in *Goals* (500,000
  files), a risky piece of logic without its check, debt that makes the next bug of a known
  kind likely (see the classes in *How to add things*).
- **Hardening** — never in a dot release: what needs something planted in Glimt's own
  folders, a deliberate race between two windows at the same moment, scale far past the goals,
  or a stalled share that only delays. Noted as a GitHub issue labelled `hardening`, where it
  waits (*Hardening waits for a reason*).

An audit or review ranks each finding against this bar and says why; one it cannot place is
should fix.

### Hardening waits for a reason

A hardening issue goes into a release only for one of two reasons: a user in ordinary use can
meet it, and then it is ranked again as must or should fix, or a fix of its class at the root
(*Fix the root, once*) closes it on the way. Otherwise it waits, also when a release has room
for it. A release is never made of hardening issues alone. Its audit reads only hardening code,
finds more hardening in it, and those findings become the next release: 0.97.0 and 0.99.0 were
spent this way, and nearly none of their issues came from a user.

### Limits that are decided, not chased

Some questions have no sure answer, such as which card is in the reader after a restart, or
whether a rename went through when a share lost its answer. A guess for each finding (a path, a
serial number, a UUID, a boot id) closes that finding and opens the next one, and the edge only
moves. Such a question gets a limit that the maintainer decides: what Glimt does when it cannot
tell, chosen so that no file or mark is lost or put on another file. Glimt then keeps both
names, keeps the log, lets the marks wait for a later start, and tells the user. The limit is
written in a `shortcut:` comment where the code decides it, and as a line in the list below.

An audit does not report a case that a listed limit covers. A finding that shows the limit
itself loses a file or a mark, or puts one on another file, is a must fix of the limit. A new
limit, or a change to one, is the maintainer's to decide (*What an agent decides, and what it
asks*).

The limits decided:

- All windows that run at once are one version of Glimt. A race between two versions is not
  chased.
- After a restart, a card whose volume cannot be read (in the Flatpak, or when its entry in
  `/dev/disk/by-uuid` cannot be read) is told apart by its device alone. The number the kernel
  gave it when it was put in holds only until the restart.
- In the same boot, a card or stick that cannot be told from the one a job cut short worked on
  (a card cloned with `dd`, a second ext4 stick in the Flatpak) is not taken for it. The job's
  marks wait until the right one is back.
- Where a rename is made as a hard link and an unlink, as on a file system without
  RENAME_NOREPLACE (NFSv3, or FAT, NTFS and exFAT through FUSE), a hard link that another program
  makes at the new name between Glimt's look and its link counts as the rename done. Both names
  are then one file, so nothing is lost.
- On NFS, the attribute cache can make Glimt refuse once to write a sidecar or collection that
  nobody changed, as changed after its read. The next edit takes a new look and goes through.
- When Glimt is killed between the end of a Rename Many's renames and the removal of its plan,
  which waits until the window has followed them, the next start gives each photo again the
  marks and stars it had at its old name when the job began, or when a start's Finish of it
  began, and then follows them. A mark changed at a photo's old name while its Rename Many, or
  that Finish, ran is lost then. Until the plan goes, its files refuse every change, mark and
  star.
- When two windows change one collection's order within the moment before the other's watcher
  has listed it, the later Move or Sort puts every entry it lists in its own order. No entry is
  lost: `collections::reorder` keeps every entry the file holds and changes only their order.
- When a job log that a kill left names a share that stopped answering, the start's look at it
  waits for that share with the busy pointer shown, and `--remote … --wait` answers at its
  client's time limit. The files that the logs found at that start name wait too: a rename,
  move, delete, turn saved, mark or star on one, or a copy, move, rename, save or new folder that
  would take one of their names, is refused until the window has followed the logs the start
  decided, and for the rest of the session for the names that a log keeps for a later start. A
  crop, Export Frames or Copy for Sharing takes such a name for one already taken. Keywords and
  comments are still written, to the sidecar beside the file. Nothing is lost: the log and the
  marks it holds are kept until the look gets a sure answer.

### Fix the root, once, and right the first time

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

A test or a `source_rules` check that fails when new code opens the class again is the fix only
where no type can hold the rule, and the commit says why. A check that reads the source as text
is slipped past by a spelling it does not know, and its gaps came back as findings in release
after release. A class that such a check holds today moves into a type as structural work in a
minor release, when its code is changed. A check goes only when the type closes every way
around it that the check caught. A way that needs a new `#[allow]` or a new exception counts as
closed, because the maintainer approves each one first (*What an agent decides, and what it
asks*). The lint `disallowed_methods` is at deny, which no `#[allow(warnings)]` reaches, and
`source_rules::raw_calls_are_allowed_only_where_listed` stops each new
`#[allow(clippy::disallowed_methods)]`, in the spellings it reads (*Errors, panics and
`unsafe`*), until the maintainer approves its row in `ALLOWED_RAW_CALLS`. For each other way,
write that way out and see that it no longer compiles.

So the number of text checks goes down over time, never up: a new `source_rules` check, or a
widening of one for a new rule, is asked for first (*What an agent decides, and what it asks*)
with the reason no type, lint (`clippy.toml`, `#[must_use]`) or module privacy can hold the
rule. A rule that names "the one place" for something is held by making the raw call private to
that place's module where Rust allows it, rather than by a list of homes.

A fix is right the first time when it closes every way in. Before the change, list each path
that reaches the code it guards (its callers, the actions and `--remote` commands that end
there, the background threads and the moments between a start and its answer) and check the
fix against each. One fix of a list that named a folder took three audit rounds, because the
first fix closed one way in and the next two were found by the audits.

A class is the reason the bug could happen, not the forms an audit listed. A fix that covers
only the listed forms (three kinds of chunk where the file can hold five) leaves the class
open. Where a class lives in how the system behaves when it runs (a share that answers wrongly,
a file written while it is read, a kill between two steps), no check of the source can catch
it. Its check is then a release test that makes the failure happen.

## Releases

The steps of a release, the release tests' list, the checks by hand and the packages are in
[docs/RELEASING.md](docs/RELEASING.md). These are the rules a release follows:

- **A minor release (X.Y.0)** gathers new features and structural work: one or two features at
  a time, each on its own branch, never a batch of them. One release shipped eleven new things
  and another eight, and the next releases were spent fixing them.
- **A dot release (X.Y.Z)** fixes only *must fix* bugs of the release before it, nothing else:
  no hardening, no refactoring, no feature. What else is found waits: a should fix for the next
  minor, and hardening until it has a reason (*Hardening waits for a reason*).
  A must fix still closes its whole class at the root, as *Fix the root, once* says: the
  should findings of the same class, which that one fix in the shared place also closes, go
  with it. Findings of other classes wait.
- **Audited before the tag, not after.** A release is tagged only when an audit of its own
  changes (everything since the last tag) finds nothing it must or should fix by the bar in
  *What must be fixed, and when*. What the audit finds is fixed on the release branch, and those
  fixes are audited again, until a round finds nothing. Hardening findings become issues
  instead. The audit reads the diff without the author's conclusions (another agent, or another
  session). When the audit ran after the tag, each release shipped the last round's fixes
  unaudited and the next release fixed them.
- **The release tests run on the very commit that gets the tag**
  (`tools/release-tests/run.sh`). A change after the run means a new run, also for a release on
  the same day as the last one.
- **Only the maintainer starts a release.** A branch may be pushed for CI at any time. `main`,
  a tag, a version bump and the website change only when the maintainer asks.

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

The window's logic (the list, the selection, file operations and what follows them) is tested
without a window: `crate::support::test_support::app_on(dir)` makes an `App` on
`egui::Context::default()` with settings of its own, listed, in milliseconds. A fix there gets
such a test, in the tests of the module the fix is in, not in main.rs
(`source_rules::tests_sit_beside_their_code`).

A share that drops for a moment, or whose file system lacks a way to rename, is played in a unit
test by `crate::support::test_support::SimulatedShare::over(dir)`. Its rules say what the share
answers to file_io's raw calls on the names in its folder, before the disk's answer or after it,
from every thread: a look that fails, from now on or once a step was done (a copy closed among
them); a step that is done and whose answer is lost; an unlink or a replace's rename that fails;
a rename that cannot be made in one step or by a link; a move that crosses to another disk; a
folder sync that fails; a folder counted as an NFS mount; a look at a file picked that gives no
answer; the look by which two names are told one file, failing alone; an open of a file to read
it that fails while a look still finds it; and a moment in which
another program acts, right before or after a copy opens its file, right after a copy found its
file still the one shown, or before a new file is locked. The test names each error number itself, and the share counts
the looks made. A rule that no call reached fails the test when the
share is dropped. A test whose rule guards a way the code must not take says so with
`take_rules_not_reached`. A record of what was done (`STEPS_AND_SYNCS`, `FOLDERS_SYNCED`) is no
rule, and stays a hook of file_io's own thread.

A kill between two steps of a job is played by `test_support::KilledJob`: the test runs its own
test binary again as a child process on a folder it made (`run_killed_at`), and the share there
kills the child with SIGKILL at a moment of the job (`SimulatedShare::kills_at`), right before or
after a call that changes the names. So no `Drop` runs, nothing unwinds, and the kernel lets go
of the locks, as at a real kill. A power cut is that kill and the loss of what was not made
lasting (`Stop::PowerCut`): the share writes down the names at each moment, and the test puts
the folder back, by hard links to the same inodes, as a power cut leaves it. The bytes of a job
log written after its last sync go. Of the changes of names, every one stays, or only those up
to the last sync of any folder (a disk with one journal, as ext4 and xfs), or only those each
of whose folders was synced after it, a rename between two folders only when both were
(`KeptNames::SyncedInEachFolder`). A rename is never done by half, so a disk that keeps one
folder's half of a rename without the other's is not played. The test then does what the next
start does, in its own process, and checks after every moment that no photo or sidecar is lost
or parted, that the marks are at the name each file ended at and on no other file, that the
start removed every log it was sure of, and that a second start changes nothing
(`assert_put_right`). Property tests make folders from a seed (`Case::generated`, with
`test_support::Seeded`, the xorshift of `broken`) and stop each job once, at a moment and in a
way the seed picks (`KilledJob::at_random_moments`). A failure names its seed, which
`GLIMT_FUZZ=1 GLIMT_FUZZ_SEED=S` runs again alone, and `GLIMT_FUZZ=N` runs N cases.

The tests themselves are tested by mutation: `tools/mutants.sh [FILE…]` runs cargo-mutants on the
code that decides about the user's files (job_decisions.rs, transfer_plan.rs, the steps of
file_io.rs and journal.rs, or the files named), and each mutant that survives gets a test that
catches it, or a reason it needs none that the maintainer reads before the release.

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

When behaviour changes on purpose, the existing test that holds it is changed to the new
behaviour, rather than a new test added beside it. A test or release-test section that fails
now and then, also only on CI's slower runners, is a bug of the test or of Glimt, never noise.
It waits for the event it needs, never for a time, and a longer wait, a retry or a looser
assertion is no fix. Its cause is found first: of the flaky tests of 0.99 to 0.101, two hid a
real bug in Glimt.

## What an agent decides, and what it asks

An agent decides on its own, within its task and these rules: the code, its tests and
comments, the names, the commits on its own branch, and how a finding ranks against *What must
be fixed, and when*.

It asks the maintainer before it:

- changes `main`, tags, bumps the version or changes the website (*Releases*); a branch of its
  own may be pushed for CI at any time;
- decides or changes a limit (*Limits that are decided, not chased*);
- weakens a check: removes or loosens an assertion, takes a line out of `src/frozen-1.0.txt`
  or `src/keys-1.0.txt`, raises a limit of the tests, changes `clippy.toml`, or adds an entry to
  a check's list of exceptions (`OUTSIDE`, a `source_rules` list, `#[allow(…)]`, a row of
  `ALLOWED_RAW_CALLS`, which every new `#[allow(clippy::disallowed_methods)]` needs). A new
  exception that the rules allow carries its reason, said again in the commit message;
- adds a new `source_rules` check or widens one to a new rule (*Fix the root*: a type, a lint
  or module privacy comes first);
- force-pushes, rewrites pushed history, or resets work it did not make;
- adds a dependency, a setting, a command-line option or a `--remote` command, because each is
  frozen once it is released; its name is checked against the frozen file's names of the same
  kind, so that one thing has one name before it is released (0.107 renamed six);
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
