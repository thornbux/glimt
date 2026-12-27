//! A job in the background (`Job`): how far it is, its Stop, what it writes and the files it
//! holds back meanwhile. file_ops.rs starts the jobs and takes what they report.

use crate::support::format::{ShownText, count, thousands};
use crate::support::lang::tr;
use crate::support::threads::{Tellings, Told, Working};
use crate::tf;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

/// What a job writes: the files themselves (a move, delete or rename), new files from them (a
/// copy), or only their sidecars (keywords, comments, stars, a Lightroom import). It is named
/// where the job starts, so that no `bool` can say the one for the other.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum JobWrites {
    TheFiles,
    /// New files made from the files it holds, which it only reads, so their names stay (a Copy,
    /// Copy for Sharing). An add to a collection does not wait for it (`Waits::ForTheirNames`).
    Copies,
    /// New files that it holds the names of, made from nothing it holds (Export Frames). The
    /// list shows them as they come.
    NewFiles,
    /// The files must not be moved, renamed or deleted while it runs.
    TheirSidecars,
    /// Sidecars that nobody asked for (`new_sidecars`). The job stops after the file at hand when
    /// an operation on files or another job starts, and refuses none. It takes each sidecar under
    /// its lock, as other windows do.
    NewSidecars,
}

/// A file operation running in the background (copy, move, delete, keywords, a Lightroom
/// import). The status bar shows how far it is, and its Stop takes effect between files.
pub(crate) struct Job {
    /// "Copying", "Deleting" …, before "120 of 3,000".
    pub(crate) activity: ShownText,
    pub(crate) total: usize,
    pub(crate) done: AtomicUsize,
    /// Whether Stop was pressed. The job's `StopReader` holds it too, as long as it lives.
    stop: Arc<AtomicBool>,
    has_offered_stop: AtomicBool,
    pub(crate) started: Instant,
    /// Every job writes files, so closing waits for it as long as its thread holds the job.
    _writing: Working,
    /// What the job writes, the files or their sidecars.
    pub(super) writes: JobWrites,
    /// The files and folders the job changes. No other operation starts on them while it runs.
    pub(crate) held_back_files: FilesHeld,
}

impl Job {
    /// A job on `total` files, holding the writing count until it is dropped.
    pub(crate) fn new(
        activity: impl Into<ShownText>,
        total: usize,
        writes: JobWrites,
        held_back_files: Vec<PathBuf>,
    ) -> Job {
        Job {
            activity: activity.into(),
            total,
            done: AtomicUsize::new(0),
            stop: Arc::default(),
            has_offered_stop: AtomicBool::new(false),
            started: Instant::now(),
            _writing: Working::new(&crate::files::file_io::WRITING),
            writes,
            held_back_files: held_back_files.into(),
        }
    }

    /// Returns whether the job writes the sidecars of its files, which must then stay where
    /// they are while it runs.
    pub(crate) fn writes_sidecars(&self) -> bool {
        self.writes == JobWrites::TheirSidecars
    }

    /// Offers Stop for the job until the reader returned is dropped. A job that never calls this
    /// (a backup) shows no Stop.
    pub(crate) fn offer_stop(&self) -> StopReader {
        self.has_offered_stop.store(true, Ordering::Relaxed);
        StopReader(self.stop.clone())
    }

    pub(super) fn takes_stop(&self) -> bool {
        Arc::strong_count(&self.stop) > 1
    }

    /// Returns what is shown of the job. The count of files does not tell that it finishes, as a
    /// rename counts a photo before its sidecars have followed it.
    pub(crate) fn state(&self) -> JobState {
        if self.was_stopped() {
            JobState::Stopping
        } else if self.takes_stop() {
            JobState::Running(StopButton::Shown)
        } else if self.has_offered_stop.load(Ordering::Relaxed) {
            JobState::Finishing
        } else {
            JobState::Running(StopButton::Hidden)
        }
    }

    /// Returns the job as a line tells it, such as "Copying 120 of 3,000…".
    pub(crate) fn line(&self) -> ShownText {
        match self.state() {
            JobState::Finishing => tr("Finishing…"),
            JobState::Running(_) | JobState::Stopping => tf!(
                "{activity} {done} of {total}…",
                activity = &self.activity,
                done = thousands(self.done.load(Ordering::Relaxed)),
                total = thousands(self.total)
            ),
        }
    }

