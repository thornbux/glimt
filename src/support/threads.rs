//! Threads: starting one (`spawn`, which says what it does for the busy pointer), how many for each
//! kind of work (the CPU use level), work split over them (`in_parts`, `at_once`), a background
//! thread's answer (`Receiving`), and work counted while it runs (`Working`) and until the window
//! has handled its answer (`AnswerSender`, `KeptAnswerSender`).

use crate::support::notice::Failure;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, mpsc};

/// An index in CPU_LEVELS, and the signal that wakes the thumbnail workers it leaves idle when it
/// changes.
static CPU_USE_LEVEL: AtomicUsize = AtomicUsize::new(1);

pub(crate) static CPU_CHANGED: (Mutex<()>, std::sync::Condvar) =
    (Mutex::new(()), std::sync::Condvar::new());

/// Set at startup (`one_malloc_arena`).
pub(crate) static HAS_ONE_MALLOC_ARENA: AtomicBool = AtomicBool::new(false);

/// Without progress in one job, before a pool gives the worker up and starts another in its place
/// (`spawn_worker_pool`). A read from a share that stopped answering waits for ever and uses no
/// processor time (`Progress`).
pub(crate) const STUCK_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The most workers of one pool that are given up and still stuck at the same time.
/// shortcut: past this, a stuck worker is not replaced and the pool waits; raise it when a share
/// that stalls for good meets more files at once than this.
const MOST_STUCK: usize = 32;

/// In a test, the files at which work panics where it calls `panic_in_a_test_at`, as a file that
/// breaks a parser would. Each test names files of its own, so the tests that run beside it never
/// meet them.
#[cfg(test)]
pub(crate) static BREAKING_FILES: Mutex<Vec<std::path::PathBuf>> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    static THREADS_IN_TEST: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    /// Whether this thread waits for room in the decode budget (`WaitingForRoom`). The `Progress`
    /// of its job, which another thread reads, holds it too.
    static WAITING_FOR_ROOM: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
}

#[cfg(test)]
thread_local! {
    /// In a test, the starts of `spawn_answering`, `spawn_answering_to` and `spawn_told` that this
    /// thread made while it holds them (`HeldStarts`), in order, or `None` while it holds none.
    static HELD_STARTS: std::cell::RefCell<Option<std::collections::VecDeque<HeldStart>>> =
        const { std::cell::RefCell::new(None) };
    /// In a test, what `now` reads on this thread (`TestClock`) and on the threads it starts.
    static TEST_CLOCK: std::cell::RefCell<Option<Arc<Mutex<std::time::Instant>>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// In a test, whether the jobs that this thread starts read a clock that shows them on the
    /// processor at every look (`ThreadClock::OnTheProcessorInATest`).
    static IS_ON_THE_PROCESSOR_IN_A_TEST: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// A thread's processor clock, which another thread may read (`Progress`).
enum ThreadClock {
    Of(libc::clockid_t),
    /// In a test, a clock that moves on by `Progress::PROGRESS` each time it is read, as that of a
    /// job that the processor runs for ever. On a loaded machine the scheduler can keep a thread
    /// waiting to run for longer than a test's `stuck_after`, and the real clock would then show a
    /// stalled job.
    #[cfg(test)]
    OnTheProcessorInATest(std::sync::atomic::AtomicU64),
}

impl ThreadClock {
    /// `None` when the system has none.
    fn of_this_thread() -> Option<ThreadClock> {
        #[cfg(test)]
        if IS_ON_THE_PROCESSOR_IN_A_TEST.get() {
            return Some(ThreadClock::OnTheProcessorInATest(Default::default()));
        }
        let mut clock: libc::clockid_t = 0;
        #[allow(unsafe_code)]
        // SAFETY: `pthread_self` is always a valid thread, and `clock` is valid for the call
        // to fill.
        let failed = unsafe { libc::pthread_getcpuclockid(libc::pthread_self(), &mut clock) };
        (failed == 0).then_some(ThreadClock::Of(clock))
    }

    /// In nanoseconds, or `None` when it cannot be read, such as after the thread ended.
    fn used(&self) -> Option<u64> {
        match self {
            ThreadClock::Of(clock) => {
                #[allow(unsafe_code)]
                // SAFETY: A timespec may be all zero, and `t` is valid for the call to fill.
                let (failed, t) = unsafe {
                    let mut t: libc::timespec = std::mem::zeroed();
                    (libc::clock_gettime(*clock, &mut t), t)
                };
                (failed == 0).then(|| t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64)
            }
            #[cfg(test)]
            ThreadClock::OnTheProcessorInATest(used) => {
                Some(used.fetch_add(Progress::PROGRESS, Ordering::Relaxed) + Progress::PROGRESS)
            }
        }
    }
}

/// Whether the job of a thread still makes progress, told by the processor time its thread uses. A
/// thread that waits for a share that stopped answering uses none, and one that is only slow in its
/// own work (a large decode) does, which the time a job has taken alone does not tell. A read over
/// a slow network or FUSE share spends its time asleep in the system and may use none either, so it
/// is taken to be stuck. A thread that only wakes now and then to look whether it may go on uses
/// less than `PROGRESS`, which is not counted. A thread that waits for room in the decode budget
/// (`WaitingForRoom`) waits for another job, not for the disk, and so counts as making progress.
pub(crate) struct Progress {
    clock: Option<ThreadClock>,
    /// In the decode budget, now (`WAITING_FOR_ROOM`).
    is_waiting_for_room: Arc<AtomicBool>,
    /// The processor time the thread had used at `since`, in nanoseconds.
    used: u64,
    /// When the job started, or last made progress.
    since: std::time::Instant,
    /// When the job started, or last waited for room in the decode budget. The ceiling counts from
    /// here, so that a long wait for another job does not use up the time of its own work.
    started: std::time::Instant,
}

impl Progress {
    /// The processor time, in nanoseconds, that counts as progress.
    const PROGRESS: u64 = 1_000_000;

    /// How many times the time without progress that makes a job stuck a job may run in all. A
    /// decoder that a crafted file sent into an endless loop uses the processor for ever, and would
    /// otherwise keep its worker and its bytes until a restart.
    pub(crate) const CEILING: u32 = 12;

    /// Of the job that the calling thread starts now.
    pub(crate) fn of_this_thread() -> Progress {
        let clock = ThreadClock::of_this_thread();
        Progress {
            used: clock.as_ref().and_then(ThreadClock::used).unwrap_or(0),
            clock,
            is_waiting_for_room: WAITING_FOR_ROOM.with(Arc::clone),
            since: std::time::Instant::now(),
            started: std::time::Instant::now(),
        }
    }

    /// It has made no progress for `after`, or has run for `CEILING` times as long, unless it waits
    /// for room in the decode budget now.
    pub(crate) fn is_stuck(&mut self, after: std::time::Duration) -> bool {
        self.idle_for() >= after
            || (!self.is_waiting_for_room.load(Ordering::Relaxed)
                && self.started.elapsed() >= after * Self::CEILING)
    }

    /// Without a clock to read, that is how long the job has run.
    fn idle_for(&mut self) -> std::time::Duration {
        if self.is_waiting_for_room.load(Ordering::Relaxed) {
            self.since = std::time::Instant::now();
            self.started = self.since;
        } else if let Some(used) = self.clock.as_ref().and_then(ThreadClock::used)
            && used >= self.used + Self::PROGRESS
        {
            self.used = used;
            self.since = std::time::Instant::now();
        }
        self.since.elapsed()
    }
}

/// The mark that the calling thread waits for room in the decode budget, while it lives
/// (`Progress`).
pub(crate) struct WaitingForRoom;

impl WaitingForRoom {
    pub(crate) fn start() -> WaitingForRoom {
        WAITING_FOR_ROOM.with(|waits| waits.store(true, Ordering::Relaxed));
        WaitingForRoom
    }
}

impl Drop for WaitingForRoom {
    fn drop(&mut self) {
        WAITING_FOR_ROOM.with(|waits| waits.store(false, Ordering::Relaxed));
    }
}

/// What a background thread's receiver has: nothing yet, its answer, or the thread ended. For
/// `take` and `wait`, `Gone` means the thread ended without its answer (it panicked); for `next`
/// and `latest`, a stream that ended as it should gives `Gone` too. With `Gone` the receiver is
/// dropped, so nothing waits for it for ever.
pub(crate) enum Took<T> {
    Nothing,
    Answer(T),
    Gone,
}

/// A background thread's receiver, `none` while nothing runs. Its messages come only through
/// `take`, `next`, `latest` and `wait`, each of which tells once when the thread is gone
/// (`Took::Gone`) and forgets the receiver then, so the window is never left waiting for a thread
/// that broke. The mark beside the receiver lives as long as it does, and the thread asks by it
/// whether its answer is still waited for (`is_waited_for`).
pub(crate) struct Receiving<T>(Option<(mpsc::Receiver<T>, Arc<()>)>);

// By hand, as a derive would ask the answer itself for a default, which a `Working` has not.
impl<T> Default for Receiving<T> {
    fn default() -> Self {
        Receiving(None)
    }
}

impl<T> Receiving<T> {
    pub(crate) fn none() -> Self {
        Receiving(None)
    }

    pub(crate) fn of(rx: mpsc::Receiver<T>) -> Self {
        Receiving(Some((rx, Arc::new(()))))
    }

    /// For the thread that answers, whether this still waits for its answer, which it does until it
    /// is cleared, replaced or dropped, or has taken the answer. So work whose answer nobody waits
    /// for any more, such as the sum of a selection changed since, can stop before it reads more
    /// files on a share.
    pub(crate) fn is_waited_for(&self) -> impl Fn() -> bool + Send + 'static {
        let mark = (self.0.as_ref()).map_or_else(std::sync::Weak::new, |(_, m)| Arc::downgrade(m));
        move || mark.strong_count() > 0
    }

    pub(crate) fn is_some(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn is_none(&self) -> bool {
        self.0.is_none()
    }

    /// The thread's answer, if it comes, is dropped.
    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    /// The one answer of a thread that sends one: the receiver goes with it.
    pub(crate) fn take(&mut self) -> Took<T> {
        let took = self.next();
        if matches!(took, Took::Answer(_)) {
            self.0 = None;
        }
        took
    }

    /// Of a thread that sends several. The receiver stays until `clear`, or the thread is gone.
    pub(crate) fn next(&mut self) -> Took<T> {
        match self.0.as_ref().map(|(rx, _)| rx.try_recv()) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => Took::Nothing,
            Some(Ok(answer)) => Took::Answer(answer),
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.0 = None;
                Took::Gone
            }
        }
    }

    /// As `take`.
    pub(crate) fn wait(&mut self, timeout: std::time::Duration) -> Took<T> {
        let took = self.wait_next(timeout);
        if matches!(took, Took::Answer(_)) {
            self.0 = None;
        }
        took
    }

    /// As `next`. Only a background thread waits so, for the messages of another, never the
    /// window's thread.
    pub(crate) fn wait_next(&mut self, timeout: std::time::Duration) -> Took<T> {
        match self.0.as_ref().map(|(rx, _)| rx.recv_timeout(timeout)) {
            None | Some(Err(mpsc::RecvTimeoutError::Timeout)) => Took::Nothing,
            Some(Ok(answer)) => Took::Answer(answer),
            Some(Err(mpsc::RecvTimeoutError::Disconnected)) => {
                self.0 = None;
                Took::Gone
            }
        }
    }
}

