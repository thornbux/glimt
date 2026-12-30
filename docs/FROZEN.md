# Frozen in 1.x

What Glimt promises its users' settings, scripts and files, and the tests that hold it.
[AGENTS.md](../AGENTS.md) says the rule (rule 4, *Frozen in 1.x*); this file says what it
covers.

What users' settings files, scripts and own files depend on is frozen from 1.0, through all of
1.x, and stays as it is until a 2.0: the command-line options, the `--remote` commands with
their answers and exit codes, the settings file's keys and values, the files Glimt owns, and
the desktop file formats of tools and added formats. Add to them; never take one away or change
what it means. A list of choices grows at its end only (`config::NAMED`). A setting that goes
out of use is still read, and ignored.

A setting's default is not frozen: a save writes every setting, so a new default reaches only those
whose settings file does not hold the setting, as when there is none yet or it was written by hand.
Nor are the words of notices, of `--help` and of the reasons on
standard error, which are for people to read.

Before 1.0 the maintainer may still take a name or format away that should not go into 1.0. The
tests below hold the names until then too, so such a change takes its line out of the frozen file,
and an agent asks before it does (AGENTS.md, *What an agent decides, and what it asks*). A file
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
  the other's change. A plan of Rename Many and a delete log are each locked as the file
  itself, which tells one still running from one cut short. Every lock is a flock
  (`lock_kind` lines, for a lock file of `file_io::open_and_lock` and for a job log, which a
  plan of `journal::start_journal` and a delete log of `delete_log_in` each are): a lock
  of another kind (fcntl) would keep every name and
  exclude nothing. The folders of the logs of Glimt 0.92 and older (`renames/`, `moves/` and
  `deletes/`, with their lists beside them) were taken out in 0.95, which no longer reads them;
- the words of a job log (`job_record` lines, from `job_log::HEADER`, `VERSION`, `JOB_KINDS`
  and `RECORD_KINDS`), and the kind of its lock (`lock_kind job log`, of `JobLog::start`). A
  new kind is one that older releases pass over: `via` (0.119), the hidden name of a Rename
  Folder to another case, which a start of 0.118 or older leaves the folder at;
- the words of the groups in the sharing file (`sharing` lines, `Group::key`), and the names
  of the single tags and parts it holds (`sharing_tag` lines, from
  `shared_copy::names_of_single_tags`): each EXIF tag's name, one of each form a tag or part
  without a name of its own gets ("Image 0x…", "JPEG APP…", "PNG chunk …"), and the parts'
  names.
- the words of a search (`search_term` lines, from `search::PREFIXES` and `search::OPERATORS`,
  which the parser reads): `exif:`, `re:`, `mark:`, `stars:` and `date:`, and `-`, `|`, `(`
  and `)`. Their meaning is frozen with them: `exif:` searches the keywords and comments too,
  `stars:N` finds N stars or more (with `read_xmp_stars` also those a file holds itself), and
  `mark:N` finds mark N exactly.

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

The frozen file does not pin the following, and tests hold only some of it, so they are kept by
hand:

- what the commands print: a path of `current`, `selection` and `select` ends with a NUL byte, and
  `--action-list` prints a name, a tab and the English label on each line;
- the exit codes of a start: 2 for options that Glimt does not take, 1 for an `--action-list` that
  cannot be written, and 143 after a third SIGTERM or SIGHUP;
- the lists Glimt opens: Geeqie's `.gqv`, and `.txt`, `.m3u` and `.m3u8` with a path to a line and
  `#` for comments;
- a sidecar's name, the photo's whole name with `.xmp` after it;
- a theme's file, `NAME.theme`, with its colours as `#rrggbb`;
- `GLIMT_FORMAT_MEMORY_MB`, which an added format's program finds its memory limit in, and the
  folders `glimt/tools` and `glimt/formats` in `$XDG_DATA_DIRS`, read after the user's own;
- the formats inside the files Glimt owns: `key=value` read by name, the marks file's
  `bits\tstars\tpath` (bit 128 since 0.132: the user took the stars off, whatever the file
  holds), the keyword tree's `A|B|C`, a path to a line, and the update check's
  `last_update_check` (YYYY-MM-DD, UTC) and `dismissed_update_version` (X.Y.Z);
- the website's `https://glimt.pario.no/release.json`, `{"version": "X.Y.Z"}`, which the
  update check of every released Glimt since 0.118.0 reads, so the website keeps its place and
  its field;
- the reserved `%` codes of `Exec`, which the manual names.

Glimt 0.96.0 dropped every old name that 0.74.0 to 0.80.0 had renamed (the settings' and window
state's keys, the actions, `--remote prev`, a theme, the folders `plugins` and `decoders` and
the header `[Glimt Decoder]`). Glimt 0.107.0 renamed a few more before 1.0 (`sort=date`,
`show_subfolders`, `remember_dir`, the state's `last_dir` and the action `ThumbnailGrid`), and
the release after 0.142.0 one more (`xmp_stars`), and 1.0.0 the last five (`enlarge`,
`desktop_profile`, `new_sidecars`, `sort_move` and `layout_names`): each is read once, by
`config::old_names_mapped` and `parse_last_folder`, so that no user loses a choice in the
upgrade, and written only under its new name. From 1.0 on, a frozen name that misleads its
reader is renamed only through a table of old names, one for each kind of name, beside the code
that reads it. The first rename of a kind adds its table, and with it:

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
