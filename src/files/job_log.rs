//! The job log: one file in `$XDG_STATE_HOME/glimt/jobs/` for each job that changes files, written
//! before and after its steps, so that the next start can put right a job that a kill cut short
//! (docs/design/log-format.md). Every field ends in a NUL byte, as a path can hold any other byte,
//! and an empty field ends a record. The first record is the header, with the format's version, so
//! that a later Glimt can add kinds of record, and an older one leaves a log of a higher version
//! alone.

use crate::files::base::step::StepFailed;
use crate::files::file_io::{FileFingerprint, Look, NotLocked, TMP_PREFIX, remove_job_log};
use crate::support::format::escaped_name;
use std::fs::File;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// The first field of every log. A file that does not start with it is no log.
pub(crate) const HEADER: &str = "glimt-job";

/// That this Glimt writes and reads. A record that changes the meaning of others raises it, and a
/// reader leaves a log of a higher version alone.
pub(crate) const VERSION: u32 = 1;

/// Pinned in src/frozen-1.0.txt.
pub(crate) const JOB_KINDS: [&str; 3] = ["rename", "delete", "rename-folder"];

/// Whose logs this Glimt no longer keeps: a Move and its Undo ("move", and "undo-move" of Glimt
/// 0.99.0), a Move to Trash ("trash"), an Undo from the trash ("undo-trash") and a Move Folder to
/// Trash ("trash-folder"). What such a log could still put right is best effort after a sudden end
/// (docs/adr/0011), so a start removes one that an older Glimt left, unread and untold
/// (`LogRead::Dropped`).
const DROPPED_JOB_KINDS: [&str; 5] = ["move", "undo-move", "trash", "undo-trash", "trash-folder"];

/// After the header, as `Record::kind` names them. Pinned in src/frozen-1.0.txt.
#[cfg(test)]
pub(crate) const RECORD_KINDS: [&str; 15] = [
    "folder",
    "step",
    "done",
    "tree",
    "marks",
    "aside",
    "kept",
    "written",
    "volume",
    "medium",
    "new-marks",
    "in-file-system",
    "followed",
    "left",
    "via",
];

/// In Glimt's state folder, pinned in src/frozen-1.0.txt.
const JOBS_FOLDER: &str = "jobs";

/// The longest log that is started or read: some 1.5 million steps. A test's is short, so that one
/// can be made.
const MAX_LOG_BYTES: u64 = if cfg!(test) {
    4 << 20
} else {
    crate::files::base::read::MAX_DECODE_BYTES
};

/// A path has at most 4,096 bytes on Linux, so a longer field is damage, and the read stops there
/// rather than fill the memory.
const MOST_FIELD_BYTES: u64 = 64 << 10;

/// A record with more is passed over.
const MOST_FIELDS: usize = 8;

/// For an empty log that no window holds to be taken for one whose header a kill cut off, and
/// removed. A log is locked a moment after it is made.
const EMPTY_LOG_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Stands for no path or no fingerprint. No path is "-", as every path is absolute.
const NONE: &str = "-";

/// After the header. A step's `number` is its place among the log's steps, counted from 0, and the
/// later records of a step name it by that number.
#[derive(Debug, PartialEq)]
pub(crate) enum Record {
    /// That the job's files are in, with its device and inode when the log was written, so that a
    /// start can tell another card at the same mount path.
    Folder {
        path: PathBuf,
        device: u64,
        inode: u64,
    },
    /// That a folder of a `Folder` record is on, where its file system keeps no inode (FAT, exFAT):
    /// the name udev gives the volume in /dev/disk/by-uuid, the serial number the card was
    /// formatted with. It is a record of its own, as Glimt 0.93.0 and 0.94.0 pass over a kind they
    /// do not know but drop a `folder` record with another number of fields.
    Volume {
        path: PathBuf,
        volume: std::ffi::OsString,
    },
    /// That a folder of a `Folder` record is on, on a block device, as "boot:sequence"
    /// (`file_io::medium_of_device`). It tells the card from another one in the same reader where
    /// no volume can be read, as in a Flatpak's sandbox, until the computer starts anew.
    Medium {
        path: PathBuf,
        medium: String,
    },
    /// Where a folder of a `Folder` record is in its file system
    /// (`mount_table::path_in_file_system`). It tells the folder from an empty mount point at its
    /// path, or above it, on the same disk: a bind mount of another folder of that disk that is not
    /// mounted yet (#270).
    InFileSystem {
        path: PathBuf,
        in_file_system: PathBuf,
    },
    /// About to be taken: its file, its new name (`None` for a delete), and the fingerprint of its
    /// file (`None` when there is none to take).
    Step {
        number: usize,
        from: PathBuf,
        to: Option<PathBuf>,
        fingerprint: Option<FileFingerprint>,
    },
    Done(usize),
    /// A folder about to be renamed (`to`) or trashed (`None`), with every file in it.
    Tree {
        from: PathBuf,
        to: Option<PathBuf>,
    },
    /// That the folder of the `Tree` record goes through on its way to a new name that differs only
    /// in case (`folder_ops::rename_folder_logged`). A start finds it there after a kill between
    /// the two renames. Glimt 0.118 and older pass over it and leave the folder at that name.
    Via {
        hidden: PathBuf,
    },
    /// Of the step's file, written before the marks file forgets them.
    Marks {
        number: usize,
        bits: u8,
        stars: u8,
    },
    /// The step's photo has its `sidecar` put aside under the name `hidden`.
    Aside {
        number: usize,
        sidecar: PathBuf,
        hidden: PathBuf,
    },
    /// The step must wait for a later start.
    Kept(usize),
    /// Glimt wrote the step's file anew in its place (a turn saved, a copy saved over it) after the
    /// step's record was written, and the file now has this fingerprint. It takes the place of an
    /// earlier one, so that a start does not take Glimt's own write for another program's file.
    Written {
        number: usize,
        fingerprint: FileFingerprint,
    },
    /// That the window knew at the step's new name when a Rename Many began, (0, 0) for none. A
    /// mark set there during the job differs from them, so it can be told from an old mark that a
    /// file gone from that name left behind. A plan of Glimt 0.98 or older has none, and its marks
    /// follow as they did then.
    NewMarks {
        number: usize,
        bits: u8,
        stars: u8,
    },
    /// The collections' entries follow a Rename Many that swaps or shifts names up to this step,
    /// the last of its first half: they are at the hidden names
    /// (`collections::follow_through_hidden_names`). A start takes them on from there, and never
    /// moves an entry that is at its new name already, which is the old name of another file.
    Followed(usize),
    /// A Rename Many ended with the names that the plan's first this many steps give the files: 0
    /// when the old names were put back, the steps done when the names were left as they are. A
    /// start only follows the marks and the collections' entries to those names again.
    Left(usize),
}