/// One piece of background work, for the busy pointer (`busy`) or for closing (`file_io::WRITING`):
/// counted while held, and no longer when dropped, also as its thread panics.
pub(crate) struct Working(Arc<AtomicUsize>);

impl Working {
    pub(crate) fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Working(count.clone())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        // Release, so that a thread that reads the count as done with Acquire also sees what
        // the work told before it ended, such as a failed save (`is_writing`).
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// The sending half of a channel whose answers the window must handle before the work they end is
/// done: a folder's real path that a Copy waits for, a turn saved, a file operation's report. Each
/// answer carries a busy pointer of its own, made before the thread lets go of its own pointer, and
/// the window drops it after it has handled the answer. So the window never sees no work running
/// while an answer still waits in the channel, where a close would drop it. It is the one sender of
/// its channel and cannot be cloned, so when its work panics the channel ends and the window's
/// `Receiving` gives `Took::Gone`. A channel the window keeps a sender of has a `KeptAnswerSender`
/// instead.
pub(crate) struct AnswerSender<T> {
    tx: mpsc::Sender<(T, Working)>,
    busy: Arc<AtomicUsize>,
}

/// A sender of answers that the window keeps and hands out clones of (`kept_answer_channel`), so
/// its channel never ends when one piece of work panics, and the panic must be told in another way
/// (#395). Work whose answer comes through it runs through `spawn_answering_to`, whose answer
/// carries a panic (`Answered`), or through a runner that tells one: `told_work` (`spawn_told`,
/// `run_in_background`) or `file_io::write_later_in_user_folders`. The jobs cut short at a start
/// are sent inside `spawn_answering`, whose own channel a panic ends, and a tool's thread catches a
/// panic itself and tells it in a notice.
pub(crate) struct KeptAnswerSender<T>(AnswerSender<T>);

impl<T> Clone for KeptAnswerSender<T> {
    fn clone(&self) -> Self {
        KeptAnswerSender(AnswerSender {
            tx: self.0.tx.clone(),
            busy: self.0.busy.clone(),
        })
    }
}

impl<T> KeptAnswerSender<T> {
    /// As `AnswerSender::send` does.
    pub(crate) fn send(&self, answer: T) -> Result<(), mpsc::SendError<(T, Working)>> {
        self.0.send(answer)
    }
}

/// What a piece of work through a `KeptAnswerSender` was asked, and what it gave, or `Broke` when
/// it panicked (`spawn_answering_to`).
pub(crate) struct Answered<A, R> {
    pub(crate) asked: A,
    pub(crate) done: Result<R, Broke>,
}

/// The work panicked, and gave no answer of its own.
#[derive(Debug, PartialEq)]
pub(crate) struct Broke;

impl<T> AnswerSender<T> {
    /// With a busy pointer of its own. Returns an error only when the window no longer waits for
    /// the answer, and the pointer then goes at once.
    pub(crate) fn send(&self, answer: T) -> Result<(), mpsc::SendError<(T, Working)>> {
        self.tx.send((answer, Working::new(&self.busy)))
    }

    /// On this sender's count, for work whose answer it will carry (`send_with_pointer`). The work
    /// holds it from before its thread starts, so no moment lies between the work's pointer and the
    /// answer's.
    pub(crate) fn pointer(&self) -> AnswerPointer {
        AnswerPointer(Working::new(&self.busy))
    }

    /// `pointer` is the one this sender made for the work (`pointer`), and it goes when the window
    /// has handled the answer. Returns an error only when the window no longer waits for the
    /// answer, and the pointer then goes at once.
    pub(crate) fn send_with_pointer(
        &self,
        answer: T,
        pointer: AnswerPointer,
    ) -> Result<(), mpsc::SendError<(T, Working)>> {
        self.tx.send((answer, pointer.0))
    }
}

/// Made by an `AnswerSender` on its own count (`AnswerSender::pointer`), and taken only by
/// `AnswerSender::send_with_pointer`. So an answer carries a pointer on the count the window lets
/// go of when it has handled it, never one of another count, such as that of the writing (#340).
pub(crate) struct AnswerPointer(Working);

/// What a background thread does for the busy pointer, which every thread says when it is started
/// (`spawn`). `--remote … --wait` and the tests answer when the busy count is down, so work the
/// user waits for without a pointer would let them answer before it was done.
pub(crate) enum Busy {
    /// Held by the thread until its work has ended. It then asks the window for a frame, so that
    /// the pointer goes at once.
    Pointer(Working, eframe::egui::Context),
    /// In a way of its own, which `ShownBy` names.
    ShownBy(ShownBy),
    /// For the reason `Unwaited` gives.
    NoPointer(Unwaited),
}

impl Busy {
    /// As a debugger, `top -H` and a panic's message show it. Linux keeps the first 15 bytes of it.
    fn thread_name(&self) -> &'static str {
        match self {
            Busy::Pointer(..) => "with-pointer",
            Busy::ShownBy(ShownBy::TheAnswer) => "for-an-answer",
            Busy::ShownBy(ShownBy::WhatItHolds) => "told-work",
            Busy::ShownBy(ShownBy::IsListing) => "listing",
            Busy::ShownBy(ShownBy::IsMounting) => "mounting",
            Busy::ShownBy(ShownBy::TheChoosersAnswer) => "file-chooser",
            Busy::NoPointer(Unwaited::LookUp) => "look-up",
            Busy::NoPointer(Unwaited::CallerWaits) => "caller-waits",
            Busy::NoPointer(Unwaited::ProgramLeftOpen) => "program-open",
            Busy::NoPointer(Unwaited::LastsWithTheWindow) => "lasting",
            Busy::NoPointer(Unwaited::LookUpBeforeAJob) => "look-up-for-job",
            Busy::NoPointer(Unwaited::EndsAProgram) => "ends-a-program",
            Busy::NoPointer(Unwaited::AtTheClose) => "at-the-close",
            Busy::NoPointer(Unwaited::TheDesktopAsksTheUser) => "desktop-asks",
            Busy::NoPointer(Unwaited::AClient) => "client",
        }
    }
}

/// What shows the busy pointer of a thread that does not hold it itself (`Busy::ShownBy`).
pub(crate) enum ShownBy {
    /// The answer it sends through an `AnswerSender`, which carries a pointer made before the
    /// thread started, or the one the thread made and hands on with its answer
    /// (`AnswerSender::send_with_pointer`).
    TheAnswer,
    /// What `spawn_told` holds for it, dropped once it has told what it did.
    WhatItHolds,
    /// `is_listing`, while the window waits for the answer of a listing or a look-up.
    IsListing,
    /// `is_mounting`, while the window waits for the answer of a mount.
    IsMounting,
    /// The pointer made once the file chooser has answered, and handed on with the answer. The
    /// chooser itself waits for the user without one, so a `--wait` is not held by it.
    TheChoosersAnswer,
}

