# One log for the jobs that change files: a design note

Status: built. 0.93 wrote the new format and put the old logs right, 0.94 still read them, and
0.95 took the old reader out (section 11). Written as a proposal for the maintainer, after
AGENTS.md (489c700a) made the files Glimt owns frozen from 1.0, not from 0.76. It answers the open items of
#248, #235 (Undo from the trash), #224, #176, #179 and #225 point 1, which all wait for a
decision on the format of what Glimt writes down before it changes files.

## 1. What there is now

Three jobs write down what they do before they do it, each in a format of its own, in a folder
of its own under `$XDG_STATE_HOME/glimt/`:

| Job | Folder | The file | Beside it |
|---|---|---|---|
| Rename Many | `renames/` | `counted\0`, then the pairs `from\0to\0`, then one `\0` for each rename done | `files/NAME`: one fingerprint line for each step |
| Move | `moves/` | the pairs `from\0to\0` | `files/NAME`: one fingerprint line for each pair |
| Delete, Move to Trash | `deletes/` | the names `path\0` | `files/NAME`, `collections/NAME`, `aside/NAME`, `kept/NAME` |

Each file is named `INSTANCE-NANOS`, is locked with a flock while its job runs
(`open_if_unlocked`), and is read at the next start by every window that finds it unlocked
(`cut_short_plans`, `moves_cut_short`, `deletes_cut_short`). Every name above is pinned in
`src/frozen-1.0.txt`, with `lock_kind … flock` lines for each.

The formats have no header and no version. A reader knows a file's meaning only by the folder it
is in. That is why each addition since 0.81 went into a new folder beside the logs (`files/`,
`collections/`, `aside/`, `kept/`): an older Glimt reads every file beside the logs as a log, and
a new kind of line inside a log would be read by it as a path.

## 2. What the open issues need from a log

- **#248, Rename Folder and Move Folder to Trash.** A record that stands for a whole folder: its
  old and new path. At the next start, the marks and collection entries of every file under the
  old path follow it (a prefix of the path), or are forgotten for a folder that went to the
  trash. An older Glimt must never read that record as one file, because it would miss the files
  inside.
- **#235, Undo from the trash.** A Move to Trash takes the files' marks out of the marks file,
  and Undo keeps them, and the files' places in the collection shown, only in memory. A kill
  during the Undo loses them. The log needs: each file's original name, where it is in the trash
  (the trash's top by its own name and the name of its `.trashinfo`, never a `/proc/self/fd/N/…`
  path), its fingerprint, its marks and stars, and its place in the collection. With these, the
  next start can give the marks back to each file that is back at its name, by its fingerprint.
  The same records also make an Undo possible after a restart, if the maintainer wants that
  (decision 4).
- **#224, an older Glimt reads a kept delete log as a kill's.** A log that a later start must
  read differently must not be found by an older Glimt at all. Nothing written inside the
  existing folders can do this, because 0.85 reads every file there.
- **#225 point 1, a kill between a failed rename and the kept line.** The log must tell "this
  photo was deleted" from "this photo's delete never got that far". Today a name in the log
  means "may have gone", and a name not at its place at the start means "gone". The log needs a
  record written after each step is done, so that a start keeps the hidden sidecar of a step it
  has no record of, and says so, rather than removing it.
- **#179, another card at the same mount path.** The log needs the (device, inode) of each folder
  its files are in, as seen when the log was written. A start that finds another folder at that
  path keeps the marks and keeps the log for a later start.
- **#176, `done_after_all` takes a NotFound as done.** The fix lives in `file_io`, not in the log,
  but the log gives it what it lacks: the fingerprint of the file at the moment of the step.
  A Move then counts as done only when the new name holds a file with that fingerprint. For a
  delete for good, nothing is left to compare, so a NotFound after a lost answer keeps the
  sidecars aside (a `kept` state) rather than deleting them. The log narrows the class; it does
  not close the delete case on its own. Since 0.95 the fingerprint of a file is taken by
  `rename_never_over` itself, right before the rename, so every rename of a file counts as done
  after a lost answer only with that file at the new name. A folder still counts by its name
  alone, as its time and size change with every file that comes or goes, and NFS caches them.