impl Record {
    /// One of `RECORD_KINDS`, and the fields as they are written.
    fn kind_and_fields(&self) -> (&'static str, Vec<Vec<u8>>) {
        let path = |p: &Path| p.as_os_str().as_bytes().to_vec();
        let maybe_path = |p: &Option<PathBuf>| p.as_deref().map_or(NONE.into(), path);
        let text = |t: &dyn ToString| t.to_string().into_bytes();
        match self {
            Record::Folder {
                path: folder,
                device,
                inode,
            } => ("folder", vec![path(folder), text(device), text(inode)]),
            Record::Volume {
                path: folder,
                volume,
            } => ("volume", vec![path(folder), volume.as_bytes().to_vec()]),
            Record::Medium {
                path: folder,
                medium,
            } => ("medium", vec![path(folder), medium.as_bytes().to_vec()]),
            Record::InFileSystem {
                path: folder,
                in_file_system,
            } => ("in-file-system", vec![path(folder), path(in_file_system)]),
            Record::Step {
                number,
                from,
                to,
                fingerprint,
            } => {
                let known = crate::files::journal::known_line(*fingerprint);
                let known = known.trim_end().as_bytes().to_vec();
                (
                    "step",
                    vec![text(number), path(from), maybe_path(to), known],
                )
            }
            Record::Done(number) => ("done", vec![text(number)]),
            Record::Tree { from, to } => ("tree", vec![path(from), maybe_path(to)]),
            Record::Via { hidden } => ("via", vec![path(hidden)]),
            Record::Marks {
                number,
                bits,
                stars,
            } => ("marks", vec![text(number), text(bits), text(stars)]),
            Record::Aside {
                number,
                sidecar,
                hidden,
            } => ("aside", vec![text(number), path(sidecar), path(hidden)]),
            Record::Kept(number) => ("kept", vec![text(number)]),
            Record::Written {
                number,
                fingerprint,
            } => {
                let known = crate::files::journal::known_line(Some(*fingerprint));
                let known = known.trim_end().as_bytes().to_vec();
                ("written", vec![text(number), known])
            }
            Record::NewMarks {
                number,
                bits,
                stars,
            } => ("new-marks", vec![text(number), text(bits), text(stars)]),
            Record::Followed(number) => ("followed", vec![text(number)]),
            Record::Left(count) => ("left", vec![text(count)]),
        }
    }

    /// `None` for a kind this Glimt does not know, for the wrong number of fields, and for a field
    /// that does not parse.
    fn parse(kind: &[u8], fields: &[Vec<u8>]) -> Option<Record> {
        let record = match (kind, fields) {
            (b"folder", [p, d, i]) => Record::Folder {
                path: absolute(p)?,
                device: number(d)?,
                inode: number(i)?,
            },
            (b"volume", [p, v]) => Record::Volume {
                path: absolute(p)?,
                volume: plain_name(v)?.into_os_string(),
            },
            (b"medium", [p, m]) => Record::Medium {
                path: absolute(p)?,
                medium: medium(m)?,
            },
            (b"in-file-system", [p, f]) => Record::InFileSystem {
                path: absolute(p)?,
                in_file_system: absolute(f)?,
            },
            (b"step", [n, from, to, known]) => Record::Step {
                number: number(n)?,
                from: absolute(from)?,
                to: maybe_absolute(to)?,
                fingerprint: match std::str::from_utf8(known).ok()? {
                    NONE => None,
                    line => Some(crate::files::journal::parse_known_line(line)?),
                },
            },
            (b"done", [n]) => Record::Done(number(n)?),
            (b"tree", [from, to]) => Record::Tree {
                from: absolute(from)?,
                to: maybe_absolute(to)?,
            },
            (b"via", [hidden]) => Record::Via {
                hidden: absolute(hidden)?,
            },
            (b"marks", [n, bits, stars]) => Record::Marks {
                number: number(n)?,
                bits: number(bits)?,
                stars: number(stars)?,
            },
            (b"aside", [n, sidecar, hidden]) => Record::Aside {
                number: number(n)?,
                sidecar: absolute(sidecar)?,
                hidden: absolute(hidden)?,
            },
            (b"kept", [n]) => Record::Kept(number(n)?),
            (b"written", [n, known]) => Record::Written {
                number: number(n)?,
                fingerprint: crate::files::journal::parse_known_line(
                    std::str::from_utf8(known).ok()?,
                )?,
            },
            (b"new-marks", [n, bits, stars]) => Record::NewMarks {
                number: number(n)?,
                bits: number(bits)?,
                stars: number(stars)?,
            },
            (b"followed", [n]) => Record::Followed(number(n)?),
            (b"left", [n]) => Record::Left(number(n)?),
            _ => return None,
        };
        Some(record)
    }

    /// `None` for a record that belongs to no step.
    fn step_number(&self) -> Option<usize> {
        match self {
            Record::Step { number, .. }
            | Record::Done(number)
            | Record::Marks { number, .. }
            | Record::Aside { number, .. }
            | Record::Kept(number)
            | Record::Written { number, .. }
            | Record::NewMarks { number, .. }
            | Record::Followed(number) => Some(*number),
            Record::Folder { .. }
            | Record::Volume { .. }
            | Record::Medium { .. }
            | Record::InFileSystem { .. }
            | Record::Tree { .. }
            | Record::Via { .. }
            | Record::Left(_) => None,
        }
    }
}

/// From a start's look at a path, or a write it made about a job log: a stick or share not mounted,
/// an empty mount point at a folder's path, a look or a write that failed. A log read with such an
/// answer stays for a later start.
#[derive(Debug, PartialEq)]
pub(crate) struct CannotTell;

/// The one type of every answer a start gives about a path or a write.
pub(crate) type AtStart<T> = Result<T, CannotTell>;

/// The proof that a job log may be removed, which `file_io::remove_job_log` takes. It is made only
/// by `Sure::of`, from an answer that was sure: a start's look or write about the log's files
/// (`AtStart`), a write of the log that it depends on, or the start of a job of this window, which
/// tells its own failures.
pub(crate) struct Sure(());

impl Sure {
    /// `None` when `answer` was not sure.
    pub(crate) fn of<T, E>(answer: &Result<T, E>) -> Option<Sure> {
        answer.is_ok().then_some(Sure(()))
    }
}

/// `jobs/` in Glimt's state folder, whose entries a start reads as the logs that a kill left. Only
/// this module makes one (`jobs_dir`), so no other module can hand a start's readers a folder of
/// the user's, whose files they would take for logs and remove (`JobLogPath`).
#[derive(Debug)]
pub(crate) struct JobsFolder(PathBuf);

impl JobsFolder {
    #[cfg(test)]
    pub(crate) fn in_a_test(dir: &Path) -> JobsFolder {
        JobsFolder(dir.to_path_buf())
    }