/// Why a thread shows no busy pointer (`Busy::NoPointer`).
pub(crate) enum Unwaited {
    /// One that nobody waits for, shown or told when it comes, such as the selection's size in the
    /// status bar or the list of printers.
    LookUp,
    /// The thread that started it waits for it itself, such as a reader of a program's errors, a
    /// feeder of its input or a watchdog of its time.
    CallerWaits,
    /// It may stay open for hours, such as the file manager or a tool, and nothing waits for it, a
    /// close neither.
    ProgramLeftOpen,
    /// Or with Glimt: a listener, a writer, a watcher of the folder or of the signals, a pool's
    /// worker, or what holds the screen saver off in full screen.
    LastsWithTheWindow,
    /// `wait_for_look_up_before_the_job` waits for the answer, with the pointer.
    LookUpBeforeAJob,
    /// Or reaps it, such as a tool's Stop or a new window that closes.
    EndsAProgram,
    /// Nothing waits for it.
    AtTheClose,
    /// Which may take long, as for a wallpaper.
    TheDesktopAsksTheUser,
    /// Of the socket. It reads each answer as it comes and waits for the end itself.
    AClient,
}

/// One job of `told_work`, made on its stack while the job runs. No other module can make one.
/// `job_folders::FoldersOfOneJob` borrows it, so the folders that the job's sidecar locks look up
/// are kept for that job alone: kept for longer, they would lock a folder mounted anew since by its
/// old identity (#171, #346).
pub(crate) struct OneJob(());

impl OneJob {
    /// For a test that writes sidecars as one job does.
    #[cfg(test)]
    pub(crate) fn in_a_test() -> OneJob {
        OneJob(())
    }
}

/// The progress of the job that the worker in each place of a pool does, with the folder its job is
/// set aside by (`spawn_worker_pool`), `None` while it waits for a job. A worker given up leaves
/// its place to a new worker with a new `JobStart`, and ends once its job returns, when it finds
/// that its place is no longer its own.
type JobStart = Arc<Mutex<Option<(Progress, Option<PathBuf>)>>>;

/// Gives the folder a job is set aside by, and the file the job is for
/// (`WorkerPool::set_aside_by`).
type SetAsideBy<J> = Box<dyn Fn(&J) -> Option<(PathBuf, PathBuf)> + Send + Sync>;

/// The folders of a pool where a given-up worker is still stuck, and the jobs set aside until that
/// folder answers again.
struct Stalled<J> {
    /// Of each given-up worker's job, once for each worker.
    folders: Vec<PathBuf>,
    /// Each with its stalled folder and the file it is for, in the order they came.
    set_aside: Vec<(PathBuf, PathBuf, J)>,
    /// The place in `set_aside` of the job for each file.
    set_aside_files: std::collections::HashMap<PathBuf, usize>,
    /// The jobs set aside whose folder answered again, which the workers take before new ones.
    ready: std::collections::VecDeque<J>,
}

impl<J> Stalled<J> {
    /// By its stalled `folder`. A job set aside for the same `file` before gives its place to this
    /// newer one, as the user may come back to the folder again and again while its share is down.
    fn set_aside(&mut self, folder: PathBuf, file: PathBuf, job: J) {
        match self.set_aside_files.get(&file) {
            Some(&at) => self.set_aside[at] = (folder, file, job),
            None => {
                self.set_aside_files
                    .insert(file.clone(), self.set_aside.len());
                self.set_aside.push((folder, file, job));
            }
        }
    }

    /// Makes the jobs set aside by `folder` ready, in the order they came. Returns how many.
    fn let_go(&mut self, folder: &Path) -> usize {
        let (back, still): (Vec<_>, Vec<_>) = std::mem::take(&mut self.set_aside)
            .into_iter()
            .partition(|(f, _, _)| f == folder);
        self.set_aside = still;
        self.set_aside_files = (self.set_aside.iter().enumerate())
            .map(|(at, (_, file, _))| (file.clone(), at))
            .collect();
        let now_ready = back.len();
        self.ready.extend(back.into_iter().map(|(_, _, job)| job));
        now_ready
    }
}

/// For a worker of a pool that waits (`next_job`).
enum Next<J> {
    Job(J),
    /// A job set aside is ready, sent once for each job, so a worker that waits takes it.
    Ready,
    /// The pool's jobs have ended. Each worker that takes it sends it on to the next one.
    End,
}

/// What the workers of a pool share (`spawn_worker_pool`).
struct WorkerPool<J> {
    /// The new jobs, and the word that a job set aside is ready. The workers wait here without
    /// waking, also while nothing is set aside, so an idle pool costs nothing.
    jobs: Mutex<mpsc::Receiver<Next<J>>>,
    /// The sending half of `jobs`.
    wake: mpsc::Sender<Next<J>>,
    /// The `JobStart` of the worker that has each place now.
    places: Mutex<Vec<JobStart>>,
    /// How many workers are given up and still stuck in their job.
    stuck: AtomicUsize,
    /// Waits until the place, by its number, may take a job.
    wait_for_turn: Box<dyn Fn(usize) + Send + Sync>,
    /// `None` for a job that is never set aside while a worker is stuck.
    set_aside_by: SetAsideBy<J>,
    stalled: Mutex<Stalled<J>>,
    work: Box<dyn Fn(J) + Send + Sync>,
    /// From the wait for a job, which a test counts.
    #[cfg(test)]
    wakeups: AtomicUsize,
}

/// The note in its `JobStart` that a worker does a job, taken away when it is dropped, also as a
/// panic that escaped the job ends the worker. A note left behind would read a thread clock that
/// the system may give to another thread, whose processor time would then count as the job's
/// progress, and the place would never be filled again. A worker that a panic ends starts another
/// in its place, or, when it was given up, lets go of its count of the stuck. A worker that was
/// given up lets go of its job's folder on every way out, so the jobs set aside there are done.
struct JobNote<J: Send + 'static> {
    pool: Arc<WorkerPool<J>>,
    place: usize,
    start: JobStart,
    folder: Option<PathBuf>,
}

impl<J: Send + 'static> JobNote<J> {
    fn new(
        pool: &Arc<WorkerPool<J>>,
        place: usize,
        start: &JobStart,
        folder: Option<PathBuf>,
    ) -> JobNote<J> {
        *lock_even_if_poisoned(start) = Some((Progress::of_this_thread(), folder.clone()));
        JobNote {
            pool: pool.clone(),
            place,
            start: start.clone(),
            folder,
        }
    }
}

impl<J: Send + 'static> Drop for JobNote<J> {
    fn drop(&mut self) {
        *lock_even_if_poisoned(&self.start) = None;
        let is_given_up = !is_place_of(&self.pool, self.place, &self.start);
        let mut now_ready = 0;
        if is_given_up && let Some(folder) = &self.folder {
            let mut stalled = lock_even_if_poisoned(&self.pool.stalled);
            if let Some(i) = stalled.folders.iter().position(|f| f == folder) {
                stalled.folders.swap_remove(i);
            }
            if !stalled.folders.contains(folder) {
                now_ready = stalled.let_go(folder);
            }
        }
        for _ in 0..now_ready {
            // A pool whose workers have all ended has no one to wake.
            let _ = self.pool.wake.send(Next::Ready);
        }
        if std::thread::panicking() {
            if is_given_up {
                self.pool.stuck.fetch_sub(1, Ordering::Relaxed);
            } else {
                start_worker(&self.pool, self.place, self.start.clone());
            }
        }
    }
}

/// By a background thread, to the window, through a `NoticeSender`.
#[derive(Debug, PartialEq)]
pub(crate) enum Told {
    /// For the notice over the image.
    Notice(crate::support::format::ShownText),
    /// Something that went wrong, other than a failed write, such as a program that could not be
    /// started.
    Error(Failure),
    /// The window shows it, and a close that waited for the writing stays open, so the user sees
    /// it.
    FailedWrite(Failure),
    /// Each told as itself, such as a job's own text and the failed write of its log.
    Several(Vec<Told>),
}

impl Told {
    /// On stderr.
    fn print_failed_writes(&self) {
        match self {
            Told::FailedWrite(failure) => failure.print(),
            Told::Several(all) => all.iter().for_each(Told::print_failed_writes),
            Told::Notice(_) | Told::Error(_) => {}
        }
    }
}

/// The tellings of one piece of work, gathered as it runs, so that a second failure or a Stop is
/// told beside the first instead of in its place. It ends only through `told`, which gives them all
/// as one `Told`.
#[must_use]
#[derive(Default)]
pub(crate) struct Tellings(Vec<Told>);