    /// Returns how far the job is, from 0 to 1.
    pub(crate) fn progress(&self) -> f32 {
        self.done.load(Ordering::Relaxed) as f32 / self.total.max(1) as f32
    }

    /// Stops the job after the file at hand, when a Stop still reaches it. What the caller
    /// noted before this is seen by a thread that finds `was_stopped` true
    /// (`put_off_new_sidecars`).
    pub(crate) fn ask_to_stop(&self) {
        if self.takes_stop() {
            self.stop.store(true, Ordering::Release);
        }
    }

    /// Presses Stop before the work starts, which `ask_to_stop` leaves alone.
    #[cfg(test)]
    pub(super) fn stop_before_it_starts(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Whether Stop was pressed, for what the job tells. Its work asks the `StopReader`.
    pub(crate) fn was_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub(crate) fn count_done(&self, n: usize) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    /// How far a stopped one got.
    pub(crate) fn stopped_text(&self) -> ShownText {
        let done = self.done.load(Ordering::Relaxed);
        tf!(
            "Stopped: {done} of {total}",
            done = thousands(done),
            total = count(self.total, "file")
        )
    }

    /// What to tell when the job ends with `failure`: that, as a failed write, and how far it
    /// got when it was stopped too.
    pub(crate) fn failed(&self, failure: ShownText) -> Tellings {
        let mut told = Tellings::default();
        told.add(Told::FailedWrite(failure.into()));
        told.add(
            self.was_stopped()
                .then(|| Told::Notice(self.stopped_text())),
        );
        told
    }

    /// What to tell when the job ends. A stopped job tells how far it got. A job that took long
    /// enough for the user to lose sight of it tells `finished`. A quick job tells nothing,
    /// because the list already shows what it did.
    pub(crate) fn report(&self, finished: impl FnOnce() -> ShownText) -> Option<ShownText> {
        if self.was_stopped() {
            Some(self.stopped_text())
        } else if self.started.elapsed() > std::time::Duration::from_secs(2) {
            Some(finished())
        } else {
            None
        }
    }
}

/// The one way the work of a job asks whether Stop was pressed (`Job::offer_stop`). Stop is
/// offered exactly as long as this lives, so the code that reads it takes it by value and drops
/// it before the work that no Stop cuts short.
#[must_use]
pub(crate) struct StopReader(Arc<AtomicBool>);

impl StopReader {
    pub(crate) fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What is shown of a job (`Job::state`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum JobState {
    Running(StopButton),
    /// Stop was pressed, and the job has not ended yet.
    Stopping,
    /// The files are handled, and no Stop cuts short what is left.
    Finishing,
}

/// Whether a Stop is shown for a job that runs (`JobState::Running`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StopButton {
    Shown,
    /// The job never reads a Stop, such as a backup or a write to one sidecar.
    Hidden,
}

/// The files that a job or other work holds back, with the folders they lie in, each once. The
/// folders are worked out when the work starts, as every frame that draws while it runs may ask
/// for them (`App::a_job_works_in_the_places_shown`), and a move holds up to a million names.
#[derive(Default)]
pub(crate) struct FilesHeld {
    files: Vec<PathBuf>,
    pub(super) folders: HashSet<PathBuf>,
}

impl From<Vec<PathBuf>> for FilesHeld {
    fn from(files: Vec<PathBuf>) -> Self {
        let mut folders = HashSet::new();
        // The files of a folder mostly come together, so it is looked up once for them. What comes
        // before the last "/" is compared as bytes, which takes a third of the time of
        // `Path::parent` for each file: 33 ms in the UI thread for a move of 500,000 files.
        let mut last = None;
        for file in &files {
            let bytes = file.as_os_str().as_encoded_bytes();
            let before_the_name = (bytes.iter().rposition(|b| *b == b'/')).map(|at| &bytes[..at]);
            if last.replace(before_the_name) != Some(before_the_name) {
                folders.extend(file.parent().map(Path::to_path_buf));
            }
        }
        FilesHeld { files, folders }
    }
}

impl std::ops::Deref for FilesHeld {
    type Target = [PathBuf];

    fn deref(&self) -> &[PathBuf] {
        &self.files
    }
}