    /// Only the regular files, in no order. An entry whose kind cannot be told is passed over, and
    /// so is a link or a pipe planted there. A folder that cannot be read has none.
    pub(crate) fn log_files(&self) -> Vec<JobLogPath> {
        (self.entries().into_iter())
            .filter(|(entry, _)| crate::files::file_io::entry_kind(entry).is_surely_file())
            .map(|(_, path)| path)
            .collect()
    }

    /// In no order. The folder is read through the folder opened, so a `jobs/` that is itself a
    /// link has none, and no start removes a file in the folder it leads to (#354). Neither has a
    /// folder that cannot be read, and neither is told. A link put at `jobs/` after the read, by
    /// another program of the user, is still followed by the steps on the paths given.
    fn entries(&self) -> Vec<(std::fs::DirEntry, JobLogPath)> {
        let entries = crate::files::file_io::entries_not_through_link(&self.0);
        (entries.into_iter().flatten())
            .map(|(entry, path)| (entry, JobLogPath(path)))
            .collect()
    }
}

impl std::ops::Deref for JobsFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for JobsFolder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// Of a job log or a plan of Rename Many, or of a folder or a list of the logs of Glimt 0.92 and
/// older, which `file_io::remove_job_log` takes. Only this module makes one, for the log and the
/// hidden folder that `JobLog::start` makes and for what the start's readers find, so no other
/// module can give a file of the user's as a job log to be removed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JobLogPath(PathBuf);

impl JobLogPath {
    #[cfg(test)]
    pub(crate) fn in_a_test(path: &Path) -> JobLogPath {
        JobLogPath(path.to_path_buf())
    }
}

impl std::ops::Deref for JobLogPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for JobLogPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// Being written, and held locked while its job runs, so that no other window takes it for one that
/// a kill cut short.
pub(crate) struct JobLog {
    path: JobLogPath,
    file: File,
    /// That the log may be removed: there for the log of a job of this window, and for a log found
    /// at the start only once it was read surely (`read_surely`).
    sure: Option<Sure>,
    /// The names, `from` and `to`, of the last `step` or `tree` record written, without which a
    /// failed step keeps the log (`note_last_step_failed`). `None` when there is none, or when the
    /// write of the last one failed.
    last_step: Option<(PathBuf, Option<PathBuf>)>,
}

impl JobLog {
    /// As `start` does.
    pub(crate) fn start_new(dir: &Path, job: &str, first: &[Record]) -> std::io::Result<JobLog> {
        JobLog::start(dir, job, first)
    }

    /// A new log in `dir`, locked, with its header and the `first` records (the `folder` ones).
    /// They are on disk, with the log's name and its folder's, before this returns, so that the
    /// job's first step never comes before them. After an error no log is left. The header holds
    /// the time now, as the time its job began.
    ///
    /// The log is made, locked and written in a hidden folder of its own inside `dir`, and only
    /// then renamed into `dir`. The lock goes with it, as a flock belongs to the open file, also on
    /// NFS, where it is a lock of the whole file. Every reader of `dir` passes over folders, so
    /// another window's start never opens and locks a log that is not locked yet.
    fn start(dir: &Path, job: &str, first: &[Record]) -> std::io::Result<JobLog> {
        let began = Began::now();
        use crate::files::file_io::sync_folder_of;
        let job = (JOB_KINDS.iter().find(|kind| **kind == job))
            .ok_or_else(|| std::io::Error::other(format!("no job of kind {job}")))?;
        let mut bytes = header_bytes(job, began.0, crate::support::instance::instance_id());
        bytes.extend(records_bytes(first));
        // With room for the records of what is done, which are far shorter than the steps.
        if bytes.len() as u64 > MAX_LOG_BYTES / 4 * 3 {
            return Err(too_large_a_log());
        }
        std::fs::create_dir_all(dir)?;
        // A job of this window tells its own failures, so its log may be removed, and so may its
        // hidden folder.
        let started: std::io::Result<()> = Ok(());
        let name = crate::files::journal::new_name();
        let path = JobLogPath(dir.join(&name));
        let hidden = JobLogPath(crate::files::file_io::tmp_path(&path));
        std::fs::create_dir(&hidden)?;
        let made = hidden.join(&name);
        let new = crate::files::file_io::Opening::New;
        // No other window holds it, unless one locked it in the moment before, which is told as the
        // error.
        let locked = match crate::files::file_io::open_if_unlocked(&made, new) {
            Ok(file) => Ok(file),
            Err(NotLocked::HeldByAnother) => Err(std::io::ErrorKind::WouldBlock.into()),
            Err(NotLocked::Gone) => Err(std::io::ErrorKind::NotFound.into()),
            Err(NotLocked::Failed(e)) => Err(e),
        };
        let renamed = locked.and_then(|mut file: File| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            // For a simulated share that plays a power cut, under the name the log takes next.
            #[cfg(test)]
            crate::support::test_support::simulated_share_synced(&path, bytes.len() as u64);
            // A plain rename keeps the open file under its new name. `rename_never_over` would link
            // and unlink on NFS and sshfs, which keep a file unlinked while open as a hidden one,
            // and the hidden folder could not be removed. No file is at `path`, as `new_name` never
            // gives a name twice.
            #[allow(clippy::disallowed_methods)] // Glimt's own: a new log to a name no file has
            std::fs::rename(&made, &path)?;
            Ok(file)
        });
        // With it goes a log that was not renamed, as a kill that left it there would leave no log
        // either. A failure is told.
        if let Some(sure) = Sure::of(&started) {
            remove_job_log(&hidden, sure);
        }
        let file = renamed?;
        let sure = Sure::of(&started);
        let mut log = JobLog {
            path,
            file,
            sure,
            last_step: last_step_in(first),
        };
        let written = sync_folder_of(&log.path).and_then(|()| sync_folder_of(dir));
        match written {
            Ok(()) => Ok(log),
            // The job does not start when its log's name may not be on disk. The log names no step
            // yet, so nothing is lost with it, and a failure is told.
            Err(e) => {
                if let Some(sure) = log.end_of_job() {
                    remove_job_log(&log.path, sure);
                }
                Err(e)
            }
        }
    }

    /// In one write, not synced. A kill keeps what was written, and a power cut that drops it
    /// leaves a log that tells less was done than was.
    pub(crate) fn add_records(&mut self, records: &[Record]) -> std::io::Result<()> {
        let written = self.file.write_all(&records_bytes(records));
        if let Some(step) = last_step_in(records) {
            self.last_step = written.is_ok().then_some(step);
        }
        written
    }

    /// In one write, on disk before it returns: for a record that a power cut must not lose
    /// (`aside`, `marks`, `place`, the middle of a swap), before the change it is about.
    pub(crate) fn add_records_synced(&mut self, records: &[Record]) -> std::io::Result<()> {
        self.add_records(records)?;
        self.file.sync_all()?;
        // For a simulated share that plays a power cut. The log is written from its start on, so
        // its length is where its writes have got to.
        #[cfg(test)]
        crate::support::test_support::simulated_share_synced(
            &self.path,
            std::io::Seek::stream_position(&mut self.file)?,
        );
        Ok(())
    }

    /// When its job is over and what it changed has been written. Lets go of its lock.
    pub(crate) fn remove_log(mut self) -> bool {
        (self.end_of_job()).is_some_and(|sure| remove_job_log(&self.path, sure))
    }

    /// As a start found it, held locked as `file`, of this format or of an older one. It is written
    /// to no more.
    pub(crate) fn found(path: JobLogPath, file: File) -> JobLog {
        JobLog {
            path,
            file,
            sure: None,
            last_step: None,
        }
    }

    /// The start read it surely, so it may be removed once what it says has been written.
    pub(crate) fn read_surely(mut self, sure: Sure) -> JobLog {
        self.sure = Some(sure);
        self
    }

    /// As the step judged it where it was made (`file_io::Stepped`). When the step may have been
    /// done all the same, a share that lost its answer say, the log stays on disk for the next
    /// start, which judges the step by what it finds there. A log without a step it could write
    /// stays too.
    pub(crate) fn note_last_step_failed(&mut self, failed: StepFailed) {
        match (&self.last_step, failed) {
            (None, _) | (Some(_), StepFailed::MayHaveBeenDone) => self.keep_for_the_next_start(),
            (Some(_), StepFailed::SurelyNot) => {}
        }
    }

    /// Because the job could not tell what one of its steps did. No end of the job removes it, and
    /// once it is dropped it is unlocked, as a log that a kill left.
    pub(crate) fn keep_for_the_next_start(&mut self) {
        self.sure = None;
    }

    /// The one way a log's proof leaves it. `None` when a step of the job could not tell what it
    /// did (`note_last_step_failed`, `keep_for_the_next_start`), and for a log found at the start
    /// that was not read surely, so that the log stays.
    pub(crate) fn end_of_job(&mut self) -> Option<Sure> {
        self.sure.take()
    }

    pub(crate) fn path(&self) -> &JobLogPath {
        &self.path
    }

    /// The file holds the lock while it stays open.
    #[cfg(test)]
    pub(crate) fn into_path_and_file(self) -> (JobLogPath, File) {
        (self.path, self.file)
    }
}