impl Tellings {
    pub(crate) fn add(&mut self, told: impl Into<Option<Told>>) {
        self.0.extend(told.into());
    }

    /// Nothing, the one telling, or `Told::Several` in the order added.
    pub(crate) fn told(mut self) -> Option<Told> {
        match self.0.len() {
            0 | 1 => self.0.pop(),
            _ => Some(Told::Several(self.0)),
        }
    }
}

/// The way a background thread tells the user something: the text becomes the notice over the
/// image. Sending also asks for a frame, because egui draws only when asked.
#[derive(Clone)]
pub(crate) struct NoticeSender {
    tx: mpsc::Sender<Told>,
    ctx: eframe::egui::Context,
}

impl NoticeSender {
    /// And the half the window reads.
    pub(crate) fn new(ctx: &eframe::egui::Context) -> (Self, mpsc::Receiver<Told>) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        (NoticeSender { tx, ctx }, rx)
    }

    /// Returns an error only when the window is gone, as `mpsc::Sender::send` does.
    pub(crate) fn send(
        &self,
        text: crate::support::format::ShownText,
    ) -> Result<(), mpsc::SendError<Told>> {
        let sent = self.tx.send(Told::Notice(text));
        self.ctx.request_repaint();
        sent
    }

    /// As `send` does, but the window shows it as an error.
    pub(crate) fn send_error(
        &self,
        failure: impl Into<Failure>,
    ) -> Result<(), mpsc::SendError<Told>> {
        let sent = self.tx.send(Told::Error(failure.into()));
        self.ctx.request_repaint();
        sent
    }

    /// The window shows the texts and errors of a `Told::Several` together. Its failed writes are
    /// printed here, as `send_failed_write` does, so that they are told also when the window is
    /// gone.
    fn tell(&self, told: Told) {
        told.print_failed_writes();
        // A window that is gone has nothing to show it in.
        let _ = self.tx.send(told);
        self.ctx.request_repaint();
    }

    /// The window shows it and stays open when a close waited for the writing. It is printed on
    /// stderr too, so that it is told also when the window is gone.
    pub(crate) fn send_failed_write(&self, failure: impl Into<Failure>) {
        let failure = failure.into();
        failure.print();
        // A window that is gone has nothing to show it in.
        let _ = self.tx.send(Told::FailedWrite(failure));
        self.ctx.request_repaint();
    }
}

/// It stands still until the test moves it. `now` reads it on the thread that installed it and on
/// the threads that thread starts (`spawn`), until it is dropped. So a test of what Glimt does with
/// the time some work took reads no wall time, which load stretches.
#[cfg(test)]
pub(crate) struct TestClock(Arc<Mutex<std::time::Instant>>);

#[cfg(test)]
impl TestClock {
    pub(crate) fn on_this_thread() -> TestClock {
        let clock = Arc::new(Mutex::new(std::time::Instant::now()));
        TEST_CLOCK.set(Some(clock.clone()));
        TestClock(clock)
    }

    pub(crate) fn advance(&self, by: std::time::Duration) {
        *lock_even_if_poisoned(&self.0) += by;
    }

    pub(crate) fn now(&self) -> std::time::Instant {
        *lock_even_if_poisoned(&self.0)
    }
}

#[cfg(test)]
impl Drop for TestClock {
    fn drop(&mut self) {
        TEST_CLOCK.set(None);
    }
}

/// While it is held, the starts of `spawn_answering`, `spawn_answering_to` and `spawn_told` that
/// the test's thread makes wait in a queue until the test runs them (`next`, `HeldStart::run`), as
/// work on a slow disk would. Each runs on a thread of its own, never on the test's, so a race with
/// the window is not hidden. Starts that other threads make are not held. Dropping it runs what is
/// left, in order.
#[cfg(test)]
pub(crate) struct HeldStarts(());

#[cfg(test)]
impl HeldStarts {
    pub(crate) fn on_this_thread() -> HeldStarts {
        HELD_STARTS.set(Some(Default::default()));
        HeldStarts(())
    }

    /// The first start held, still not running.
    pub(crate) fn next(&self) -> HeldStart {
        let next = HELD_STARTS.with_borrow_mut(|held| held.as_mut().and_then(|h| h.pop_front()));
        next.expect("no start was held")
    }
}

#[cfg(test)]
impl Drop for HeldStarts {
    fn drop(&mut self) {
        // Each start left runs as it is dropped, in order.
        drop(HELD_STARTS.take());
    }
}

/// One that `HeldStarts` held, which runs on a thread of its own when the test runs it or drops it.
#[cfg(test)]
pub(crate) struct HeldStart(Option<(Busy, Box<dyn FnOnce() + Send>)>);

#[cfg(test)]
impl HeldStart {
    /// Starts its thread (`Drop`).
    pub(crate) fn run(self) {}
}

#[cfg(test)]
impl Drop for HeldStart {
    fn drop(&mut self) {
        if let Some((busy, work)) = self.0.take() {
            spawn(busy, work);
        }
    }
}

/// The answers carry a busy pointer counted in `busy` (`AnswerSender`), which the window drops
/// after it has handled the answer. Returns also the half the window reads.
pub(crate) fn answer_channel<T>(
    busy: &Arc<AtomicUsize>,
) -> (AnswerSender<T>, mpsc::Receiver<(T, Working)>) {
    let (tx, rx) = mpsc::channel();
    let busy = busy.clone();
    (AnswerSender { tx, busy }, rx)
}

/// As `answer_channel`, with a sender that the window keeps and clones for each piece of work
/// (`KeptAnswerSender`).
pub(crate) fn kept_answer_channel<T>(
    busy: &Arc<AtomicUsize>,
) -> (KeptAnswerSender<T>, mpsc::Receiver<(T, Working)>) {
    let (sender, rx) = answer_channel(busy);
    (KeptAnswerSender(sender), rx)
}

/// Starts `places` workers that do each job of `jobs` with `work`, until the sending half is gone.
/// A worker waits with `wait_for_turn`, given the number of its place, before it takes each job. A
/// worker whose job is stuck for `stuck_after` (a read from a share that stopped answering) is
/// given up: another worker takes its place and the jobs after it, and the stuck one ends when its
/// job returns. While it is stuck, the later jobs that `set_aside_by` gives the same folder are set
/// aside, without a look at the disk, and done once its job returns. Otherwise a page of thumbnails
/// on such a share would give up one worker after another, until `MOST_STUCK` were stuck and no
/// other folder's thumbnail was made (#154).
pub(crate) fn spawn_worker_pool<J: Send + 'static>(
    places: usize,
    stuck_after: std::time::Duration,
    jobs: mpsc::Receiver<J>,
    wait_for_turn: impl Fn(usize) + Send + Sync + 'static,
    set_aside_by: impl Fn(&J) -> Option<(PathBuf, PathBuf)> + Send + Sync + 'static,
    work: impl Fn(J) + Send + Sync + 'static,
) {
    start_pool(places, stuck_after, jobs, wait_for_turn, set_aside_by, work);
}

/// As `spawn_worker_pool` does. Returns the pool, which a test looks into.
fn start_pool<J: Send + 'static>(
    places: usize,
    stuck_after: std::time::Duration,
    jobs: mpsc::Receiver<J>,
    wait_for_turn: impl Fn(usize) + Send + Sync + 'static,
    set_aside_by: impl Fn(&J) -> Option<(PathBuf, PathBuf)> + Send + Sync + 'static,
    work: impl Fn(J) + Send + Sync + 'static,
) -> Arc<WorkerPool<J>> {
    let starts: Vec<JobStart> = (0..places).map(|_| JobStart::default()).collect();
    let (wake, next) = mpsc::channel();
    let handed_on = wake.clone();
    // It ends with the sending half of `jobs`, and only hands the pool's jobs on to its workers,
    // through the channel that also says when a job set aside is ready.
    spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        while let Ok(job) = jobs.recv() {
            if handed_on.send(Next::Job(job)).is_err() {
                return;
            }
        }
        // The workers may be gone already.
        let _ = handed_on.send(Next::End);
    });
    let pool = Arc::new(WorkerPool {
        jobs: Mutex::new(next),
        wake,
        places: Mutex::new(starts.clone()),
        stuck: AtomicUsize::new(0),
        wait_for_turn: Box::new(wait_for_turn),
        set_aside_by: Box::new(set_aside_by),
        stalled: Mutex::new(Stalled {
            folders: Vec::new(),
            set_aside: Vec::new(),
            set_aside_files: Default::default(),
            ready: Default::default(),
        }),
        work: Box::new(work),
        #[cfg(test)]
        wakeups: AtomicUsize::new(0),
    });
    for (place, start) in starts.into_iter().enumerate() {
        start_worker(&pool, place, start);
    }
    let watched = Arc::downgrade(&pool);
    // It ends with the pool, once its workers have ended.
    spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        loop {
            std::thread::sleep(stuck_after / 4);
            let Some(pool) = watched.upgrade() else {
                return;
            };
            replace_stuck_workers(&pool, stuck_after);
        }
    });
    pool
}

