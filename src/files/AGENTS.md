# The disk and its proofs

The rules for code that touches the disk or starts a program, wherever that code is (most of it
is here, in `src/files/`). They hold [AGENTS.md](../../AGENTS.md)'s rules 1, 3 and 8: a user's
file is never lost or written over wrongly, every file and name is untrusted, and the disk is
touched and a program started only through the one function for each. `clippy.toml` refuses the
raw calls and names the way to use instead; this file says which function and which proof each
act takes. A raw call that must stay is allowed as docs/CODE_STYLE.md, *Lints and raw calls*,
says.

## Touching the disk or starting a program

- **Touching the disk or starting a program** goes through one function each, and
  `clippy.toml` (`disallowed-methods`) refuses the raw calls, so `cargo clippy` fails on a
  bypass:
  - read a file whole with `decode::read_limited` / `read_text` (a size cap, no pipe or device),
    a small file of the system's or a desktop file inside files/ with `read::read_system_file`
    (the same cap, not counted in the decodes' budget), and open one with `read::open_regular` (no pipe or device);
  - read a line from a socket or a program with `read::read_line_limited`, and copy from a
    reader with `read::copy_limited`, each up to a bound, because a reader with no end would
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
    without waiting (a plan of Rename Many, a delete's log) with `open_if_unlocked`, whose
    `file_io::NotLocked` tells another window's lock (`HeldByAnother`) and a removed file
    (`Gone`) from an error, which is told, never taken for another window's work. Both open
    it for writing, which a flock on NFS needs, and never truncate it, follow a link or wait on
    a pipe planted in its place (clippy refuses `File`'s `lock`, `try_lock` and their shared
    forms, and `libc::flock`, `lockf` and `fcntl`);
  - work in a folder that other users can write (a trash at a disk's top) through the folder
    opened, with `file_io::open_folder_not_through_link` and `path_through`, and read the folder
    of the job logs, where a link may be planted, with `entries_not_through_link`. Such a path,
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
    copy with `copy_never_over` (never `std::fs::copy`). A rename takes the one way that a
    probe with names of Glimt's own found the disk to allow, once per mount and run
    (`rename_facts`; a failed probe again a minute later, and facts that rest on an EIO kept
    only once a second probe finds them again). The probe writes one byte, so on a full disk
    it fails, and the rename with it, which is told. A rename never takes the way that one call's
    error suggests: in one step (RENAME_NOREPLACE), a link and an unlink, or a plain rename
    after a look where the disk has no other way (the limit decided in docs/adr/0010). A rename
    to another case of the name on a disk that ignores case goes through a hidden name, in two
    renames that the plan or the folder's log (`via`) notes. A copy leaves its source, so it takes no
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
    a step that failed is undone only when its outcome is `StepOutcome::NotDone`, a
    name linked by `rename_never_over` is taken back only when `unlink_was_refused` says the
    unlink surely removed nothing (an unknown error keeps both names), and a second name goes
    only through the `file_io::SameFile` that `file_io::same_file_by_opening` returns
    (`SameFile::remove_second_name`, `source_rules::no_name_is_removed_on_a_cached_look`). Whether a failed step was done is
    judged only by its error in file_io's private `may_have_been_done` and by the names in its
    private `done_after_all`, whose rename `rename_never_over` looks at its file right before it
    and is not tried when that look fails. So the steps of file_io (`rename_never_over`,
    `move_never_over`, `copy_never_over`, `move_never_over_until_stopped`,
    `copy_never_over_until_stopped` with the `take_its_name` and `take_back` of the
    `file_io::CopyMade` it returns, `put_file_back`, `put_aside`, `remove_checked`, and
    `journal::rename_step`) return a `file_io::Stepped`, judged once where the step is made:
    `Done`, `NotDone` or `MaybeDone`, which a match of its `outcome()` (a `file_io::StepOutcome`)
    names each of, never with `_`. Its field is file_io's own, so no other module makes one or
    makes one outcome into another: `map` and `map_err` keep the judgement. A job's log takes the
    judgement as a `step::StepFailed`, which the caller's match names. The `file_io::StepError` a failure
    carries keeps its number and kind inside file_io: a caller asks it (`found_nothing`,
    `is_name_taken`, `crosses_devices`, `is_interrupted`, `is_name_too_long`, and
    `where_the_file_is`, which looks at both names), and a new question is a new method there.
    Passed on as an `std::io::Error`, it has no number and no kind of a lost answer. What the
    type cannot hold is checked: no code outside file_io names an error number that
    `may_have_been_done` judges by, as a plain unlink's error is no `StepError`, and no
    function outside file_io that calls a step, or is given a `StepError`, a `Stepped`, a `Restoring` or an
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
    trash, journal, marks), which makes its own. Rename Many's plan gives each step the proof
    of what it renames (`journal::StepProof`): a photo the `Checked` of its look right before its
    first step, a sidecar the `xmp::FoundSidecar` of the plan, and a swap's second half the
    hidden name its own step gave the file; a start puts right only the steps of a plan it read
    under its lock (`journal::CutShort`). A job log or a plan
    of Rename Many goes only through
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
    `base::look::look`. A look at a file already open is `file_io::look_at_open`, a look at an entry
    of a folder read is `look_at_entry`, and an entry's kind alone, which needs no look at the
    name, is `entry_kind`. Each answers a `Look` too, and clippy.toml refuses the raw calls
    (`File::metadata`, `DirEntry::metadata` and `DirEntry::file_type`);
  - start one of Glimt's own programs with `external::command` or `stoppable_command` (inside
    a Flatpak's sandbox), and one of the user's with `host_command` or `stoppable_host_command`
    (on the host). Wait for it only with `run_limited`, `short_output_of`, `output_of` or a
    `Watchdog`, never with `.output()` or `.status()`;
  - make a copy of the shown image from `App::shown_copy`, and save it with
    `save::save_copy_with_sidecar`.

  Every file, folder name, sidecar, collection, `.lrcat` and socket message is untrusted: what is
  read from it has a size cap, a path taken from it is checked to stay where it should, and a
  program is given it as an argument, never as part of a shell script's text (SECURITY.md). A value
  or name written on a line of Glimt's own files is left out by its writer when
  `config::fits_on_a_line` refuses it, as its second line would be read as another entry. The
  settings write such a value as its default.
  `config::tests::every_file_of_lines_keeps_line_breaks_out` fails on a file Glimt owns until it
  names the test of its writer, or why no value of it can break a line.

## A file operation

- **A file operation** (one that starts a job or background work) joins the contract in
  file_ops.rs's tests. It gets an entry in `contract_ops()` that says what it does to the
  contract's folder and what must hold afterwards (the file, its sidecar, its stars, held back
  while other work changes its files), and its function is listed under that entry's name in
  `IN_CONTRACT`. `every_file_operation_is_in_the_contract` fails until the function is there,
  or in `OUTSIDE` with the reason it is not, and also when a name in `IN_CONTRACT` has no entry
  in `contract_ops()`. A file operation that leaves a photo or a sidecar under a hidden name
  between two steps keeps a job log (`JobLog::start`, through one of the `start_…` functions of
  `journal`), so that the next start after a kill puts it right. Marks, stars and collection
  entries are best effort after a sudden end ([0011](../../docs/adr/0011-after-a-sudden-end.md)). An operation
  that leaves an Undo takes `undo_on_the_way` when it starts and hands the token on with its
  Undo (`ReportedUndo::New`, `RenameOutcome`), and the window sets a new Undo only through `FileOperations::set_new_undo`,
  which takes the token. So Ctrl+Z waits until the Undo is in place, and the types hold it. The
  rest of an Undo that Ctrl+Z itself took and could not finish is kept through `keep_remainder`,
  which needs no token, as nothing waits for it.

## Tests of the disk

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