/// That no running window holds locked, which a kill cut short.
pub(crate) struct FoundLog {
    pub(crate) log: JobLog,
    pub(crate) job: &'static str,
    pub(crate) read_as: crate::files::journal::ReadAtStart,
    pub(crate) records: Vec<Record>,
}

/// As the log's header holds it, in nanoseconds since 1970. Only a new log (`JobLog::start_new`)
/// and a read of a log make one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Began(u128);

impl Began {
    fn now() -> Began {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Began(now.map_or(0, |d| d.as_nanos()))
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum LogRead {
    /// Of this version: the kind of its job, one of `JOB_KINDS`, the time it was started in
    /// nanoseconds since 1970, the instance of the window that wrote it, and its records.
    Log {
        job: &'static str,
        started: Began,
        instance: String,
        records: Vec<Record>,
    },
    /// Of a higher version, which a later Glimt wrote. It is left alone, on disk.
    Newer(u32),
    /// Of a kind in `DROPPED_JOB_KINDS`.
    Dropped,
    /// The header is missing, damaged or of a kind of job this Glimt does not know.
    NotALog,
}

/// Why `read_job_log_without_lock` read no log. Only a log gone from its name is another window's
/// work. An error is told by each caller, and never taken for that (#371).
#[derive(Debug)]
pub(crate) enum NotRead {
    /// A window that put it right removed it.
    Gone,
    /// It could not be opened or read.
    Failed(std::io::Error),
}

/// The names, `from` and `to`, of the last `step` or `tree` record.
fn last_step_in(records: &[Record]) -> Option<(PathBuf, Option<PathBuf>)> {
    records.iter().rev().find_map(|record| match record {
        Record::Step { from, to, .. } | Record::Tree { from, to } => {
            Some((from.clone(), to.clone()))
        }
        _ => None,
    })
}

/// In Glimt's state folder.
pub(crate) fn jobs_dir() -> Option<JobsFolder> {
    crate::files::base::xdg::xdg_dir("XDG_STATE_HOME", ".local/state", "glimt")
        .map(|d| JobsFolder(d.join(JOBS_FOLDER)))
}

/// When no running window holds it locked. Returns the log opened, which holds its lock while it
/// stays open, and what was read, or why it gave none. Only a regular file is opened, never through
/// a link, and it is read as a stream of at most `MAX_LOG_BYTES`.
pub(crate) fn read_job_log(
    path: &Path,
) -> Result<(File, LogRead), crate::files::file_io::NotLocked> {
    use crate::files::file_io::{Opening, open_if_unlocked};
    let file = open_if_unlocked(path, Opening::Existing)?;
    let read = parse_whole_job_log(&file).map_err(NotLocked::Failed)?;
    Ok((file, read))
}

/// As `read_job_log`, without taking the lock: for a caller that holds it already through a file of
/// its own, or that only looks.
pub(crate) fn read_job_log_without_lock(path: &Path) -> Result<LogRead, NotRead> {
    let file = crate::files::base::read::open_regular(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => NotRead::Gone,
        _ => NotRead::Failed(e),
    })?;
    parse_whole_job_log(&file).map_err(NotRead::Failed)
}

/// With an error for a log longer than `MAX_LOG_BYTES`. Cut off, it would tell that less was done
/// than was, and be removed with photos still under the job's hidden names.
fn parse_whole_job_log(file: &File) -> std::io::Result<LogRead> {
    let bounded = std::io::Read::take(file, MAX_LOG_BYTES);
    let mut reader = std::io::BufReader::new(bounded);
    // The parser is fed broken logs in survives_broken_job_logs.
    let read = parse_job_log(&mut reader)?;
    match reader.get_ref().limit() {
        0 => Err(too_large_a_log()),
        _ => Ok(read),
    }
}

fn too_large_a_log() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        "too many files for one job's log",
    )
}