/// Gives up each worker of `pool` whose job is stuck (`Progress::is_stuck`), and starts a new one
/// in its place, while fewer than `MOST_STUCK` are stuck. The job's folder is set aside only when
/// the job made no progress, as a read from a share that stopped answering does. A job that ran
/// past the ceiling on the processor, such as a long decode on a slow machine, says nothing about
/// its folder.
fn replace_stuck_workers<J: Send + 'static>(
    pool: &Arc<WorkerPool<J>>,
    stuck_after: std::time::Duration,
) {
    let mut places = lock_even_if_poisoned(&pool.places);
    for (place, start) in places.iter_mut().enumerate() {
        let stuck_in = (lock_even_if_poisoned(start).as_mut()).and_then(|(progress, folder)| {
            let stalls_its_folder = progress.idle_for() >= stuck_after;
            let folder = folder.clone().filter(|_| stalls_its_folder);
            progress.is_stuck(stuck_after).then_some(folder)
        });
        if let Some(folder) = stuck_in
            && pool.stuck.load(Ordering::Relaxed) < MOST_STUCK
        {
            pool.stuck.fetch_add(1, Ordering::Relaxed);
            // Noted before the place is given away, so the worker's note sees it given up.
            lock_even_if_poisoned(&pool.stalled).folders.extend(folder);
            *start = JobStart::default();
            start_worker(pool, place, start.clone());
        }
    }
}

/// In place `place`. It notes when it starts each job in `start`.
fn start_worker<J: Send + 'static>(pool: &Arc<WorkerPool<J>>, place: usize, start: JobStart) {
    let pool = pool.clone();
    // Each answer is shown when it comes.
    spawn(Busy::NoPointer(Unwaited::LastsWithTheWindow), move || {
        loop {
            (pool.wait_for_turn)(place);
            let Some(job) = next_job(&pool) else {
                return;
            };
            let set_aside_by = (pool.set_aside_by)(&job);
            let folder = set_aside_by.as_ref().map(|(folder, _)| folder.clone());
            if let Some((folder, file)) = set_aside_by {
                let mut stalled = lock_even_if_poisoned(&pool.stalled);
                if stalled.folders.contains(&folder) {
                    stalled.set_aside(folder, file, job);
                    continue;
                }
            }
            let note = JobNote::new(&pool, place, &start, folder);
            (pool.work)(job);
            drop(note);
            if !is_place_of(&pool, place, &start) {
                pool.stuck.fetch_sub(1, Ordering::Relaxed);
                return;
            }
        }
    });
}

/// A job set aside whose folder answers again, or else a new one. `None` when the sending half is
/// gone. Each job set aside that is ready sends a `Next::Ready`, so a worker that waits wakes for
/// it, and one that took it already finds nothing and waits again.
fn next_job<J>(pool: &WorkerPool<J>) -> Option<J> {
    loop {
        if let Some(job) = lock_even_if_poisoned(&pool.stalled).ready.pop_front() {
            return Some(job);
        }
        let received = lock_even_if_poisoned(&pool.jobs).recv();
        #[cfg(test)]
        pool.wakeups.fetch_add(1, Ordering::Relaxed);
        match received {
            Ok(Next::Job(job)) => return Some(job),
            Ok(Next::Ready) => {}
            Ok(Next::End) | Err(_) => {
                // The next worker that waits ends too.
                let _ = pool.wake.send(Next::End);
                return None;
            }
        }
    }
}

/// Whether the worker that notes its jobs in `start` still has place `place`, and was not given up.
fn is_place_of<J>(pool: &WorkerPool<J>, place: usize, start: &JobStart) -> bool {
    Arc::ptr_eq(&lock_even_if_poisoned(&pool.places)[place], start)
}

pub(crate) fn set_cpu_use(level: usize) {
    let _lock = lock_even_if_poisoned(&CPU_CHANGED.0);
    #[cfg(test)]
    crate::support::test_support::shared_setting_set(
        CPU_USE_LEVEL.load(Ordering::Relaxed) != level,
    );
    CPU_USE_LEVEL.store(level, Ordering::Relaxed);
    CPU_CHANGED.1.notify_all();
}

pub(crate) fn cores() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get())
}

/// For parallel work: searches, the EXIF index, Find Duplicates and pan view.
pub(crate) fn background_threads() -> usize {
    background_threads_at(CPU_USE_LEVEL.load(Ordering::Relaxed))
}

fn background_threads_at(level: usize) -> usize {
    match level {
        0 => cores().min(2),
        _ => cores(),
    }
}

/// For thumbnails made at once. Balanced keeps one with the low memory level (`decoders` 1), so two
/// full-size images are not decoded at once.
pub(crate) fn thumb_threads(decoders: usize) -> usize {
    thumb_threads_at(CPU_USE_LEVEL.load(Ordering::Relaxed), decoders)
}

fn thumb_threads_at(level: usize, decoders: usize) -> usize {
    match level {
        0 => 1,
        1 => decoders.min(2),
        _ => cores(),
    }
}

/// For work that allocates a little for every file, such as reading EXIF for the exif: index or pan
/// view. With one malloc arena the threads wait for each other in the allocator: 2,000 files took
/// 206 ms on one thread, 128 ms on two and 551 ms on four (20 cores); with an arena each, eight
/// threads took 68 ms.
pub(crate) fn small_alloc_threads() -> usize {
    match HAS_ONE_MALLOC_ARENA.load(Ordering::Relaxed) {
        true => background_threads().min(2),
        false => background_threads(),
    }
}

/// One part of `items` for each of `threads`, run at once; the results in the order of the parts.
/// `work` gets a part and the place in `items` where it starts. A part that panics panics the
/// caller too: a list short of it would put results on the wrong items.
pub(crate) fn in_parts<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    work: impl Fn(&[T], usize) -> Vec<R> + Sync,
) -> Vec<R> {
    let chunk = items.len().div_ceil(threads.max(1)).max(1);
    let work = &work;
    let parts = (items.chunks(chunk).enumerate()).map(|(c, part)| move || work(part, c * chunk));
    let mut results = Vec::new();
    all_at_once(parts, |part| results.extend(part));
    results
}

/// Runs `work`, in which `at_once` called in this thread gets only `threads`, as from a system that
/// has no more.
#[cfg(test)]
pub(crate) fn with_few_threads<R>(threads: usize, work: impl FnOnce() -> R) -> R {
    THREADS_IN_TEST.set(Some(threads));
    let done = work();
    THREADS_IN_TEST.set(None);
    done
}

#[cfg(test)]
fn refused_in_test(started: usize) -> Option<std::io::Error> {
    (THREADS_IN_TEST.get())
        .filter(|&threads| started >= threads)
        .map(|_| std::io::ErrorKind::WouldBlock.into())
}

/// As `at_once`, for works of which none may be left out: a thread that the system refuses panics
/// the caller, once the works started before it have ended.
pub(crate) fn all_at_once<'a, R: Send + 'a, W: FnOnce() -> R + Send + 'a>(
    works: impl IntoIterator<Item = W>,
    each: impl FnMut(R),
) {
    if let Err(e) = at_once(works, each) {
        panic!("a thread was refused: {e}");
    }
}

/// Runs each of `works` in a thread of its own, and gives what each returns to `each`, in the order
/// of `works`, as soon as that work and those before it have ended. The threads end before this
/// returns, so the works may borrow what the caller holds, and the thread that calls this holds the
/// busy pointer for them, if any. A work that panics panics the caller too. An error when the
/// system refuses a thread: the work it was for and those after it are then not run. This is the
/// one place a scope's thread is started (clippy.toml).
pub(crate) fn at_once<'a, R: Send + 'a, W: FnOnce() -> R + Send + 'a>(
    works: impl IntoIterator<Item = W>,
    mut each: impl FnMut(R),
) -> std::io::Result<()> {
    std::thread::scope(|s| {
        let mut running = Vec::new();
        let mut refused = Ok(());
        for work in works {
            #[cfg(test)]
            if let Some(e) = refused_in_test(running.len()) {
                refused = Err(e);
                break;
            }
            #[allow(clippy::disallowed_methods)] // the one place a scope's thread starts
            let started = std::thread::Builder::new().spawn_scoped(s, work);
            match started {
                Ok(started) => running.push(started),
                Err(e) => {
                    refused = Err(e);
                    break;
                }
            }
        }
        for running in running {
            each(
                running
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
            );
        }
        refused
    })
}

/// In microseconds: a frame's own work, which other threads busy at the same moment (summing the
/// sizes of 500,000 files) do not add to.
pub(crate) fn thread_cpu_us() -> u64 {
    #[allow(unsafe_code)]
    // SAFETY: A timespec may be all zero, and `t` is valid for the call to fill.
    let t = unsafe {
        let mut t: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t);
        t
    };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