## 3. The plan in short

Before 1.0 a format Glimt owns may be taken away, as long as a log that a kill left behind is put
right once by the release that drops its format (AGENTS.md, *Frozen in 1.x*). So:

- **One new format** in a new folder `$XDG_STATE_HOME/glimt/jobs/`, one log for each job, with a
  header, a version and typed records. Every later need is a new record kind, not a new folder.
- **0.93 writes only the new format.** Nothing writes two logs that could disagree.
- **0.93 puts the old logs right once.** At its start it reads every unlocked log in `renames/`,
  `moves/` and `deletes/` with today's code, unchanged: it finishes or rolls back each as today's
  start does, keeping every mark and file, and removes the log and its lists. A log it cannot
  finish (a `kept` one, a stick not plugged in) it writes anew as a `jobs/` log and then removes
  the old one (section 5). That also closes #224: no log stays where 0.85 reads it.
- **The old reader goes later.** The code that reads the three old formats, and their tests and
  frozen lines, stay in 0.93 and 0.94 and go in 0.95 (decision 1 in section 10). A user who skips from
  0.92 or older straight to 0.95 or later, and whose last Glimt was killed during a Rename Many,
  Move or delete, must start 0.93 or 0.94 once first. 0.95 does not read the old folders, but if
  it finds one that is not empty it tells once which release to start (0.95 to 0.123; since
  0.124 it neither tells nor removes them, section 11), and leaves it alone.
  Nobody else has anything to do.

## 4. The format

One file for each job: `jobs/INSTANCE-NANOS`, named as the plans are now. Everything the job
needs is in that one file, with no lists beside it, so a log is written, synced and removed as
one thing, and there are no orphan lists to clean up (`remove_orphan_lists`).

A path can hold any byte but NUL, so every field ends in a NUL byte, and an empty field (two
NULs in a row) ends a record. No path is empty, so the end is never ambiguous. A record is:

```
KIND\0 FIELD\0 FIELD\0 … \0
```

The first record is the header, and a file without it is no log:

```
glimt-job\0 1\0 KIND-OF-JOB\0 UNIX-NANOS\0 INSTANCE\0 \0
```

`1` is the format's version. A reader takes a log of a version it knows. One of a higher version
it leaves alone and keeps on disk, and tells the user once that a newer Glimt left work to finish
(decision 6).
A record kind it does not know, in a version it knows, it passes over, so a later Glimt can add
kinds within version 1 when an older reader may safely ignore them. A record that changes the
meaning of others raises the version.