/// Those in `dir` that no running window holds locked, each held locked until it is removed or let
/// go. A log of a higher version, of a kind of job this Glimt does not know, or of a kind that the
/// start has no reader for (`journal::read_at_start`), is left on disk for a Glimt that can finish
/// it, and the user is told once. A log of `DROPPED_JOB_KINDS` is removed unread and untold.
/// Otherwise only an empty file older than `EMPTY_LOG_AGE` is removed, which a kill between the
/// making of a log and its header left, and a hidden folder as old that a kill left inside
/// `JobLog::start`.
pub(crate) fn logs_left_by_a_kill(dir: &JobsFolder) -> Vec<FoundLog> {
    let (mut found, mut left_alone) = (Vec::new(), 0);
    for (entry, path) in dir.entries() {
        // An entry whose kind cannot be told is left for a later start.
        let kind = match crate::files::file_io::entry_kind(&entry) {
            Look::There(kind, _) => kind,
            Look::Gone(_) | Look::CannotTell(..) => continue,
        };
        // `JobLog::start` was making a log in it when a kill came. The log names no step yet, so
        // nothing is lost with the folder, which goes once no start can still be making it. A link
        // is not followed.
        if kind.is_dir()
            && entry
                .file_name()
                .as_bytes()
                .starts_with(TMP_PREFIX.as_bytes())
        {
            let age = (crate::files::file_io::look_at_entry(&entry).metadata().ok())
                .and_then(|meta| meta.modified().ok())
                .and_then(|made| made.elapsed().ok());
            let is_old = age.filter(|age| *age > EMPTY_LOG_AGE).ok_or(CannotTell);
            if let Some(sure) = Sure::of(&is_old) {
                remove_job_log(&path, sure);
            }
            continue;
        }
        // A pipe or a link planted in the state folder is no log.
        if !kind.is_file() {
            continue;
        }
        // A log that a running window holds, or that another window put right and removed
        // meanwhile, is passed over. One that cannot be opened or read is told, once at each start,
        // and left for a later one (`journal::cut_short_plans_in`, which reads the plans after
        // this, tells it no second time).
        let (file, read) = match read_job_log(&path) {
            Ok(read) => read,
            Err(NotLocked::HeldByAnother | NotLocked::Gone) => continue,
            Err(NotLocked::Failed(e)) => {
                crate::files::file_io::save_failed(crate::tf!(
                    "{name}: {e}",
                    name = escaped_name(&*path),
                    e
                ));
                continue;
            }
        };
        // A log that another window put right and removed has no name any more. A failed look at
        // the open file says nothing, and the log is left for a later start.
        let Ok(Some(meta)) = metadata_while_named(&file) else {
            continue;
        };
        match read {
            LogRead::Log { job, records, .. } => match crate::files::journal::read_at_start(job) {
                Some(read_as) => found.push(FoundLog {
                    log: JobLog::found(path, file),
                    job,
                    read_as,
                    records,
                }),
                None => left_alone += 1,
            },
            // Its lock is held here, so no running window of an older Glimt still writes it.
            LogRead::Dropped => {
                remove_job_log(&path, Sure(()));
            }
            LogRead::NotALog if meta.len() == 0 => {
                let age = meta.modified().ok().and_then(|made| made.elapsed().ok());
                let is_old = age.filter(|age| *age > EMPTY_LOG_AGE).ok_or(CannotTell);
                if let Some(sure) = Sure::of(&is_old) {
                    remove_job_log(&path, sure);
                }
            }
            LogRead::Newer(_) | LogRead::NotALog => left_alone += 1,
        }
    }
    if left_alone > 0 {
        crate::files::file_io::save_failed(crate::tf!(
            "{folder} holds logs that a newer Glimt left, or that this Glimt cannot read. They are kept for a Glimt that can finish them.",
            folder = escaped_name(&**dir)
        ));
    }
    found
}

/// `None` when the file has no name any more. A failed look is passed on, as it says nothing about
/// the name.
fn metadata_while_named(file: &File) -> std::io::Result<Option<std::fs::Metadata>> {
    use std::os::unix::fs::MetadataExt;
    let meta = crate::files::file_io::look_at_open(file).metadata()?;
    Ok((meta.nlink() > 0).then_some(meta))
}

/// A record cut off at the end, by a kill or a full disk, is left out, as its last path may be cut
/// at a `/`. So is a record of a kind this Glimt does not know, one with a field that does not
/// parse, a step whose number does not come next, and a record about a step the log does not have
/// before it.
fn parse_job_log(reader: &mut impl std::io::BufRead) -> std::io::Result<LogRead> {
    let Some(header) = next_record(reader)? else {
        return Ok(LogRead::NotALog);
    };
    let version = header.get(1).and_then(|v| number::<u32>(v));
    match (header.first().map(Vec::as_slice), version) {
        (Some(word), Some(v)) if word == HEADER.as_bytes() && v > VERSION => {
            return Ok(LogRead::Newer(v));
        }
        (Some(word), Some(VERSION)) if word == HEADER.as_bytes() => {}
        _ => return Ok(LogRead::NotALog),
    }
    let [_, _, job, started, instance] = &header[..] else {
        return Ok(LogRead::NotALog);
    };
    if DROPPED_JOB_KINDS.iter().any(|kind| kind.as_bytes() == job) {
        return Ok(LogRead::Dropped);
    }
    let (Some(job), Some(started)) = (
        JOB_KINDS.iter().find(|kind| kind.as_bytes() == job),
        number(started),
    ) else {
        return Ok(LogRead::NotALog);
    };
    let mut records = Vec::new();
    let mut steps = 0;
    while let Some(fields) = next_record(reader)? {
        let Some((kind, fields)) = fields.split_first() else {
            continue;
        };
        let Some(record) = Record::parse(kind, fields) else {
            continue;
        };
        match (&record, record.step_number()) {
            (Record::Step { .. }, Some(n)) if n == steps => steps += 1,
            (Record::Step { .. }, _) => continue,
            (_, Some(n)) if n >= steps => continue,
            _ => {}
        }
        records.push(record);
    }
    Ok(LogRead::Log {
        job,
        started: Began(started),
        instance: String::from_utf8_lossy(instance).into_owned(),
        records,
    })
}

/// `None` at the end, for a record cut off there, and for a field longer than `MOST_FIELD_BYTES`,
/// after which nothing more is read. A record with more than `MOST_FIELDS` fields is read to its
/// end and given as no fields.
fn next_record(reader: &mut impl std::io::BufRead) -> std::io::Result<Option<Vec<Vec<u8>>>> {
    let mut fields = Vec::new();
    let mut is_too_long = false;
    loop {
        let mut field = Vec::new();
        crate::files::base::read::read_until_limited(reader, MOST_FIELD_BYTES, 0, &mut field)?;
        if field.pop() != Some(0) {
            return Ok(None);
        }
        if field.is_empty() {
            return Ok(Some(if is_too_long { Vec::new() } else { fields }));
        }
        if fields.len() == MOST_FIELDS {
            is_too_long = true;
        } else {
            fields.push(field);
        }
    }
}

/// Every control character in the window's name `instance` is written as `_`, as a NUL byte or a
/// line break would end its field or the record early. The name is only told, never looked up.
fn header_bytes(job: &str, nanos: u128, instance: &str) -> Vec<u8> {
    let instance: String = (instance.chars())
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    let nanos = nanos.to_string();
    let version = VERSION.to_string();
    let header = [HEADER, &version, job, &nanos, &instance];
    let mut bytes = Vec::new();
    add_record(&mut bytes, &header.map(|field| field.as_bytes().to_vec()));
    bytes
}