/// `work` made ready for the thread that runs it: inside `catch_panic`, with what it returns told
/// to the window through `notices`. A panic is told as a failed write, because the work may have
/// stopped halfway, and the user must see that before a close. `held` (the busy pointer, the count
/// of writing) is dropped only after the telling, so a close that waited for the work takes its
/// failure first, and the window `ctx` is then asked for a frame, so the busy pointer goes at once.
/// This is the one way work that writes is run in a thread
/// (`source_rules::writing_threads_tell_what_they_did`). The folders that the work's sidecar locks
/// look up are kept for this work alone (`job_folders::FoldersOfOneJob`).
pub(crate) fn told_work(
    notices: NoticeSender,
    ctx: &eframe::egui::Context,
    held: impl Send + 'static,
    work: impl FnOnce() -> Option<Told> + Send + 'static,
) -> impl FnOnce() + Send + 'static {
    let ctx = ctx.clone();
    move || {
        // The folders of the sidecars that the work locks are looked up once for the work, and
        // again by the next work on this thread (#171).
        let job = OneJob(());
        let _folders = crate::support::job_folders::FoldersOfOneJob::for_this_job(&job);
        let broke = || {
            Some(Told::FailedWrite(Failure::from(crate::support::lang::tr(
                "A change could not be saved, because Glimt met an error while writing it",
            ))))
        };
        if let Some(told) = catch_panic(work).unwrap_or_else(broke) {
            notices.tell(told);
        }
        drop(held);
        ctx.request_repaint();
    }
}

/// Shows the busy pointer as `busy` says. This is the one way a thread is started outside the tests
/// (clippy.toml), so that every thread says what it does for the busy pointer. A scope's thread
/// (`at_once`) ends before its scope, so the thread that runs the scope holds the pointer for it.
/// Work that writes is started with `spawn_told` instead.
pub(crate) fn spawn<R: Send + 'static>(
    busy: Busy,
    work: impl FnOnce() -> R + Send + 'static,
) -> std::thread::JoinHandle<R> {
    let name = busy.thread_name().to_owned();
    #[cfg(test)]
    let clock = TEST_CLOCK.with_borrow(Clone::clone);
    // Its busy pointer: the one that `busy` holds or names, or none for the reason it gives.
    #[allow(clippy::disallowed_methods)] // the one place that starts a thread, given its Busy
    let started = std::thread::Builder::new().name(name).spawn(move || {
        #[cfg(test)]
        TEST_CLOCK.set(clock);
        let answer = work();
        if let Busy::Pointer(pointer, ctx) = busy {
            drop(pointer);
            ctx.request_repaint();
        }
        answer
    });
    // A thread that the system cannot start panics, as in `std::thread::spawn`.
    started.unwrap_or_else(|e| panic!("failed to spawn thread: {e}"))
}

/// Sends what `work` returns through `answers`, with the busy pointer that `answers` makes before
/// the thread starts. The answer carries that pointer on, so the pointer shows until the window has
/// handled the answer, with no moment between, and the window `ctx` is asked for a frame. This is
/// the one way work whose one answer the user waits for is started. A panic in `work` sends
/// nothing, and the pointer goes with it: `answers` is its channel's one sender, so the window's
/// `Receiving` then gives `Took::Gone`.
pub(crate) fn spawn_answering<T: Send + 'static>(
    answers: AnswerSender<T>,
    ctx: &eframe::egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) {
    let (pointer, ctx) = (answers.pointer(), ctx.clone());
    start_or_hold(Busy::ShownBy(ShownBy::TheAnswer), move || {
        // A window that is gone has no use for the answer.
        let _ = answers.send_with_pointer(work(), pointer);
        ctx.request_repaint();
    });
}

/// As `spawn_answering` does, on `asked`, for a channel whose sender the window keeps
/// (`KeptAnswerSender`). That channel does not end when the work panics, so the panic is caught
/// here and answered: the answer is `asked` with `Broke`.
pub(crate) fn spawn_answering_to<A: Send + 'static, R: Send + 'static>(
    answers: &KeptAnswerSender<Answered<A, R>>,
    ctx: &eframe::egui::Context,
    asked: A,
    work: impl FnOnce(&A) -> R + Send + 'static,
) {
    let (answers, pointer, ctx) = (answers.clone(), answers.0.pointer(), ctx.clone());
    start_or_hold(Busy::ShownBy(ShownBy::TheAnswer), move || {
        let done = catch_panic(|| work(&asked)).ok_or(Broke);
        // A window that is gone has no use for the answer.
        let _ = (answers.0).send_with_pointer(Answered { asked, done }, pointer);
        ctx.request_repaint();
    });
}

/// As `spawn` does. In a test that holds the starts of this thread (`HeldStarts`), the start waits
/// instead until the test runs it.
fn start_or_hold(busy: Busy, work: impl FnOnce() + Send + 'static) {
    #[cfg(test)]
    let Some((busy, work)) = HELD_STARTS.with_borrow_mut(|held| match held {
        Some(held) => {
            held.push_back(HeldStart(Some((busy, Box::new(work)))));
            None
        }
        None => Some((busy, work)),
    }) else {
        return;
    };
    spawn(busy, work);
}

/// For `work` that writes, through `told_work`: what it returns and a panic in it are told to the
/// window through `notices`, and `held` (the busy pointer, the count of writing) is dropped only
/// after the telling.
pub(crate) fn spawn_told(
    notices: NoticeSender,
    ctx: &eframe::egui::Context,
    held: impl Send + 'static,
    work: impl FnOnce() -> Option<Told> + Send + 'static,
) {
    let work = told_work(notices, ctx, held, work);
    start_or_hold(Busy::ShownBy(ShownBy::WhatItHolds), work);
}

/// In a test, that of the `TestClock` installed on this thread or on the thread that started it,
/// when there is one.
pub(crate) fn now() -> std::time::Instant {
    #[cfg(test)]
    if let Some(clock) = TEST_CLOCK.with_borrow(Clone::clone) {
        return *lock_even_if_poisoned(&clock);
    }
    std::time::Instant::now()
}

/// For a test of what work costs. A loaded machine that keeps the thread waiting to run stretches
/// the time the work takes, but not the processor time it uses. `None` when the system has no clock
/// of the thread.
#[cfg(test)]
pub(crate) fn processor_time_of_this_thread() -> Option<std::time::Duration> {
    let clock = ThreadClock::of_this_thread()?;
    clock.used().map(std::time::Duration::from_nanos)
}

#[cfg(test)]
pub(crate) fn spawn_in_a_test<R: Send + 'static>(
    work: impl FnOnce() -> R + Send + 'static,
) -> std::thread::JoinHandle<R> {
    // No busy pointer: a test's own thread, which the test waits for itself.
    #[allow(clippy::disallowed_methods)] // a test's own thread, which no busy pointer counts
    std::thread::spawn(work)
}

/// As `spawn_in_a_test` does. Returns the error of a thread that could not be started.
#[cfg(test)]
pub(crate) fn named_thread_in_a_test<R: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> R + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<R>> {
    // No busy pointer: a test's own thread, which the test waits for itself.
    #[allow(clippy::disallowed_methods)] // a test's own named thread, which no pointer counts
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
}

/// When `path` is one of `BREAKING_FILES`, for a test of what a file that breaks the work does to
/// the files after it.
#[cfg(test)]
pub(crate) fn panic_in_a_test_at(path: &std::path::Path) {
    if lock_even_if_poisoned(&BREAKING_FILES)
        .iter()
        .any(|p| p == path)
    {
        panic!("a file that breaks the work");
    }
}