The kinds of job: `rename`, `delete` (a delete for good) and `rename-folder`. A Move and its
Undo keep no log since 0.123 (#342), and neither do a Move to Trash, its Undo and Move Folder
to Trash (#375): a log of the kinds `move` and `undo-move` (Glimt 0.99.0), or `trash`,
`undo-trash` and `trash-folder`, that an older Glimt left is removed at the start unread and
untold (`job_log::DROPPED_JOB_KINDS`), as its marks are best effort (docs/adr/0011). A trashed
photo or sidecar is in the trash, where the user finds it. Each kind has a reader at the start
(`journal::read_at_start`, held by `every_job_kind_is_read_at_start`). A log of a kind the start
has no reader for is kept on disk and told once, as one of a higher version is.

The record kinds:

| Record | Fields | Written | For |
|---|---|---|---|
| `folder` | path, device, inode (`0` where the file system keeps none, FAT and exFAT) | before the first step in that folder, also the folder a file or folder goes to, and the folder a Move's file leaves | #179, an empty mount point |
| `volume` | path of a `folder` record, the name of its volume in `/dev/disk/by-uuid` | after that `folder` record, on any file system on a block device with such a name (FAT, exFAT, ext4, NTFS, …), where the volume was found | #266, another card in the same reader, a stick back under another device number |
| `medium` | path of a `folder` record, `boot:sequence`: this boot's id and the disk sequence number the kernel gave the disk or card (Linux 5.15 and later) | after that `folder` record, on a block device whose number is known | #305, #306, another card in the same reader where no volume can be read |
| `shown` | the collection's path | at the start, until 0.124; passed over since 0.125 | the collection shown, now `collections/` |
| `step` | number, from, to or `-`, fingerprint or `-` | before the step | every job |
| `done` | number | after the step is done | #225, Rename Many's count |
| `tree` | from, to | before a folder is renamed to another case of its name (since 0.124 only then) | #248 |
| `via` | the hidden name | with `tree`, for a rename to another case of the name | ADR 0010 |
| `marks` | number, bits, stars | before the marks file forgets them | #235 |
| `aside` | number, sidecar, hidden name | synced before the sidecar is renamed | now `aside/` |
| `kept` | number | when a step must wait for a later start | now `kept/` |
| `from-log` (`old-log` until 0.106, read until 0.123) | the path of the log it was written from | when a log is written anew, until 0.124; passed over since 0.125 | section 5 |
| `found` | number | when a start first finds a delete for good's step without `done` gone, until 0.124; passed over since 0.125 | decision 5 |
| `written` | number, fingerprint | when Glimt writes a step's file anew in its place after the step was written down | Rename Many's `note_written_anew` |
| `followed` | number of the last step of a swap's first half | synced, once the collections' entries are at the hidden names of a Rename Many that swaps or shifts names, before they go on to the new names | 0.115, a plan kept until the window has followed it |

A `from-log` record is part of version 1. It names the log that this one was written from: an
old log of 0.92 or older (decision 2), a job log that a start wrote anew with only its steps
left, or (from 0.95) a log that a running job kept for the next start, written anew at the job's
end without the steps whose marks, stars and places the window had already applied, so that the
next start does not give them again over the user's later changes. A start removes the named log unread when a kill left it beside the new one. From 0.95
that is only a log in `jobs/` itself: a path in an old folder, or anywhere else, that such a
record names is left alone, as 0.95 does not read the old folders (section 11). It does not
change how the new log's own steps are read. A step written from an old log gets a `done`
record, because in the old format a name meant a file that may have gone, and a name surely
gone counted as deleted. So a step of an old log is read by the rules of 0.92, and the rule of
decision 5 for a step without `done` never applies to it. Since 0.125 no log is written anew: a
log that the start cannot finish stays as it was found, and a `from-log` record is passed over
as a kind not known.

A `found` record says that a start found the step of a delete for good, which has no `done`,
with its photo gone, kept its marks and its hidden sidecar, and told so. It is written, synced,
in the log written anew for the later start. A later start that finds the photo still surely
gone (NotFound) finishes the step: it forgets the marks, deletes the hidden sidecar, and tells
once. One that finds the photo there as the log knew it gives the sidecar its name back, never
over a file, keeps the marks, and tells once. A look that fails keeps everything. Since 0.125
no `found` record is written, and one is passed over: a start gives the sidecar of a step
without `done` back beside its photo's name, never over a file and untold, also when the photo
is gone, and the log goes.

A `step`'s number ties the later records to it. A fingerprint is the text of `known_line`
without its line break, so one parser reads it in old lists and new logs.

### What is written, and when it reaches the disk

The rule is the one each job follows now. A kill of Glimt keeps everything written, as the kernel
has it, and only a power cut needs a sync, so a sync is paid only where a power cut would leave
a wrong result:

- **The header and the `folder` records** are written and synced, with the `jobs/`
  folder, before the first step, as a plan is now. A delete for good's log is made only at its
  first `aside` record, since 0.125, so a delete of photos without sidecars writes none. A log that is not on disk is no reason to
  stop a delete (a full disk is cleared by it), so for those jobs a failed write is
  told and the job goes on, as now. Rename Many and the folder jobs do not start without it.
- **`step` and `done`** are written as each step goes, in one write for each chunk of steps, and
  not synced, except the middle of a swap in Rename Many, which is synced before and after as
  `count_middle_of_swap_done` does now.
- **A delete's `step`** is written only for a photo whose sidecar it puts aside, in one synced
  write with the photo's `folder` record and its `aside` records, before the sidecar is renamed
  (`DeleteLog::note_aside`, since 0.125). From 0.115 to 0.124 each chunk's steps were synced
  before the chunk went, so that a power cut did not leave the marks of a file gone at its name;
  those marks are best effort since 0.125 (docs/adr/0011).
- **`aside`** is synced, with the folders that hold it, before the sidecar is renamed, as now.
- **`marks`** are written before the marks writer takes them out of the file, and the
  log is synced before that write. Losing them to a power cut would lose the marks for good.
- **The log is removed** as the job ends, for a delete for good unless it names a sidecar still
  hidden (`DeleteLog::remove_unless_kept`), and for Rename Many after the marks file and the
  collection have been written with the result and the touched folders are synced. Until 0.124 a
  delete's log too waited for the marks file and the collection (`remove_after_the_writes`).

### What the next start does after a kill

A log no window holds locked was cut short. For each step, the start looks at the records it has:

- **`step` without `done`:** the step may or may not have been done. Rename Many repairs by names
  and by its count, as now. A Move takes the file as moved only if the new name holds the file
  with the step's fingerprint. A delete for good gives the hidden sidecar back beside its
  photo's name, never over a file and untold, and the log goes (since 0.125; until 0.124 it kept
  the sidecar and the photo's marks, kept the log, and told, by decision 5 and #225 point 1).
- **`step` with `done`:** the result is followed, as a finished job would have: marks follow,
  the collection follows, a hidden sidecar of a deleted photo goes. Since 0.125 a delete's start
  forgets no marks and changes no collection (docs/adr/0011).
- **A `folder` record whose device and inode differ** from the folder at that path now: every
  step in it is left for a later start, and the log stays (#179).
- **A `folder` record with a `volume` record** is told by its volume, not its device: the name in
  `/dev/disk/by-uuid` of the block device with the folder's device number, for FAT and exFAT the
  serial number the card was formatted with, for ext4, NTFS and the others the file system's
  UUID. Where the `folder` record noted an inode (not `0`), the folder's inode must be that one
  too, so that a folder deleted and made again on the same disk is another folder. Another
  volume at the path now, as another card in the same reader, or no volume found now, means
  the start cannot tell: the step is left for a later start, and the log stays
  (#278). A file at a Move's old name on another card does
  not count as the one that stayed. `/dev/disk/by-uuid` is read once for each log, and the
  volume it names for a device is looked up again by its own name before a folder counts as
  on it, so that a card swapped during the start is not taken for the one noted (#284). An
  entry there that cannot be read leaves the whole folder unread (#283). A volume not found
  now, or volumes that cannot be read now, leave it to the `medium` record, as below.
- **A `folder` record without a `volume` record** (a share, FUSE without a block device, tmpfs,
  the Flatpak's sandbox, or a log of Glimt 0.94 or older) is told by its device and inode. On
  a block device (a disk, card or stick, whose number the next card in the same reader or
  stick at the same port gets), the device alone tells nothing: only the folder's own inode,
  where one was noted, counts, and a folder above it that is still there, or a FAT card's
  folder, cannot tell (#179, #266, #270). There a `medium` record tells it: the folder's
  device must hold that medium now, looked up afresh in `/sys/dev/block`, which the Flatpak's
  sandbox sees too. The kernel gives every disk, and every card put into a reader, a sequence
  number no other gets in the same boot. Glimt 0.97 told such a folder by its device alone where
  no volume could be read, in the Flatpak's sandbox or after an entry of `/dev/disk/by-uuid`
  could not be read, and another card in the same reader passed for the one noted (#305,
  #306). The medium decides only within the boot that noted it, as the kernel's numbers start
  again at each boot. A medium noted in an earlier boot, as for a job killed by a power cut, or
  none noted (before Linux 5.15, or a log of Glimt 0.97), cannot tell. Where then no volume can
  be read either and no lasting inode tells the folder, the device tells it, as in Glimt 0.97,
  so that such a log does not stay for good. Otherwise, without a medium that tells, the log
  stays for a later start, with its files' marks. A share's or tmpfs's device number
  is its own, and is compared as before. One function, `job_decisions::disk_of`, answers whether a
  folder is on the disk noted (surely, surely not, or cannot tell), and
  `job_decisions::folder_of`, on top of it, whether it is the folder noted
  (`source_rules::one_rule_tells_the_folder_a_log_noted`). The
  volume is a record of its own, not a fourth field of `folder`, because Glimt 0.93.0 and 0.94.0
  pass over a kind they do not know but drop a `folder` record with four fields.
  `statfs`'s `f_fsid` is no help here: vfat and exfat fill it from the device number.
- **A step in a folder of another device than its `folder` record noted, or with no `folder`
  record in a log that has some:** the start cannot tell, as an empty mount point (`/mnt/nas`
  while its share is not mounted) is a folder too. The step is left for a later start, and the
  log stays. A stick plugged in again with another device number waits the same way: its marks
  are kept, not lost. A log with no `folder` record at all (Glimt 0.92's, or one written anew
  from it) is read as before. A Rename Many plan notes the folders it renames in too, and a
  name there that the start cannot tell about keeps the plan, with its files counted as left.
- **Every answer a start gives about a path or a write** is `job_log::AtStart`: sure, or
  `CannotTell`. A log is removed only by `file_io::remove_job_log`, which takes a `Sure` that
  only a sure answer makes, so a log read with `CannotTell` always stays, and a `JobLogPath`
  that only job_log makes, from the folder of the logs.
- **`tree` with `via`:** a folder left at the hidden name is renamed on to its new name, or back
  to its old one when that is taken. A hidden name counts as free only when `job_decisions::is_gone`
  is sure of it by the log's `folder` records, so a card not mounted keeps the log. No marks follow
  (docs/adr/0011). Until 0.123 every Rename Folder kept a log, and the marks and collection entries
  under the old path followed the new one (#248); a log without `via` now has nothing to do.
- **A log the start cannot finish** (a stick not plugged in, a `kept` step) stays as it was
  found, and a later start reads it whole (since 0.125; until 0.124 it was written anew with only
  its unfinished steps). A delete's log names only the photos whose sidecars it put aside, so it
  is short. Only a plan of Rename Many holds its names while the start looks and after it keeps
  the plan (since 0.125).

## 5. Locks, and two windows of two versions

**The lock names and kinds.** Nothing pins them before 1.0, so the new format may pick its own.
It needs no lock file of its own: each log is its own lock, a flock taken through
`open_if_unlocked` while its job runs, as the plans and logs are locked now. The `files/.lock`
that guards the lists beside the old logs (`journal::lists_lock`) has nothing to guard, because a
new log has no lists. So the new format keeps the kind (flock, which is the only kind that works
here) and takes no names from the old ones. The only new pinned names are the folder and the
kind of its lock.

**0.93 reading an old log** takes the old locks, the log's flock and `files/.lock`, exactly as
0.92 does. So a 0.92 and a 0.93 window never both repair one old log.

**A 0.92 and a 0.93 window at once.** This happens for the moments of an upgrade, or when a
user starts an older build by hand:

- A 0.92 window that runs a job writes an old log, locked. 0.93 passes over a locked log, and
  repairs it at its next start only when it was cut short. So 0.93 must look in the old folders
  at every start, not only the first, until the release that drops the reader.
- A 0.92 window started after 0.93 never opens `jobs/`. A kill of a 0.93 job is then repaired
  only when a 0.93 or later starts. Until then 0.92 shows the marks at the old names, as every
  version before 0.81 did after a kill. No file and no mark is lost: the log waits on disk.
- 0.93's rewrite of an old log into `jobs/` is done under the old log's lock. The new log is
  synced before the old one goes. A kill in between leaves both, and the next start reads them
  as one, because the new log names the old one in its `from-log` record and the old one is
  dropped.
- Two 0.93 windows: one lock for each log, and one start repairs it.
- A new log is never seen in `jobs/` before it is locked (since 0.94, #268). `JobLog::start`
  makes, locks and writes it in a hidden folder of its own inside `jobs/` (a `file_io::tmp_path`
  name), and then renames it into `jobs/`. The flock belongs to the open file, so it goes with
  the rename, also on NFS. The rename is a plain one, never a link and an unlink: NFS and sshfs
  have no rename that never writes over, and keep a file unlinked while open under a hidden
  name, which would keep the hidden folder from being removed (a false notice at every start).
  No file can be at the log's name, as `journal::new_name` gives each call in a window a time
  of its own. Every reader of `jobs/` passes over folders, and so does 0.93's.
  Before, a start in another window could open and lock a log made a moment ago, and the job
  then could not lock its own log: Rename Many and the folder jobs refused to start, and a Move
  or a delete went on without its log. A 0.93 window still makes its logs in `jobs/` directly,
  and 0.94 makes no new log in the old folders, so the race is left only for a window of an
  older version beside a newer one. A kill between the folder's making and the rename leaves the
  hidden folder, which nothing reads, as every `.glimt-tmp-` name a kill leaves.

This is acceptable before 1.0. The worst case is a repair that waits for the next new start, and
the old reader stays for two releases, so an upgrade in the normal order loses nothing.

## 6. Untrusted content, limits and scale

A log is Glimt's own file, but it is in a folder another program could write, so it is read as
untrusted text:

- It is opened only through `open_if_unlocked`, only when it is a regular file (no pipe, no link),
  and read with a bound. The bound is `MAX_DECODE_BYTES` (512 MB) as now, but the parser reads
  records as a stream from a buffered reader, so it never holds the whole file.
- A record cut off at the end (no closing empty field) is left out, as `parse_names` leaves out a
  last name with no NUL, because its path may end at a `/`.
- Every path must be absolute and have no `..` part. A step whose number is not one the log has
  is passed over. A field that does not parse makes its record be passed over, never the start
  stop.
- `survives_broken_job_logs` feeds the parser `broken(sample)` of a log with every record kind,
  and the weekly fuzz run takes it too. The old parsers keep their tests.

At 500,000 files, a log holds about 150 bytes for each step, so 75 MB, and a delete with
marks about 100 MB. That is within the bound, and it is the size the three logs and their lists
have together now. Records are written in one write for each chunk (the deletes' chunk of 100),
and the start reads each log once, as a stream, and looks at each file once. Nothing is O(n²): a
step's later records find it by its number in a `Vec`, not by a search.

## 7. The frozen file

Taken out of `src/frozen-1.0.txt` with the maintainer's go, in 0.95 together with the reader
(decision 1 in section 10), not in 0.93, since 0.93 still reads and locks them:

- `file` lines of `renames`, `renames/files`, `renames/files/.lock`, `moves`, `moves/files`,
  `deletes`, `deletes/files`, `deletes/collections`, `deletes/aside` and `deletes/kept`;
- the `list of …` lines of the three, and the `collection of`, `aside of` and `kept of` lines.

`lock_kind plan flock` and `lock_kind delete log flock` stay. Since 0.93 the test reads them
from the locks of `start_journal` and `delete_log_in`, which are job logs in `jobs/`, so they
pin the lock of each kind of job,
not of an old folder. (`lock_kind lock file flock` stays too: it is `file_io::open_and_lock`,
used by other files.)

Added at the end in 0.93:

- `file $XDG_STATE_HOME/glimt/jobs`;
- `lock_kind job log flock`;
- a new line kind, `job_record`, for the header's word `glimt-job`, the version `1`, each kind of
  job and each record kind, so that a test fails when one is renamed (decision 7).

## 8. How it would be done

0.93, each a branch of its own:

1. The format, its writer, its parser and its fuzz test, with no job using it yet.
2. Move and Delete write the new log. The start reads old and new, and puts the old right once.
3. Rename Many writes the new log.
4. #225 point 1, #179 and #176, each from the records it needs.
5. #248, the folder jobs, and #235, the records that keep the trash Undo's marks.

0.95: the old reader, its tests and its frozen lines go, and the start tells once about an old
folder that is not empty (section 11).

## 9. Decided

1. One new format in `jobs/`. The old formats go.
2. The new Glimt writes only the new format.
3. 0.93 puts every old log right once at start, then removes it; the old reader goes before 1.0.
4. No Undo across a restart for now. The records cover a kill during an Undo (#235).
5. A delete for good with a `step` and no `done`: keep the hidden sidecar and the marks, keep
   the log, and tell. Changed in 0.125 by the maintainer (Q2 of 2026-12-19): give the sidecar
   back beside the photo's name, untold, and remove the log.
6. A log of a higher version: leave it, and tell once.
7. The record kinds are pinned by a new line kind, `job_record`.
8. #176 is only partly closed for a delete for good: a NotFound after a lost answer keeps the
   sidecars aside. Nothing on disk is left to tell a delete from another program's move.

## 10. Decided by the maintainer (2026-11-19)

1. **Which release drops the old reader?** Decided: 0.95, so that two releases (0.93 and
   0.94) put old logs right and a user who updates now and then still meets one of them. Any
   0.x before 1.0 works; later costs only the old code's upkeep.
2. **Does 0.93 rewrite a log it cannot finish into `jobs/` (section 3), or leave it in the old
   folder for 0.94 to try again?** Decided: rewrite. It closes #224, and 0.95 then has no
   old log left that it must still read.
3. **Does 0.95 remove an old folder it finds empty?** Decided: yes, an empty folder of
   Glimt's own with `file_io::remove_own`, and one that is not empty is left and told about.

## 11. What 0.95 does with the old folders

Since 0.124 Glimt no longer looks at the old folders at all: it neither removes nor tells them,
and a backup still leaves them out. A `from-log` record, passed over since 0.125, removes
nothing. What 0.95 to 0.123 did:

0.95 reads no log in `renames/`, `moves/` or `deletes/` and acts on none
(from the start's thread of the job logs):

- A folder that holds nothing, or only the folders of lists (`files/`, `collections/`,
  `aside/`, `kept/`) with nothing in them but the lists' lock file `.lock`, is removed, through
  `file_io::remove_job_log` with the proof that the look was sure, as decision 3 says.
- A folder that holds anything else (a log, a list a log left, a link where a folder of lists
  was) is left as it is, and the start tells once, in each window's start, that Glimt 0.94 puts
  it right. Nothing is followed through a link.
- A folder that cannot be looked at is left, and the next start looks again.
- A `from-log` record removes only a log in `jobs/` (section 4). A kill of 0.93 or 0.94 between
  the new log's write and the old log's removal leaves the old log in its folder; 0.95 tells
  about it like any other, and a start of 0.94 removes it unread, as its job log names it.

A 0.92 window that runs at the same moment as a 0.95 start could make a log in an old folder
between the look and the removal, and that log would go with the folder. That needs two
versions started at the same moment, and loses only a log, not a file or a mark that was there
before the job: it is hardening, not a must.
