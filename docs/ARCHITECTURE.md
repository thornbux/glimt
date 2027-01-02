# Architecture

Where Glimt's code lives, and what holds across its parts. [CODE_STYLE.md](CODE_STYLE.md) says
how the code inside a file reads, and [src/files/AGENTS.md](../src/files/AGENTS.md) how the disk
is touched. The diagrams in [architecture/](architecture/README.md) show how the parts fit
together.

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
| `src/model/listing_thread.rs` | The thread that reads the place shown (`Listing`): what it sends, a tree's parts, and what of a tree it reads again |
| `src/model/read_ahead.rs` | The next folders of a tree on a share, read ahead of its walk, as many at once as the share gives more for |
| `src/model/selection.rs` | Moving through the list, and the selection |
| `src/model/listing.rs` | Reading a folder or tree, sorting (`Sort`) |
| `src/model/saved_list.rs` | The saved file lists: a folder's list kept in `$XDG_CACHE_HOME/glimt/lists`, shown at once when it opens again |
| `src/model/saved_folders.rs` | What each folder of a share held, kept beside the saved file lists, so that one that has not changed is not read again |
| `src/model/collections.rs` | Collections: Geeqie `.gqv` files of images from any folders |
| `src/model/search.rs` | The search and its terms, and the EXIF index |
| `src/viewer.rs` | **The viewer/ folder:** the image area and what is done to the image shown |
| `src/viewer/slideshow.rs` | The slideshow |
| `src/viewer/view.rs` | The image area: decoding, zoom, panes, Compare, painting, the notice's card |
| `src/viewer/blurred_background.rs` | The blurred copy of the image behind it (`Backdrops`) |
| `src/viewer/crop.rs` | Edit → Crop |
| `src/viewer/image_buttons.rs` | The buttons over the image: previous, next and zoom |
| `src/viewer/large_image.rs` | A JPEG too large for one texture or decode: the part on screen, decoded by djpeg at the zoom shown |
| `src/viewer/save_as.rs` | File → Save As, and `App::shown_copy`, the copy of the image as shown |
| `src/viewer/pan.rs` | Pan view: the list by day, the timeline and the calendar |
| `src/ui.rs` | **The ui/ folder:** the window around the image |
| `src/ui/actions.rs` | `Action`, its labels, `SHORTCUTS`, the user's own keys, and `run`, which does each action |
| `src/ui/dialogs.rs` | The file chooser (zenity or kdialog) and the small dialogs |
| `src/ui/file_list.rs` | The side panel: folder list, file list or icon grid, thumbnails, the status bar |
| `src/ui/info_panel.rs` | The info panel (Ctrl+K) and what it edits |
| `src/ui/header_bar.rs` | The bar at the top: the menus in a row or behind one button, and the title and the window's buttons when Glimt draws them |
| `src/ui/menus.rs` | The menus, the toolbar, and the helpers every menu is drawn with (`menu_item`) |
| `src/ui/window.rs` | The window's size, place and title, and the screen saver kept off |
| `src/ui/workers.rs` | The thumbnail workers, and what each frame collects from background work (`poll_background`) |
| `src/ui/accessibility.rs` | Optional screen reader support (AccessKit) |
| `src/ui/help.rs` | Help Manual, Keyboard Shortcuts, Keyboard Map, About, `DIFFERENCES` |
| `src/ui/preferences.rs` | Edit → Preferences |
| `src/ui/theme.rs` | The look: fonts, themes (`themes/*.theme` and the user's own), the desktop's style |
| `src/features.rs` | **The features/ folder:** features with a window or a job of their own |
| `src/features/check.rs` | File → Check Images |
| `src/features/check_sidecars.rs` | Edit → Check Sidecars: what sidecars lack of the images' and Glimt's stars, keywords, comments and alt texts, and the writing of it |
| `src/features/copy_for_sharing.rs` | File → Copy for Sharing: its dialog and its job |
| `src/features/duplicates.rs` | Find Duplicates |
| `src/features/new_sidecars.rs` | New sidecars made by themselves when a folder is opened (`NewSidecars`) |
| `src/features/tools.rs` | Tools (Geeqie's plugins): desktop files whose command runs on the selected files |
| `src/features/print.rs` | Printing: a PDF of the images, sent to `lp` or saved |
| `src/features/remote.rs` | `--remote`, `--remote-all` and `--name`: the socket, `COMMANDS`, the sender and the listener |
| `src/features/update_check.rs` | The update check: the website's `release.json` read with curl, daily or from Help, and the status bar's offer |
| `src/images.rs` | **The images/ folder:** from a file to pixels and back |
| `src/images/decode.rs` | A file to pixels at the size shown, the shared decode budget, and `read_limited`, which reads a file whole and counts it in that budget |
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
| `src/metadata/file_stars.rs` | Stars that other programs set, in a sidecar or the image (`FileStars`), read for the rows on screen |
| `src/metadata/lightroom.rs` | Import Lightroom Catalog, through `sqlite3` |
| `src/metadata/marks.rs` | Marks 1–6 and stars, kept in `$XDG_DATA_HOME/glimt/marks`, and the move of the file from `$XDG_STATE_HOME` |
| `src/metadata/xmp.rs` | XMP sidecars: keywords, comment, alt text, stars; sidecars that follow their files |
| `src/metadata/xmp_packet.rs` | An XMP packet (`Packet`), whose bytes only its walk reads: the top-level properties, and the edits that take one out or add one |
| `src/files.rs` | **The files/ folder:** how files change on disk |
| `src/files/config.rs` | `Config` (the `config!` macro), the window state, their paths, and the paths of Glimt's own files that may be removed (`OwnPath`) |
| `src/files/backup.rs` | File → Back Up and `--back-up` |
| `src/files/file_ops.rs` | File operations as jobs of the background, and Undo |
| `src/files/jobs.rs` | A job in the background (`Job`): its progress, its Stop and the files it holds back |
| `src/files/folder_ops.rs` | Rename Folder and Move Folder to Trash |
| `src/files/new_names.rs` | What a new name meets where it goes: the characters FAT refuses, and the names in the way |
| `src/files/renames.rs` | Rename and Rename Many, and the window that follows the new names |
| `src/files/sidecar_writes.rs` | The writes of sidecars in the background, in the order asked for |
| `src/files/base.rs` | The folder of what the rest of files/ is built on |
| `src/files/base/desktop_entry.rs` | Reading a desktop file and the words of its command, for tools, added formats and the video player |
| `src/files/base/identity.rs` | Who a file or folder is on the disk (`disk_identity`), and whether two names are one file (`same_file`) |
| `src/files/base/look.rs` | A look at a name, an entry or an open file, which answers a `Look`: gone, there or cannot tell |
| `src/files/base/mount_table.rs` | The mount table: which mount holds a path (`file_system_type`, `mount_point_of`), and whether its type is a share (`is_remote`, `is_network`) |
| `src/files/base/mounts.rs` | The looks at a folder's mount, which a test answers itself (`test_mount`) |
| `src/files/base/paths.rs` | A folder's real path (`real_dir`), and a path as a URI (`uri_path`) |
| `src/files/base/read.rs` | Opening a file to read it (`open_regular`), and reading with a bound (`copy_limited`, `read_line_limited`, and `read_system_file` for the system's small files) |
| `src/files/base/runtime_folder.rs` | Glimt's folder for its sockets and the sidecar locks (`runtime_dir`) |
| `src/files/base/step.rs` | How a step on a name failed (`StepFailed`) |
| `src/files/base/xdg.rs` | The folders the XDG variables name (`xdg_dir`, `host_xdg_dir`), and whether Glimt runs in a Flatpak |
| `src/files/transfer_plan.rs` | What a Move, a Copy and the Undo of a Move decide for each photo and its sidecars, as pure functions without I/O: how each sidecar follows (`sidecar_step`), what is done after a sidecar could not follow (`after_failure`), which RAW files of a name stem leave (`Leaving`), and how a job counts and tells what became of a photo (`PhotoOutcome`) |
| `src/files/transfer_steps.rs` | The carrying-out of a Move, a Copy and the Undo of a Move: `put_files` and `move_back`, the one loop over their photos (`put_photos`), and a photo's sidecars following it or its way back (`follow_or_go_back`), each step through file_io as transfer_plan.rs decides |
| `src/files/file_io.rs` | The one way each change on disk is made (also `sync_folder_of`), the writer threads (`write_later` for Glimt's own files, `write_later_in_user_folders` for collections), `save_failed` |
| `src/files/delete_plan.rs` | What a delete to the trash or for good, Trash Folder and the Undo out of the trash decide, as pure functions without I/O: a chunk judged by the trash's answers (`after_the_trash`), what a delete for good does after each photo (`after_the_delete`, `KeepLog`), what the job tells, what became of a folder that Trash Folder moved (`folder_trashed`) and its Undo, and what an Undo leaves to be undone again; which RAW files of a stem leave is `transfer_plan::Leaving`, counted over the whole job |
| `src/files/delete_steps.rs` | The carrying-out of a delete to the trash or for good and of Trash Folder (`trash_folder`): its chunks (`delete_in_chunks`), each photo's sidecars going with it or coming back, and the files the trash refused (`left_by_trash`), each step through file_io as delete_plan.rs decides |
| `src/files/rename_plan.rs` | What Rename Many and its Undo decide, as pure functions without I/O: the steps of a plan in their order, each photo with its sidecars and a swap through hidden names (`RenamePlan`), which step checks its photo or counts it, the steps an undo puts back photo by photo, what follows a step that stopped the renames (`after_a_failure`), and a plan's files followed through its steps (`pairs`, `middle_of_swap`) |
| `src/files/rename_steps.rs` | The carrying-out of Rename Many and of its Undo (`rename_undoable`, `rename_files_planned_in`): the steps of the renames with their sidecars, each photo under its sidecar locks and checked right before its first step, the plan on disk while they run, and the steps done put back after a failure or a Stop (`undo_photo_by_photo`) |
| `src/files/trash.rs` | The trash, and putting a file back for Undo |
| `src/files/external.rs` | Starting programs (`command`, `host_command`), and ffmpeg, gio and Open With |
| `src/files/portal.rs` | The desktop portals through zbus (feature `portals`) |
| `src/files/job_log.rs` | The job log in `jobs/`: one file for each job that changes files, with a header, a version and typed records, its writer and its parser, the paths a log is removed by (`JobLogPath`, made only from the folder of the logs, `JobsFolder`, and by `JobLog::start`) |
| `src/files/job_decisions.rs` | What a start decides about a job log that a kill left, as pure functions without I/O: from the log's records and what the start saw on the disk (`Observations`, gathered by `journal::observe`) to what is done, and the one rule that tells the disk and folder a log noted (`disk_of`, `folder_of`) |
| `src/files/journal.rs` | Rename Many's steps on disk, put right at the next start after a crash, and the logs of a delete for good, by which the sidecars it put aside under hidden names before a kill are put right, and of a Rename Folder to another case of its name, which goes through a hidden name; a Move, a Move to Trash and their Undos keep none (docs/adr/0011) |
| `src/support.rs` | **The support/ folder:** what the rest is built on |
| `src/support/test_hooks.rs` | The release tests' hook (feature `test-hooks`): where a widget was drawn (`noted`) |
| `src/support/test_support.rs` | What tests start from: `app_on`, `contract_folder`, `broken`, `SimulatedShare`, whose rules answer file_io's raw calls before the disk and after it, `KilledJob`, a job killed in a child process at each moment and the next start after it, and `Seeded`, the numbers of a seed for `broken` and the property tests' cases |
| `src/support/threads.rs` | Threads: how many for each kind of work, `Receiving`, `AnswerSender`, `catch_panic` |
| `src/support/choices.rs` | What settings choose among, as plain data: paper (`PAPERS`), layouts (`LAYOUTS`), the built-in themes (`BUILT_IN`) |
| `src/support/file_kinds.rs` | Which kind a file is, by its extension: image (`EXTS`), RAW, video, JPEG, HEIF |
| `src/support/format.rs` | Text for the user: sizes, counts, times, templates |
| `src/support/instance.rs` | The ID of this Glimt in the names of its sockets, logs and hidden files |
| `src/support/job_folders.rs` | The folders that one job's sidecar locks looked up, kept until it ends (`FoldersOfOneJob`) |
| `src/support/lang.rs` | The languages: the `.po` files, `tr`/`tf!`, the plural rules |
| `src/support/notice.rs` | The message shown over the image (`Notice`), and the failures it tells (`Failure`) |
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
| `tools/metrics.sh` | Prints the size of the rules (every AGENTS.md and the rules in docs/), source_rules, the comments, the long functions and files, and the lines added and removed, as a table for each tag given, for the release note |
| `tools/skills-check.sh` | Looks up the code names of the local skills (`.claude/skills`) in the code |
| `tools/approved-check.sh` | Fails on a commit since main that weakens a check without `Approved-by: maintainer` (CI) |
| `tools/mutants.sh` | Runs cargo-mutants in Docker on the code that decides about the user's files, or on the files named |
| `tools/sbom.py` | Writes `sbom.cdx.json` and `THIRD-PARTY-LICENSES.txt` |
| `tools/flatpak-sources.py` | Writes `flatpak/cargo-sources.json` from `Cargo.lock` |
| `tools/package-smoke.sh` | The release workflow's smoke test of the AppImage and the Flatpak bundle |
| `tools/pot.py` | Writes `po/glimt.pot` from `po/no_nb.po` |
| `tools/flathub-manifest.py` | Writes the Flathub repository's manifest for a release tag |
| `tools/release-tests/` | `run.sh` builds this and the last release in Docker; `tests.sh` checks them under Xvfb |
| `tools/screenshots/` | `run.sh` makes `docs/screenshots/` of generated pictures, and `pictures.sh FOLDER` makes those pictures in a new or empty folder, for a test or a screenshot that needs them |

## What holds across the parts

Each of these is how a part of the code is added to, or what a change there must keep.

- **Threads and the window** (AGENTS.md, *Goals that decide every change*: nothing heavy runs on the
  UI thread). Every thread says which when it is started with `threads::spawn`, by its `Busy`: it
  holds the pointer (`Busy::Pointer`, a `Working`), or names what shows it (`Busy::ShownBy`, such as
  the answer of an `AnswerSender` or the state that waits for it), or gives the reason it shows none
  (`Busy::NoPointer`). What shows it and the reason are the enums `threads::ShownBy` and
  `threads::Unwaited`, and clippy.toml refuses every other way to start a thread, so no thread
  starts without saying. Work that writes starts with `threads::spawn_told`, because
  `--remote … --wait` answers when the busy count is down. The UI thread does not even look at a user's file or folder
  (a stat, a real path, a read), because on a share that stopped answering that waits for ever and
  the window hangs. Glimt's own files are no exception, because a home folder can be on such a share
  too: they are read before the window opens (`main`) or in a thread.
  `source_rules::the_window_thread_never_waits_for_the_disk` finds such a call in the functions of
  `App` and of its parts, and a wait for a program or a decode too, also through every function of
  the crate that reaches one, however deep, and lists the few that stay with their reasons.
- **State for a feature:** a field in the struct of the part it belongs to (`self.slideshow`,
  `self.folder`, `self.file_operations`, …), or a struct of its own in the feature's module,
  held by one field in `App`. Never loose fields in `App` (`source_rules::app_stays_small`).
  The parts' fields are private: other modules call their methods, named for what they do
  (`self.slideshow.toggle_pause()`, `self.panel.is_hidden()`), and never write their fields.
  `source_rules::parts_keep_their_fields` checks every part of `App`, `self.folder` and
  `self.list` among them: each struct of the crate that a field of `App` holds, so a new part
  is checked without being listed.
- **Background work:** start a thread with `threads::spawn` (clippy.toml refuses
  `std::thread::spawn` and `thread::Builder::spawn`), and a scope's threads with
  `threads::at_once` or `in_parts` (it refuses `thread::Scope::spawn`), send the result over a
  channel stored in `App` as a `Receiving<T>` (never a bare `Option<Receiver>`), and take it in `update` with `take`, `next`
  or `wait`, which also tell, once, when the thread is gone. A pool's workers judge a
  job by its file, never by its place in the list, which a listing moves while the jobs wait
  (`source_rules::worker_pools_judge_jobs_by_their_files`). An answer that the window
  must still act on (a report, a path looked up, a file saved) goes through a
  `threads::AnswerSender`, whose answer keeps the busy pointer on until the window has handled
  it, so the window never sees no work running in between. Work whose one answer the user waits
  for starts with `threads::spawn_answering`, which makes that pointer before the thread starts
  and hands it to the answer
  (`source_rules::answers_keep_the_busy_pointer`). Its `AnswerSender` cannot be cloned, so a
  panic ends the channel and the window takes `Took::Gone`. A sender the window keeps is a
  `KeptAnswerSender`, whose channel a panic does not end: its work runs through
  `threads::spawn_answering_to`, which answers a panic with `Broke`, through `told_work`
  (`spawn_told`, `run_in_background`) or `file_io::write_later_in_user_folders`, which tell
  one, inside a `spawn_answering` whose own channel a panic ends (the jobs cut short at a
  start), or in a tool's thread, which catches a panic itself and tells it. egui takes
  clipboard and other output only during a frame, so hand results to the UI thread instead of
  calling the context from a worker. A mutex is locked only with `threads::lock_even_if_poisoned` (clippy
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
  of the list needs:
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
  place in the list.
- **Text for the user** is a `format::ShownText` (AGENTS.md, *A UI text*). Only the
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
  egui's own text calls are in `clippy.toml`, except what clippy cannot name, which review
  holds as a class: every pub field and enum variant of egui that holds text (the window title,
  `ViewportBuilder::title`, first), and every `From` into `WidgetText`, `RichText`, `Atom` or
  `AtomKind`. When egui is updated, its text-taking API is listed again from its source, as the
  comment above those entries says, and each new call is refused there.
- **A notice** (the message over the image) is given with `self.notice.give(text)` and taken
  away with `self.notice.clear()`, never assigned. That way each notice gets a new number, by
  which a screen reader knows that the same text was given again
  (`source_rules::notices_are_given_through_their_setter`). Something that went wrong or was
  refused is a `notice::Failure`, given with `self.notice.give_error(failure)`, or from a thread
  with `NoticeSender::send_error`, and is drawn with a red stripe and a warning sign. A function
  that words a failure returns a `Failure` (`Failure::from(text)`, or `Failure::because(heading,
  cause)`, whose cause is drawn smaller under it), never a `String`: only the setters of errors
  take a `Failure`, so a caller cannot give it as an ordinary notice. A `Failure` becomes a
  text again only as a `String` (`Failure::answer_text`, for `--remote … --wait`), which no
  notice and no `tf!` takes. A text of an error that is not yet a `Failure` is found by its
  words (`source_rules::errors_are_not_given_as_ordinary_notices`).
- **An XMP property** is read, taken out or changed only where `xmp_packet::top_level_properties`
  finds it, at the top of a Description, never by a search of the packet for its name, which
  also finds another document's inside xmpMM:Pantry
  (`source_rules::xmp_properties_are_found_at_the_top_level`, which finds such a search in
  every spelling: a method of `str` or a slice, a window compared, `memmem`, and a function
  that passes its own parameter on to one of these). Every walk over a packet passes over
  comments, CDATA sections and processing instructions through
  `xmp_packet::not_element_length`, also the reading of its namespace declarations
  (`source_rules::packet_walks_pass_over_markup_that_is_no_element`).