fn records_bytes(records: &[Record]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for record in records {
        let (kind, fields) = record.kind_and_fields();
        add_record(
            &mut bytes,
            &[vec![kind.as_bytes().to_vec()], fields].concat(),
        );
    }
    bytes
}

/// Each field with its NUL, and the empty field that ends the record.
fn add_record(bytes: &mut Vec<u8>, fields: &[Vec<u8>]) {
    for field in fields {
        bytes.extend(field);
        bytes.push(0);
    }
    bytes.push(0);
}

/// `None` for a path that is not absolute or holds `..`, as a log is read as untrusted text.
fn absolute(field: &[u8]) -> Option<PathBuf> {
    let path = Path::new(std::ffi::OsStr::from_bytes(field));
    let is_plain = path.components().all(|c| c != Component::ParentDir);
    (path.is_absolute() && is_plain).then(|| path.to_path_buf())
}

/// As `absolute`, or `Some(None)` for "-".
fn maybe_absolute(field: &[u8]) -> Option<Option<PathBuf>> {
    match field {
        b"-" => Some(None),
        path => absolute(path).map(Some),
    }
}

/// `None` for a name that is empty, holds a `/`, or is `.` or `..`.
fn plain_name(field: &[u8]) -> Option<PathBuf> {
    let is_plain = !field.is_empty() && !field.contains(&b'/') && field != b"." && field != b"..";
    is_plain.then(|| PathBuf::from(std::ffi::OsStr::from_bytes(field)))
}

/// `None` for text that is not "boot:sequence" (`Record::Medium`): a boot's id of hex digits and
/// dashes, and a number.
fn medium(field: &[u8]) -> Option<String> {
    let (boot, sequence) = std::str::from_utf8(field).ok()?.split_once(':')?;
    let is_boot = !boot.is_empty() && boot.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    (is_boot && sequence.parse::<u64>().is_ok()).then(|| format!("{boot}:{sequence}"))
}