/// `None` when `work` panics. A worker uses this around each file it reads or writes, so that a
/// file that breaks a decoder or a parser costs only that file, not the worker thread and every
/// file after it. This is the one place Glimt catches a panic
/// (`source_rules::panics_are_caught_in_one_place`).
pub(crate) fn catch_panic<T>(work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

/// Also when a thread panicked while it held the lock. A panic is caught where it happens
/// (`catch_panic`), so what the mutex holds is still whole. This is the one way Glimt locks a mutex
/// (clippy.toml).
pub(crate) fn lock_even_if_poisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    #[allow(clippy::disallowed_methods)] // the one place that locks, recovering a poisoned lock
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// As `lock_even_if_poisoned` does for a mutex. This is the one way Glimt reads through a `RwLock`
/// (clippy.toml).
pub(crate) fn read_even_if_poisoned<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    #[allow(clippy::disallowed_methods)] // the one place that reads, recovering a poisoned lock
    lock.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// As `lock_even_if_poisoned` does for a mutex. This is the one way Glimt writes through a `RwLock`
/// (clippy.toml).
pub(crate) fn write_even_if_poisoned<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    #[allow(clippy::disallowed_methods)] // the one place that writes, recovering a poisoned lock
    lock.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use crate::support::threads;
    use eframe::egui;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::thread;

    /// Risk: the user's own keys are dropped without a word after a caught panic.
    #[test]
    fn a_poisoned_rwlock_is_still_written() {
        let lock = std::sync::RwLock::new(1);
        let poisoned = super::catch_panic(|| {
            let _held = super::write_even_if_poisoned(&lock);
            panic!("a broken file");
        });
        assert!(poisoned.is_none() && lock.is_poisoned());
        *super::write_even_if_poisoned(&lock) = 2;
        assert_eq!(*super::read_even_if_poisoned(&lock), 2);
    }

    /// So it shows at once, not when the mouse next moves.
    #[test]
    fn a_notice_asks_for_a_frame() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ctx = egui::Context::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let (notice_sender, rx) = super::NoticeSender::new(&ctx);
        threads::spawn_in_a_test(move || notice_sender.send("done".into()).unwrap())
            .join()
            .unwrap();
        assert_eq!(rx.try_recv(), Ok(super::Told::Notice("done".into())));
        assert!(asked.load(Ordering::Relaxed) > 0);
    }

    /// Risk: a shorter list of results, which the callers zip with the wrong items.
    #[test]
    fn in_parts_passes_a_panic_on() {
        let items: Vec<u32> = (0..100).collect();
        let got = std::panic::catch_unwind(|| {
            super::in_parts(&items, 4, |part, at| match at {
                25 => panic!("a part breaks"),
                _ => part.to_vec(),
            })
        });
        assert!(got.is_err());
        assert_eq!(super::in_parts(&items, 4, |part, _| part.to_vec()), items);
    }

    /// An answer is taken once. A thread gone without one is told once, and then nothing waits for
    /// it.
    #[test]
    fn a_thread_gone_is_noticed_once() {
        use super::Took;
        let (tx, rx) = mpsc::channel::<u8>();
        let mut rx = super::Receiving::of(rx);
        assert!(matches!(rx.take(), Took::Nothing));
        tx.send(7).unwrap();
        assert!(matches!(rx.take(), Took::Answer(7)));
        assert!(rx.is_none());
        let (tx, rx) = mpsc::channel::<u8>();
        let mut rx = super::Receiving::of(rx);
        drop(tx);
        assert!(matches!(rx.take(), Took::Gone));
        assert!(matches!(rx.take(), Took::Nothing));
    }

    /// The stuck one ends when its job returns, and its answer still comes. Risk: one read from a
    /// share that stopped answering holds the pool for good.
    #[test]
    fn a_stuck_worker_is_replaced() {
        use std::path::PathBuf;
        use std::time::Duration;
        let (jobs, rx) = mpsc::channel::<PathBuf>();
        let (done_tx, done) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let work = move |job: PathBuf| {
            if job.ends_with("0") {
                let _ = super::lock_even_if_poisoned(&held).recv();
            }
            done_tx.send(job).unwrap();
        };
        super::spawn_worker_pool(1, Duration::from_millis(200), rx, |_| {}, |_| None, work);
        for name in ["/a/0", "/b/1", "/c/2"] {
            jobs.send(PathBuf::from(name)).unwrap();
        }
        let five_seconds = Duration::from_secs(5);
        assert_eq!(
            done.recv_timeout(five_seconds),
            Ok(PathBuf::from("/b/1")),
            "a job waited behind a stuck one"
        );
        assert_eq!(done.recv_timeout(five_seconds), Ok(PathBuf::from("/c/2")));
        release.send(()).unwrap();
        assert_eq!(done.recv_timeout(five_seconds), Ok(PathBuf::from("/a/0")));
    }

    /// A pool of one worker that sets jobs aside by their folder. A job in "/share" waits for
    /// `answers`, as a read from a share that stopped answering does, and panics when its name ends
    /// in "panics". Returns the sending half and the jobs done, in order.
    fn pool_beside_a_share(
        answers: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> (
        mpsc::Sender<std::path::PathBuf>,
        mpsc::Receiver<std::path::PathBuf>,
    ) {
        use std::path::PathBuf;
        use std::sync::atomic::Ordering;
        let (jobs, rx) = mpsc::channel::<PathBuf>();
        let (done_tx, done) = mpsc::channel();
        let answers = answers.clone();
        let work = move |job: PathBuf| {
            while job.starts_with("/share") && !answers.load(Ordering::SeqCst) {
                thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!job.ends_with("panics"), "a broken file");
            done_tx.send(job).unwrap();
        };
        let by_folder = |job: &PathBuf| Some((job.parent()?.to_path_buf(), job.clone()));
        let stuck_after = std::time::Duration::from_millis(100);
        super::spawn_worker_pool(1, stuck_after, rx, |_| {}, by_folder, work);
        (jobs, done)
    }

    /// It gives up one worker, and its later jobs are set aside until the share answers again.
    /// Risk: each gives up another worker, until `MOST_STUCK` are stuck and no job of any folder is
    /// done (#154).
    #[test]
    fn a_stalled_folder_does_not_use_up_the_pool() {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, Ordering};
        let answers = std::sync::Arc::new(AtomicBool::new(false));
        let (jobs, done) = pool_beside_a_share(&answers);
        for n in 0..=super::MOST_STUCK + 8 {
            jobs.send(PathBuf::from(format!("/share/{n}.jpg"))).unwrap();
        }
        jobs.send(PathBuf::from("/local/a.jpg")).unwrap();
        let ten_seconds = std::time::Duration::from_secs(10);
        assert_eq!(
            done.recv_timeout(ten_seconds),
            Ok(PathBuf::from("/local/a.jpg")),
            "the stalled folder used up the pool"
        );
        answers.store(true, Ordering::SeqCst);
        for _ in 0..=super::MOST_STUCK + 8 {
            let job = done.recv_timeout(ten_seconds).unwrap();
            assert!(job.starts_with("/share"), "{job:?}");
        }
    }

    /// As nothing is set aside.
    #[test]
    fn an_idle_pool_does_not_wake() {
        use std::sync::atomic::Ordering;
        let (jobs, rx) = mpsc::channel::<std::path::PathBuf>();
        let stuck_after = std::time::Duration::from_secs(3600);
        let pool = super::start_pool(2, stuck_after, rx, |_| {}, |_| None, |_| {});
        thread::sleep(std::time::Duration::from_secs(1));
        assert_eq!(pool.wakeups.load(Ordering::Relaxed), 0, "an idle pool woke");
        drop(jobs);
    }

    /// The user comes back to a folder whose share is still down. Only the newest is done once the
    /// share answers (#262).
    #[test]
    fn a_job_set_aside_again_takes_the_place_of_the_one_before() {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, Ordering};
        let answers = std::sync::Arc::new(AtomicBool::new(false));
        let (jobs, rx) = mpsc::channel::<(PathBuf, u32)>();
        let (done_tx, done) = mpsc::channel();
        let still_down = answers.clone();
        let work = move |job: (PathBuf, u32)| {
            while job.0.starts_with("/share") && !still_down.load(Ordering::SeqCst) {
                thread::sleep(std::time::Duration::from_millis(5));
            }
            done_tx.send(job).unwrap();
        };
        let by_folder = |job: &(PathBuf, u32)| Some((job.0.parent()?.to_path_buf(), job.0.clone()));
        let stuck_after = std::time::Duration::from_millis(100);
        let pool = super::start_pool(1, stuck_after, rx, |_| {}, by_folder, work);
        jobs.send((PathBuf::from("/share/0.jpg"), 0)).unwrap();
        for n in 1..=50 {
            jobs.send((PathBuf::from("/share/1.jpg"), n)).unwrap();
        }
        jobs.send((PathBuf::from("/local/a.jpg"), 0)).unwrap();
        let ten_seconds = std::time::Duration::from_secs(10);
        assert_eq!(
            done.recv_timeout(ten_seconds),
            Ok((PathBuf::from("/local/a.jpg"), 0))
        );
        let set_aside = super::lock_even_if_poisoned(&pool.stalled).set_aside.len();
        assert_eq!(set_aside, 1, "the jobs set aside grew");
        answers.store(true, Ordering::SeqCst);
        let mut rest = vec![
            done.recv_timeout(ten_seconds).unwrap(),
            done.recv_timeout(ten_seconds).unwrap(),
        ];
        rest.sort();
        assert_eq!(
            rest,
            [
                (PathBuf::from("/share/0.jpg"), 0),
                (PathBuf::from("/share/1.jpg"), 50)
            ]
        );
        let more = done.recv_timeout(std::time::Duration::from_millis(300));
        assert!(more.is_err(), "{more:?}");
    }

    /// And the jobs set aside are done, when the job that stalled it panics after it was given up.
    #[test]
    fn a_stalled_folder_is_let_go_after_a_panic() {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, Ordering};
        let answers = std::sync::Arc::new(AtomicBool::new(false));
        let (jobs, done) = pool_beside_a_share(&answers);
        jobs.send(PathBuf::from("/share/panics")).unwrap();
        jobs.send(PathBuf::from("/share/next.jpg")).unwrap();
        jobs.send(PathBuf::from("/local/a.jpg")).unwrap();
        let ten_seconds = std::time::Duration::from_secs(10);
        assert_eq!(
            done.recv_timeout(ten_seconds),
            Ok(PathBuf::from("/local/a.jpg"))
        );
        answers.store(true, Ordering::SeqCst);
        assert_eq!(
            done.recv_timeout(ten_seconds),
            Ok(PathBuf::from("/share/next.jpg")),
            "a job set aside stayed after the stalled job panicked"
        );
    }

    /// And its note of the job goes. Risk: the note reads the clock of a thread that is gone, which
    /// the system may give to another thread, and the place is never filled.
    #[test]
    fn a_worker_ended_by_a_panic_is_replaced_at_once() {
        use std::path::PathBuf;
        use std::time::Duration;
        let (jobs, rx) = mpsc::channel::<PathBuf>();
        let (done_tx, done) = mpsc::channel();
        let work = move |job: PathBuf| {
            assert!(!job.ends_with("panics"), "a broken file");
            done_tx.send(job).unwrap();
        };
        super::spawn_worker_pool(1, Duration::from_secs(3600), rx, |_| {}, |_| None, work);
        for name in ["/a/panics", "/b/next"] {
            jobs.send(PathBuf::from(name)).unwrap();
        }
        assert_eq!(
            done.recv_timeout(Duration::from_secs(5)),
            Ok(PathBuf::from("/b/next")),
            "the place of a worker ended by a panic was not filled"
        );
    }

    /// After `Progress::CEILING` times `stuck_after`, one that runs on the processor for ever, as a
    /// decoder sent into an endless loop by a crafted file does. Its folder is not set aside. The
    /// jobs read a clock that shows them on the processor at every look
    /// (`ThreadClock::OnTheProcessorInATest`), so a loaded machine cannot make the job look
    /// stalled.
    #[test]
    fn a_job_that_never_ends_is_given_up() {
        use std::path::PathBuf;
        use std::time::Duration;
        let stuck_after = Duration::from_millis(50);
        let (stop, stopped) = mpsc::channel::<()>();
        let stopped = Mutex::new(stopped);
        let (jobs, rx) = mpsc::channel::<PathBuf>();
        let (done_tx, done) = mpsc::channel();
        let work = move |job: PathBuf| {
            if job.ends_with("endless.jpg") {
                let _ = super::lock_even_if_poisoned(&stopped).recv();
            }
            done_tx.send(job).unwrap();
        };
        let by_folder = |job: &PathBuf| Some((job.parent()?.to_path_buf(), job.clone()));
        // Marked before it takes a job, so the mark is there when the job's progress is noted.
        let on_the_processor = |_| super::IS_ON_THE_PROCESSOR_IN_A_TEST.set(true);
        super::spawn_worker_pool(1, stuck_after, rx, on_the_processor, by_folder, work);
        jobs.send(PathBuf::from("/crafted/endless.jpg")).unwrap();
        jobs.send(PathBuf::from("/crafted/next.jpg")).unwrap();
        let next = done.recv_timeout(Duration::from_secs(10));
        drop(stop);
        assert_eq!(
            next,
            Ok(PathBuf::from("/crafted/next.jpg")),
            "the endless job was kept, or its folder set aside"
        );
    }

    /// Risk: a preload that waited long for another job is given up as soon as it begins to decode.
    /// The job reads a clock that shows it on the processor at every look
    /// (`ThreadClock::OnTheProcessorInATest`), so only the ceiling can make it stuck.
    #[test]
    fn the_ceiling_counts_from_the_end_of_a_wait_for_room() {
        use std::time::Duration;
        let stuck_after = Duration::from_millis(50);
        // Cleared at once, so no later test on this thread reads that clock.
        super::IS_ON_THE_PROCESSOR_IN_A_TEST.set(true);
        let mut progress = super::Progress::of_this_thread();
        super::IS_ON_THE_PROCESSOR_IN_A_TEST.set(false);
        let waiting = super::WaitingForRoom::start();
        let start = std::time::Instant::now();
        // Each look comes after the sleep, so the last look of the wait comes right before the wait
        // ends, and a sleep that a loaded machine stretches past the ceiling is not counted.
        while start.elapsed() < stuck_after * (super::Progress::CEILING + 2) {
            thread::sleep(Duration::from_millis(10));
            assert!(
                !progress.is_stuck(stuck_after),
                "a job waiting for room was stuck"
            );
        }
        drop(waiting);
        assert!(
            !progress.is_stuck(stuck_after),
            "the wait for room counted against the ceiling"
        );
    }

    #[test]
    fn cpu_levels() {
        use super::{background_threads_at, cores, thumb_threads_at};
        // By level, not the global one: a window made by a test beside it sets that.
        let at = |level| (thumb_threads_at(level, 4), background_threads_at(level));
        assert_eq!(at(0), (1, cores().min(2)));
        assert_eq!(at(1), (2, cores()));
        assert_eq!(at(2), (cores(), cores()));
        assert_eq!(thumb_threads_at(1, 1), 1);
    }

    /// And then asks for a frame. A panic lets the pointer go too, but asks for no frame. Risk:
    /// `--remote … --wait` answers before the work is done, or a pointer is left on until the mouse
    /// moves.
    #[test]
    fn a_thread_holds_its_busy_pointer_until_its_work_ends() {
        use super::{Busy, Working, spawn};
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        // The busy count when the frame is asked for, `usize::MAX` before it is.
        let at_frame = Arc::new(AtomicUsize::new(usize::MAX));
        let (seen, counted) = (at_frame.clone(), count.clone());
        ctx.set_request_repaint_callback(move |_| {
            seen.store(counted.load(Ordering::SeqCst), Ordering::SeqCst);
        });
        let during = count.clone();
        let pointer = Busy::Pointer(Working::new(&count), ctx.clone());
        let held = spawn(pointer, move || during.load(Ordering::SeqCst));
        assert_eq!(held.join().unwrap(), 1, "the pointer went before the work");
        assert_eq!(
            count.load(Ordering::SeqCst),
            0,
            "the pointer stayed after the work"
        );
        assert_eq!(
            at_frame.load(Ordering::SeqCst),
            0,
            "the frame came before the pointer went"
        );
        let broke = spawn(Busy::Pointer(Working::new(&count), ctx), || {
            panic!("a broken file");
        });
        assert!(broke.join().is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    /// Risk: `--remote … --wait` answers while work started by `spawn_answering` runs, or between
    /// its end and the window's handling of its answer.
    #[test]
    fn an_answer_keeps_the_pointer_of_its_work_until_it_is_handled() {
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        let (answers, rx) = super::answer_channel(&count);
        let (go, wait) = mpsc::channel::<()>();
        super::spawn_answering(answers, &ctx, move || {
            let _ = wait.recv();
            5
        });
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "no pointer while the work runs"
        );
        go.send(()).unwrap();
        let (answer, pointer) = rx.recv().unwrap();
        assert_eq!(answer, 5);
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "the answer came without its pointer"
        );
        drop(pointer);
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    /// It ends no channel. Risk: it is told nowhere, or the later work's answers are lost too
    /// (#395).
    #[test]
    fn a_panic_in_work_for_a_kept_sender_is_answered() {
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        let (answers, rx) = super::kept_answer_channel(&count);
        let mut rx = super::Receiving::of(rx);
        super::spawn_answering_to(&answers, &ctx, 1, |_| -> u8 { panic!("a broken profile") });
        super::spawn_answering_to(&answers, &ctx, 2, |&asked| asked * 10);
        let mut answered = Vec::new();
        while answered.len() < 2 {
            match rx.wait_next(std::time::Duration::from_secs(10)) {
                super::Took::Answer((answer, _pointer)) => {
                    answered.push((answer.asked, answer.done))
                }
                super::Took::Nothing | super::Took::Gone => break,
            }
        }
        answered.sort_by_key(|a| a.0);
        assert_eq!(answered, [(1, Err(super::Broke)), (2, Ok(20))]);
        assert_eq!(count.load(Ordering::SeqCst), 0, "a pointer stayed");
        assert!(rx.is_some(), "the channel ended with a kept sender");
    }

    /// Risk: a race with the window does not show, as held work ran before the test let it go, or
    /// on the test's own thread.
    #[test]
    fn a_held_start_runs_on_its_own_thread_only_when_the_test_runs_it() {
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        let (answers, rx) = super::answer_channel(&count);
        let held = super::HeldStarts::on_this_thread();
        super::spawn_answering(answers, &ctx, thread::current);
        let start = held.next();
        drop(held);
        assert_eq!(count.load(Ordering::SeqCst), 1, "held without its pointer");
        let waited = std::time::Duration::from_millis(100);
        assert!(rx.recv_timeout(waited).is_err(), "ran before it was let go");
        start.run();
        let (ran_on, _pointer) = rx.recv().unwrap();
        assert_ne!(ran_on.id(), thread::current().id(), "ran inline");
    }

    #[test]
    fn busy_ends_with_a_panic() {
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let count = Arc::new(AtomicUsize::new(0));
        let pointer = super::Working::new(&count);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let _ = threads::spawn_in_a_test(move || {
            let _pointer = pointer;
            panic!("a broken file");
        })
        .join();
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }
}