fn number<T: std::str::FromStr>(field: &[u8]) -> Option<T> {
    std::str::from_utf8(field).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{LogRead, NotLocked, Record};
    use crate::files::file_io;
    use crate::support::test_support::{SimulatedShare, broken, temp_dir};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    /// Risk: a log cut off where its reader stops tells that less was done, and is removed with
    /// photos left under the job's hidden names.
    #[test]
    fn a_log_too_long_to_be_read_whole_is_refused() {
        let dir = temp_dir();
        let step = |number| Record::Step {
            number,
            from: PathBuf::from("/photos").join("a".repeat(200)),
            to: Some(PathBuf::from("/photos").join("b".repeat(200))),
            fingerprint: None,
        };
        let steps: Vec<Record> = (0..12_000).map(step).collect();
        let refused = super::JobLog::start_new(&dir, "rename", &steps).err();
        let kind = refused.map(|e| e.kind());
        assert_eq!(kind, Some(std::io::ErrorKind::FileTooLarge));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        let log = dir.join("long");
        let mut bytes = super::header_bytes("rename", 1, "x");
        bytes.extend(super::records_bytes(&steps));
        fs::write(&log, &bytes).unwrap();
        let read = super::read_job_log_without_lock(&log);
        assert!(matches!(read, Err(super::NotRead::Failed(_))));
        assert!(matches!(
            super::read_job_log(&log),
            Err(NotLocked::Failed(_))
        ));
    }

    /// With the steps their numbers name before them.
    fn every_record() -> Vec<Record> {
        let p = PathBuf::from;
        vec![
            Record::Folder {
                path: p("/photos"),
                device: 2049,
                inode: 77,
            },
            Record::Step {
                number: 0,
                from: p("/photos/a.jpg"),
                to: Some(p("/photos/b.jpg")),
                fingerprint: Some((Some((2049, 78)), 1234, (1_700_000_000, 5))),
            },
            Record::Step {
                number: 1,
                from: p("/photos/c d\n.jpg"),
                to: None,
                fingerprint: None,
            },
            Record::Done(0),
            Record::Tree {
                from: p("/photos/old"),
                to: None,
            },
            Record::Marks {
                number: 1,
                bits: 5,
                stars: 3,
            },
            Record::Aside {
                number: 1,
                sidecar: p("/photos/c d.xmp"),
                hidden: p("/photos/.glimt-rename-1"),
            },
            Record::Kept(1),
            Record::Tree {
                from: p("/photos/new"),
                to: Some(p("/photos/newer")),
            },
            Record::Written {
                number: 0,
                fingerprint: (None, 99, (1_700_000_001, 0)),
            },
            Record::Medium {
                path: p("/card/DCIM"),
                medium: "0f5e8c2a-1b3d-4e6f-8a9b-0c1d2e3f4a5b:42".into(),
            },
            Record::NewMarks {
                number: 1,
                bits: 3,
                stars: 4,
            },
            Record::InFileSystem {
                path: p("/home/u/photos/2024"),
                in_file_system: p("/srv/photos/2024"),
            },
            Record::Followed(0),
            Record::Left(1),
            Record::Via {
                hidden: p("/photos/.glimt-rename-x-folder"),
            },
            Record::Volume {
                path: p("/card/DCIM"),
                volume: "1234-ABCD".into(),
            },
        ]
    }

    /// Of a Move.
    fn log_bytes(version: &str, records: &[Record]) -> Vec<u8> {
        let mut bytes = format!("glimt-job\0{version}\0delete\09\0w1\0\0").into_bytes();
        bytes.extend(super::records_bytes(records));
        bytes
    }

    fn parsed(bytes: &[u8]) -> LogRead {
        super::parse_job_log(&mut std::io::Cursor::new(bytes)).unwrap()
    }

    fn records_of(bytes: &[u8]) -> Vec<Record> {
        match parsed(bytes) {
            LogRead::Log { records, .. } => records,
            other => panic!("not read as a log: {other:?}"),
        }
    }

    /// Through a log on disk. The writer holds it locked, and the reader reads it once the writer
    /// has let it go.
    #[test]
    fn every_record_kind_is_read_back_as_written() {
        let own = temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let records = every_record();
        let kinds: Vec<&str> = records.iter().map(|r| r.kind_and_fields().0).collect();
        for kind in super::RECORD_KINDS {
            assert!(kinds.contains(&kind), "no {kind} record in the test");
        }
        let (first, rest) = records.split_at(2);
        let mut log = super::JobLog::start_new(&dir, "rename-folder", first).unwrap();
        let (steps, synced) = rest.split_at(3);
        log.add_records(steps).unwrap();
        log.add_records_synced(synced).unwrap();
        let path = log.path.clone();
        let refused = super::read_job_log(&path).map(|_| ());
        assert!(
            matches!(refused, Err(NotLocked::HeldByAnother)),
            "{refused:?}"
        );
        drop(log);
        let (held, read) = super::read_job_log(&path).unwrap();
        let LogRead::Log {
            job,
            instance,
            records: read_back,
            ..
        } = read
        else {
            panic!("not read as a log: {read:?}");
        };
        assert_eq!(job, "rename-folder");
        assert_eq!(instance, crate::support::instance::instance_id());
        assert_eq!(read_back, records);
        drop(held);
        let log = super::JobLog::start_new(&dir, "delete", &[]).unwrap();
        let path = log.path.clone();
        assert!(log.remove_log());
        assert!(file_io::is_surely_gone(&path));
        assert!(super::JobLog::start_new(&dir, "copy", &[]).is_err());
    }

    /// Risk: a log cut off anywhere loses a record that was whole, or gives the one cut off, whose
    /// last path may end at a `/`.
    #[test]
    fn a_record_cut_off_by_a_kill_is_left_out() {
        let records = every_record();
        let whole = log_bytes("1", &records);
        let header = log_bytes("1", &[]).len();
        for cut in header..=whole.len() {
            let whole_records = (0..=records.len())
                .filter(|&n| header + super::records_bytes(&records[..n]).len() <= cut)
                .max()
                .unwrap();
            assert_eq!(records_of(&whole[..cut]), records[..whole_records], "{cut}");
        }
        let mut torn = log_bytes("1", &records[..3]);
        torn.extend(b"step\x001\0/photos/b/");
        assert_eq!(records_of(&torn), records[..3]);
        assert_eq!(parsed(b"glimt-job\x001\0delete\09\0w1\0"), LogRead::NotALog);
    }

    /// The records around it are kept, and a volume with a `/` is refused too.
    #[test]
    fn relative_paths_and_dot_dot_are_refused() {
        let good = log_bytes("1", &every_record()[..3]);
        for bad in [
            &b"tree\0/photos/old\0../x\0\0"[..],
            b"step\x001\0/photos/a.jpg\0photos/b.jpg\0-\0\0",
            b"aside\x000\0/p/a.xmp\0/p/../q/.h\0\0",
            b"volume\0/card\0../1234-ABCD\0\0",
        ] {
            let mut bytes = good.clone();
            bytes.extend(bad);
            bytes.extend(super::records_bytes(&[Record::Done(0)]));
            let mut expected = every_record();
            expected.truncate(3);
            expected.push(Record::Done(0));
            assert_eq!(records_of(&bytes), expected, "{}", bad.escape_ascii());
        }
    }

    /// The files it names stay where they are, and one that a running window of an older Glimt
    /// holds is left alone. Risk: such a log is kept for good as one of a kind this Glimt cannot
    /// read, and told at every start, or a log that a running window still writes is taken from it.
    #[test]
    fn a_log_of_a_dropped_kind_is_removed_unread() {
        let dir = temp_dir();
        let (from, to) = (dir.join("a.jpg"), dir.join("sub/a.jpg"));
        fs::write(&from, "a").unwrap();
        let step = Record::Step {
            number: 0,
            from: from.clone(),
            to: Some(to.clone()),
            fingerprint: None,
        };
        let logs = dir.join("jobs");
        fs::create_dir(&logs).unwrap();
        let dropped = ["move", "undo-move", "trash", "undo-trash", "trash-folder"];
        let left: Vec<PathBuf> = (1..=dropped.len())
            .map(|n| logs.join(format!("1-{n}")))
            .collect();
        let held = logs.join("2-1");
        let logs_of = left.iter().zip(dropped).chain([(&held, "trash")]);
        for (path, kind) in logs_of {
            let mut bytes = format!("glimt-job\x001\0{kind}\09\0w1\0\0").into_bytes();
            bytes.extend(super::records_bytes(std::slice::from_ref(&step)));
            fs::write(path, bytes).unwrap();
            assert_eq!(parsed(&fs::read(path).unwrap()), LogRead::Dropped);
        }
        let opening = file_io::Opening::Existing;
        let lock = file_io::open_if_unlocked(&held, opening).unwrap();
        let _ = file_io::take_saves_failed();
        let found = super::logs_left_by_a_kill(&super::JobsFolder::in_a_test(&logs));
        assert!(found.is_empty());
        assert_eq!(file_io::take_saves_failed(), Vec::<String>::new());
        for (path, kind) in left.iter().zip(dropped) {
            assert!(!path.exists(), "a log of the dropped kind {kind} stayed");
        }
        assert!(held.exists(), "a log that a running window holds went");
        assert!(from.exists() && !to.exists());
        drop(lock);
    }

    /// A kind they know has the number of fields their parser matches, as it drops a record with
    /// another number, and a start of theirs would read a log without its `folder` records as one
    /// that noted no folder (#266).
    #[test]
    fn every_record_is_read_by_the_last_releases_or_passed_over() {
        // The kinds and numbers of fields of `Record::parse` in v0.93.0 and v0.94.0.
        let read_by_0_94 = [
            ("folder", 3),
            ("shown", 1),
            ("step", 4),
            ("done", 1),
            ("tree", 2),
            ("trashed", 3),
            ("marks", 3),
            ("place", 2),
            ("aside", 3),
            ("kept", 1),
            ("old-log", 1),
            ("found", 1),
            ("written", 2),
        ];
        for record in every_record() {
            let (kind, fields) = record.kind_and_fields();
            if let Some((_, count)) = read_by_0_94.iter().find(|(old, _)| *old == kind) {
                assert_eq!(fields.len(), *count, "{kind}");
            }
        }
        let volume = every_record().into_iter().last().unwrap();
        assert!(matches!(volume, Record::Volume { .. }));
        assert!(!read_by_0_94.iter().any(|(kind, _)| *kind == "volume"));
        // This parser passes over a kind it does not know, as theirs does, and keeps the rest.
        let mut bytes = log_bytes("1", &every_record()[..3]);
        bytes.extend(b"later-kind\0/card\0x\0\0");
        bytes.extend(super::records_bytes(&[Record::Done(0)]));
        let mut expected = every_record();
        expected.truncate(3);
        expected.push(Record::Done(0));
        assert_eq!(records_of(&bytes), expected);
    }

    /// Also when its header has more fields. A file whose header is not this format's is no log.
    #[test]
    fn a_higher_version_is_left_alone() {
        assert_eq!(parsed(&log_bytes("2", &every_record())), LogRead::Newer(2));
        let longer = b"glimt-job\x002\0delete\09\0w1\0more\0\0new-kind\0x\0\0";
        assert_eq!(parsed(longer), LogRead::Newer(2));
        for not_a_log in [
            &b""[..],
            b"\0",
            b"glimt-job\x000\0delete\09\0w1\0\0",
            b"glimt-job\x001\0copy\09\0w1\0\0",
            b"glimt-jobs\x001\0delete\09\0w1\0\0",
        ] {
            assert_eq!(parsed(not_a_log), LogRead::NotALog);
        }
        assert!(matches!(parsed(&log_bytes("1", &[])), LogRead::Log { .. }));
    }

    /// An empty file and a hidden folder older than a minute that a kill left are removed (#273). A
    /// log a running window holds is passed over, and so is a hidden folder made a moment ago.
    #[test]
    fn a_start_leaves_the_logs_it_cannot_read_and_tells_once() {
        let own = temp_dir();
        // Not there yet.
        let dir = own.join("new");
        let held = super::JobLog::start_new(&dir, "delete", &[]).unwrap();
        let left = super::JobLog::start_new(&dir, "rename-folder", &[]).unwrap();
        drop(left);
        let (newer, unknown, empty) = (dir.join("newer"), dir.join("unknown"), dir.join("empty"));
        fs::write(&newer, log_bytes("2", &every_record())).unwrap();
        fs::write(&unknown, b"glimt-job\x001\0copy\09\0w1\0\0").unwrap();
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        let made = fs::File::create(&empty).unwrap();
        made.set_modified(hour_ago).unwrap();
        drop(made);
        let (killed, making) = (dir.join(".glimt-tmp-killed"), dir.join(".glimt-tmp-making"));
        for hidden in [&killed, &making] {
            fs::create_dir(hidden).unwrap();
            fs::write(hidden.join("log"), log_bytes("1", &[])).unwrap();
        }
        (fs::File::open(&killed).unwrap())
            .set_modified(hour_ago)
            .unwrap();
        let _ = file_io::take_saves_failed();
        let found = super::logs_left_by_a_kill(&super::JobsFolder::in_a_test(&dir));
        assert_eq!(
            found.iter().map(|f| f.job).collect::<Vec<_>>(),
            ["rename-folder"]
        );
        let told = file_io::take_saves_failed();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(newer.exists() && unknown.exists() && !empty.exists());
        assert!(!killed.exists() && making.join("log").exists());
        drop((found, held));
    }

    /// Risk: a link planted at `jobs/` makes a start remove files in another folder (#354).
    #[test]
    fn a_start_does_not_follow_jobs_through_a_link() {
        let dir = temp_dir();
        let (elsewhere, jobs) = (dir.join("elsewhere"), dir.join("jobs"));
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &jobs).unwrap();
        let (empty, hidden) = (elsewhere.join("empty"), elsewhere.join(".glimt-tmp-killed"));
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        fs::create_dir(&hidden).unwrap();
        for made in [
            fs::File::create(&empty).unwrap(),
            fs::File::open(&hidden).unwrap(),
        ] {
            made.set_modified(hour_ago).unwrap();
        }
        let _ = file_io::take_saves_failed();
        let folder = super::JobsFolder::in_a_test(&jobs);
        assert!(super::logs_left_by_a_kill(&folder).is_empty());
        assert!(folder.log_files().is_empty());
        assert!(
            empty.exists() && hidden.exists(),
            "removed through the link"
        );
        assert_eq!(file_io::take_saves_failed(), Vec::<String>::new());
    }

    /// Risk: a start that locks every file in the folder of the logs in the moment between the
    /// making of a new log and its lock keeps the job from starting.
    #[test]
    fn a_start_in_another_window_never_locks_a_new_log_first() {
        let dir = temp_dir();
        use crate::support::threads::lock_even_if_poisoned;
        let held = std::sync::Arc::new(std::sync::Mutex::new(None));
        let in_hook = (dir.clone(), held.clone());
        let share = SimulatedShare::over(&dir);
        share.before_new_file_is_locked(move |_| {
            let (dir, held) = in_hook;
            let files: Vec<fs::File> = (fs::read_dir(&dir).unwrap().flatten())
                .filter(|e| e.file_type().unwrap().is_file())
                .filter_map(|e| super::read_job_log(&e.path()).ok().map(|(file, _)| file))
                .collect();
            assert!(super::logs_left_by_a_kill(&super::JobsFolder::in_a_test(&dir)).is_empty());
            *lock_even_if_poisoned(&held) = Some(files);
        });
        let log = super::JobLog::start_new(&dir, "rename", &[]);
        drop(share);
        let held = lock_even_if_poisoned(&held).take().expect("the hook ran");
        let log = log.unwrap();
        assert!(held.is_empty(), "the start locked {} new log", held.len());
        assert_eq!(log.path().parent(), Some(dir.as_path()));
        let refused = super::read_job_log(log.path()).map(|_| ());
        assert!(
            matches!(refused, Err(NotLocked::HeldByAnother)),
            "{refused:?}"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "the hidden folder is gone"
        );
        drop(log);
    }

    /// Where a file unlinked while open is kept under a hidden name that cannot be removed (EBUSY).
    /// Risk: every start tells that its log could not be removed.
    #[test]
    fn a_start_on_a_share_without_rename_flags_tells_nothing() {
        let dir = temp_dir();
        let share = SimulatedShare::over(&dir);
        share.cannot_rename_in_one_step();
        share.unlinks_of_every_name_fail(libc::EBUSY);
        let log = super::JobLog::start_new(&dir, "rename", &[]);
        // The start renames its log in one plain rename, so it reaches neither rule.
        assert_eq!(share.take_rules_not_reached(), 2, "the log was linked");
        drop(share);
        let log = log.unwrap();
        assert_eq!(file_io::take_save_error(), None);
        let names: Vec<_> = (fs::read_dir(&dir).unwrap().flatten())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            names,
            [log.path().file_name().unwrap()],
            "only the log is left"
        );
        drop(log);
    }

    /// With a NUL byte or a line break in it. Risk: the log is taken for no log.
    #[test]
    fn an_instance_name_cannot_break_the_header() {
        let bytes = super::header_bytes("delete", 9, "w\0x\ny\r");
        let LogRead::Log { instance, .. } = parsed(&bytes) else {
            panic!("not read as a log");
        };
        assert_eq!(instance, "w_x_y_");
    }

    /// Every record read names only absolute paths with no `..`, and only steps that the log has
    /// before it.
    #[test]
    fn survives_broken_job_logs() {
        let seed = log_bytes("1", &every_record());
        for bytes in broken(&seed) {
            let LogRead::Log { records, .. } = parsed(&bytes) else {
                continue;
            };
            let mut steps = 0;
            for record in &records {
                if let Some(n) = record.step_number() {
                    assert!(n <= steps, "{record:?}");
                }
                if let Record::Step { .. } = record {
                    steps += 1;
                }
                let (_, fields) = record.kind_and_fields();
                for field in fields.iter().filter(|f| f.starts_with(b"/")) {
                    assert!(super::absolute(field).is_some(), "{record:?}");
                }
            }
        }
    }
}
