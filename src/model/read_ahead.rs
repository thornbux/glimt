//! Reads the next folders of a tree on a share ahead of its walk, as many at once as the share
//! gives more for.

use crate::support::threads::{at_once, lock_even_if_poisoned};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// How many folders are read at once at first. Two cost a share that has one slow disk little.
const AT_FIRST: usize = 2;
/// How much more twice as many must give to be kept. A simulated disk that served one call at a
/// time gave at most 1.16 times as much to eight readers as to one, and a share 4 ms away 2.1 times
/// as much to three as to one.
const WORTH_IT: f64 = 1.25;
/// The shortest time that a number of readers is measured.
const MEASURED_FOR: Duration = Duration::from_millis(300);
/// The fewest folders that are measured, for each that is read at once.
const MEASURED_FOLDERS: usize = 4;
/// How long after more readers gave nothing they are tried again, twice as long each time.
const TRIED_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// The longest of these, for a share that was slow for a while. A try that took long is followed by
/// four times its own time all the same, so that the tries take about a fifth of the time at most.
const TRIED_AGAIN_AT_LAST: Duration = Duration::from_secs(120);

/// What a reader read of a folder.
pub(crate) struct Read<T> {
    /// `None` when the walk must read the folder itself.
    pub(crate) what: Option<T>,
    /// How many names the folder gave.
    pub(crate) names: usize,
    /// Whether an image or a program being started went first, so that the time says nothing of the
    /// share.
    pub(crate) gave_way: bool,
}

/// What the readers have read and are to read, by the folders' paths.
pub(crate) struct ReadAhead<T> {
    folders: Mutex<Folders<T>>,
    changed: Condvar,
    /// Whether any reader reads ahead.
    has_readers: bool,
}

struct Folders<T> {
    /// The one the walk comes to first is last.
    wanted: Vec<PathBuf>,
    reading: HashSet<PathBuf>,
    /// `None` for one that the walk must read itself.
    read: HashMap<PathBuf, Option<T>>,
    pace: Pace,
    /// The folders and names read ahead since the start, for the line in the terminal.
    so_far: (usize, usize),
    ended: bool,
}

/// How much a share gives in a second. Folders are of very unequal sizes, and a large one gives
/// many names in little time. But a share that serves one call at a time cannot give more of both.
#[derive(Clone, Copy, Debug, Default)]
struct Gives {
    folders: f64,
    names: f64,
}

/// How many folders are read at once: twice as many as long as that gives `WORTH_IT` times as much,
/// and else as before.
#[derive(Debug)]
struct Pace {
    at_most: usize,
    at_once: usize,
    /// What half as many gave, while `at_once` is tried.
    half_gave: Option<Gives>,
    /// What `at_once` gave when it was settled on. A share that gives less than half of it, in
    /// folders and in names, has changed.
    settled_at: Gives,
    try_more_at: Option<Instant>,
    try_more_after: Duration,
    /// How many folders were being read when `at_once` changed. As many of the next ones are not
    /// measured.
    begun_before: usize,
    measured_since: Option<Instant>,
    folders: usize,
    names: usize,
}

impl Gives {
    fn at_least(self, times: f64, other: Gives) -> bool {
        self.folders >= times * other.folders && self.names >= times * other.names
    }
}

impl Pace {
    fn new(at_most: usize) -> Self {
        Pace {
            at_most,
            at_once: AT_FIRST.min(at_most),
            half_gave: None,
            settled_at: Gives::default(),
            try_more_at: None,
            try_more_after: TRIED_AGAIN_AFTER,
            begun_before: 0,
            measured_since: None,
            folders: 0,
            names: 0,
        }
    }

    /// A folder of `names` names was read at `now`, while `reading` others still are. With
    /// `gave_way` the measuring starts over.
    fn folder_read(&mut self, names: usize, gave_way: bool, reading: usize, now: Instant) {
        if gave_way && let Some(half_gave) = self.half_gave.take() {
            // Images would else make the try, and the queue that they wait behind, last.
            self.at_once /= 2;
            self.settled_at = half_gave;
            self.try_more_at = Some(now + TRIED_AGAIN_AFTER);
        }
        if self.begun_before > 0 && !gave_way {
            self.begun_before -= 1;
            return;
        }
        let Some(since) = self.measured_since.filter(|_| !gave_way) else {
            self.begun_before = 0;
            self.measure_from(now);
            return;
        };
        self.folders += 1;
        self.names += names;
        let time = now.saturating_duration_since(since);
        if time < MEASURED_FOR || self.folders < MEASURED_FOLDERS * self.at_once {
            return;
        }
        let gives = Gives {
            folders: self.folders as f64 / time.as_secs_f64(),
            names: self.names as f64 / time.as_secs_f64(),
        };
        self.measure_from(now);
        let before = self.at_once;
        self.judge(gives, time, now);
        if self.at_once != before {
            (self.measured_since, self.begun_before) = (None, reading);
        }
    }

    fn measure_from(&mut self, now: Instant) {
        (self.measured_since, self.folders, self.names) = (Some(now), 0, 0);
    }

    /// `at_once` folders at a time gave `gives` for `time`.
    fn judge(&mut self, gives: Gives, time: Duration, now: Instant) {
        match self.half_gave {
            Some(half_gave) if !gives.at_least(WORTH_IT, half_gave) => {
                self.at_once /= 2;
                (self.half_gave, self.settled_at) = (None, half_gave);
                self.try_more_at = Some(now + self.try_more_after.max(4 * time));
                self.try_more_after = (2 * self.try_more_after).min(TRIED_AGAIN_AT_LAST);
                return;
            }
            Some(_) => {
                (self.half_gave, self.settled_at) = (None, gives);
                self.try_more_after = TRIED_AGAIN_AFTER;
            }
            None if self.settled_at.at_least(2.0, gives) => {
                *self = Pace::new(self.at_most);
                return;
            }
            None if self.try_more_at.is_some_and(|at| now < at) => return,
            None => {}
        }
        if 2 * self.at_once <= self.at_most {
            self.half_gave = Some(gives);
            self.at_once *= 2;
        }
    }
}

impl<T> ReadAhead<T> {
    /// What a reader read of `folder`, waited for when it is being read. `None` when the walk must
    /// read it itself. `next` are the folders the walk comes to after it, the first of them first.
    pub(crate) fn take(&self, folder: &Path, next: impl Iterator<Item = PathBuf>) -> Option<T> {
        if !self.has_readers {
            return None;
        }
        let mut folders = lock_even_if_poisoned(&self.folders);
        // Few enough that the folders read take little memory.
        let mut wanted: Vec<PathBuf> = (next.take(2 * folders.pace.at_once))
            .filter(|f| !folders.reading.contains(f) && !folders.read.contains_key(f))
            .collect();
        wanted.reverse();
        folders.wanted = wanted;
        self.changed.notify_all();
        loop {
            if let Some(read) = folders.read.remove(folder) {
                return read;
            }
            if !folders.reading.contains(folder) {
                return None;
            }
            folders = (self.changed.wait(folders)).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Waits until the walk asks for folders ahead. False when it ended without.
    fn is_asked_for_folders(&self) -> bool {
        let mut folders = lock_even_if_poisoned(&self.folders);
        while folders.wanted.is_empty() && !folders.ended {
            folders = (self.changed.wait(folders)).unwrap_or_else(|e| e.into_inner());
        }
        !folders.ended
    }

    fn read_until_ended(&self, read: &impl Fn(&Path) -> Read<T>) {
        while let Some(folder) = self.next_to_read() {
            let mut reading = Reading {
                ahead: self,
                folder,
                read: Read {
                    what: None,
                    names: 0,
                    gave_way: true,
                },
            };
            reading.read = read(&reading.folder);
        }
    }

    /// Waits until a folder is wanted and one more may be read at once. `None` when the walk has
    /// ended.
    fn next_to_read(&self) -> Option<PathBuf> {
        let mut folders = lock_even_if_poisoned(&self.folders);
        loop {
            if folders.ended {
                return None;
            }
            if folders.reading.len() < folders.pace.at_once
                && let Some(folder) = folders.wanted.pop()
            {
                folders.reading.insert(folder.clone());
                return Some(folder);
            }
            folders = (self.changed.wait(folders)).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// A folder that a reader reads. Its drop hands it over, also when the reading panics, as the walk
/// would else wait for it for ever.
struct Reading<'a, T> {
    ahead: &'a ReadAhead<T>,
    folder: PathBuf,
    read: Read<T>,
}

impl<T> Drop for Reading<'_, T> {
    fn drop(&mut self) {
        let mut folders = lock_even_if_poisoned(&self.ahead.folders);
        let folder = std::mem::take(&mut self.folder);
        folders.reading.remove(&folder);
        folders.read.insert(folder, self.read.what.take());
        let (names, gave_way) = (self.read.names, self.read.gave_way);
        folders.so_far.0 += 1;
        folders.so_far.1 += names;
        let reading = folders.reading.len();
        (folders.pace).folder_read(names, gave_way, reading, Instant::now());
        self.ahead.changed.notify_all();
    }
}

/// Ends the readers also when the walk panics, as its thread then waits for them.
struct EndsReaders<'a, T>(&'a ReadAhead<T>);

impl<T> Drop for EndsReaders<'_, T> {
    fn drop(&mut self) {
        lock_even_if_poisoned(&self.0.folders).ended = true;
        self.0.changed.notify_all();
    }
}

/// How many folders of a tree on a mount of `kind` may be read at once (`Pace` finds how many are).
/// Measured with 1, 2, 4 and 8 readers over a network that took 0.5 and 4 ms to answer, while a
/// photo was read from the same share. On cifs and NFS eight read a tree 2 to 7 times as fast as
/// one, and the photo came at most 12 ms later. On sshfs the photo waited behind eight. On gvfs to
/// smb four read hardly faster than two, and the photo took three times as long. A kind not
/// measured has one reader.
pub(crate) fn readers_on(kind: Option<&str>) -> usize {
    match kind {
        Some("cifs" | "smb3" | "nfs" | "nfs4") => 8,
        Some("fuse.sshfs") => 4,
        _ => 1,
    }
}

/// Runs `walk` in this thread, with up to `readers` others that `read` the folders it asks for
/// ahead (`ReadAhead::take`). With fewer than two the walk reads every folder itself, and a thread
/// that the system refuses costs speed alone.
pub(crate) fn with_readers<T: Send, R>(
    readers: usize,
    read: impl Fn(&Path) -> Read<T> + Sync,
    walk: impl FnOnce(&ReadAhead<T>) -> R,
) -> R {
    let ahead = ReadAhead {
        folders: Mutex::new(Folders {
            wanted: Vec::new(),
            reading: HashSet::new(),
            read: HashMap::new(),
            pace: Pace::new(readers),
            so_far: (0, 0),
            ended: false,
        }),
        changed: Condvar::new(),
        has_readers: readers > 1,
    };
    if readers < 2 {
        return walk(&ahead);
    }
    // One thread starts the others once the walk asks for folders ahead, so a share that does not
    // answer for the tree's own folder holds no more than this one and the walk's.
    let start_the_readers = || {
        if ahead.is_asked_for_folders() {
            let read_on = || ahead.read_until_ended(&read);
            beside(readers - 1, read_on, read_on);
        }
    };
    let began = Instant::now();
    let walked = beside(1, start_the_readers, || {
        let _ends = EndsReaders(&ahead);
        walk(&ahead)
    });
    let ((read, names), at_once) = {
        let folders = lock_even_if_poisoned(&ahead.folders);
        (folders.so_far, folders.pace.at_once)
    };
    if read > 0 {
        let a_second = names as f64 / began.elapsed().as_secs_f64();
        // `eprintln!` panics when the terminal that Glimt was started from is gone, and the tree
        // read would be lost.
        let _ = writeln!(
            std::io::stderr(),
            "folders read ahead: {read}, {a_second:.0} names a second, at last {at_once} at once"
        );
    }
    walked
}

/// Runs `own` in this thread while up to `count` others run `work`: fewer when the system refuses
/// one. They end before this returns, and one that panics panics the caller too.
fn beside<R>(count: usize, work: impl Fn() + Sync, own: impl FnOnce() -> R) -> R {
    // The first work is none, and its end comes once all are started.
    let works = (0..=count).map(|n| {
        let work = &work;
        move || {
            if n > 0 {
                work();
            }
        }
    });
    let (mut own, mut done) = (Some(own), None);
    let refused = at_once(works, |()| {
        if let Some(own) = own.take() {
            done = Some(own());
        }
    });
    match (done, own) {
        (Some(done), _) => done,
        // Not even the first was started.
        (None, Some(own)) => own(),
        (None, None) => unreachable!("own ran without an end: {refused:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_whole<T>(what: T) -> Read<T> {
        Read {
            what: Some(what),
            names: 1,
            gave_way: false,
        }
    }

    /// The numbers of folders read at once over `seconds`, on a share that gives a folder of
    /// `names(n)` names, the n-th read, after `takes(at_once, names)` seconds.
    fn paces(
        pace: &mut Pace,
        now: &mut Instant,
        seconds: f64,
        names: fn(usize) -> usize,
        takes: fn(f64, f64) -> f64,
    ) -> Vec<usize> {
        let (end, mut seen) = (*now + Duration::from_secs_f64(seconds), vec![pace.at_once]);
        for n in 0.. {
            let names = names(n);
            *now += Duration::from_secs_f64(takes(pace.at_once as f64, names as f64));
            if *now > end {
                break;
            }
            pace.folder_read(names, false, pace.at_once - 1, *now);
            if seen.last() != Some(&pace.at_once) {
                seen.push(pace.at_once);
            }
        }
        seen
    }

    fn far_away(at_once: f64, _: f64) -> f64 {
        0.012 / at_once
    }

    fn one_disk(_: f64, names: f64) -> f64 {
        0.06 + names / 10_000.0
    }

    /// Risk: a share with one slow disk gets a queue that the image shown waits behind, or a fast
    /// one stays slow.
    #[test]
    fn as_many_folders_are_read_at_once_as_the_share_gives_more_for() {
        let (mut pace, mut now) = (Pace::new(8), Instant::now());
        let even = |_| 80;
        assert_eq!(paces(&mut pace, &mut now, 3.0, even, far_away), [2, 4, 8]);
        assert_eq!(paces(&mut pace, &mut now, 30.0, even, far_away), [8]);
        // It becomes slow: two again, and four tried now and then.
        let seen = paces(&mut pace, &mut now, 1000.0, even, one_disk);
        assert_eq!(seen[..4], [8, 2, 4, 2]);
        assert!(seen[1..].iter().all(|&n| n < 8), "{seen:?}");
        // And fast again, within the longest time between two tries.
        let seen = paces(&mut pace, &mut now, 125.0, even, far_away);
        assert_eq!(seen.last(), Some(&8), "{seen:?}");
        // A kind of mount that serves fewer gets no more.
        let mut pace = Pace::new(4);
        assert_eq!(paces(&mut pace, &mut now, 60.0, even, far_away), [2, 4]);
    }

    /// Risk: one large folder among small ones is taken for a share that gives more.
    #[test]
    fn a_large_folder_among_small_ones_brings_no_more_readers() {
        for first in 0..9 {
            let (mut pace, mut now) = (Pace::new(8), Instant::now());
            paces(&mut pace, &mut now, 0.07 * first as f64, |_| 10, one_disk);
            let mixed = |n| if n % 9 == 8 { 1000 } else { 10 };
            let seen = paces(&mut pace, &mut now, 300.0, mixed, one_disk);
            assert!(seen.iter().all(|&n| n < 8), "{first}: {seen:?}");
            assert!(seen.len() > 2, "{first}: {seen:?}");
        }
    }

    /// Risk: the time that an image took is counted as the share's, and the readers go up or down
    /// for it.
    #[test]
    fn a_folder_that_gave_way_to_an_image_is_not_measured() {
        let (mut pace, mut now) = (Pace::new(8), Instant::now());
        for n in 0..200 {
            now += Duration::from_millis(50);
            pace.folder_read(80, n % 3 == 0, 1, now);
            assert_eq!(pace.at_once, AT_FIRST, "{n}");
        }
    }

    /// Risk: an image awaited now and then makes a try of more readers last, and waits behind them.
    #[test]
    fn an_image_ends_a_try_of_more_readers() {
        let (mut pace, mut now) = (Pace::new(8), Instant::now());
        while pace.at_once == AT_FIRST {
            now += Duration::from_millis(200);
            pace.folder_read(80, false, 1, now);
        }
        pace.folder_read(80, true, 1, now);
        assert_eq!(pace.at_once, AT_FIRST);
        // And no new try at once.
        paces(&mut pace, &mut now, 9.0, |_| 80, far_away);
        assert_eq!(pace.at_once, AT_FIRST);
    }

    /// Risk: folders that became smaller, or larger, pass for a share that gives more.
    #[test]
    fn a_share_gives_more_when_it_gives_more_of_both() {
        let gives = |folders, names| Gives { folders, names };
        let half = gives(10.0, 1000.0);
        assert!(gives(13.0, 1300.0).at_least(WORTH_IT, half));
        assert!(!gives(40.0, 1000.0).at_least(WORTH_IT, half));
        assert!(!gives(10.0, 4000.0).at_least(WORTH_IT, half));
    }

    /// `eprintln!` panics when the terminal is gone. Risk: the tree read is then lost.
    #[test]
    fn the_line_in_the_terminal_ends_no_listing() {
        let (code, _) = include_str!("read_ahead.rs")
            .split_once("mod tests")
            .unwrap();
        assert!(code.contains("let _ = writeln!("));
        assert!(!code.lines().any(|l| l.trim().starts_with("eprintln!")));
    }

    /// Risk: all the readers start at once, whatever the share gives.
    #[test]
    fn no_more_folders_are_read_at_once_than_the_pace_says() {
        let (started, starts) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        let gone = Mutex::new(gone);
        let read = |_: &Path| {
            started.send(()).unwrap();
            let _ = lock_even_if_poisoned(&gone).recv_timeout(Duration::from_secs(20));
            read_whole(())
        };
        let names = ["b", "c", "d", "e"].map(PathBuf::from);
        with_readers(8, read, |ahead| {
            ahead.take(Path::new("a"), names.iter().cloned());
            for _ in 0..AT_FIRST {
                starts.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            assert!(starts.recv_timeout(Duration::from_millis(100)).is_err());
            drop(go);
        });
    }

    /// Risk: the tree is told as failed, or the walk waits for ever.
    #[test]
    fn a_thread_that_the_system_refuses_costs_speed_alone() {
        for threads in 0..3 {
            let worked = std::sync::atomic::AtomicUsize::new(0);
            let work = || {
                worked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            };
            let few = || beside(3, work, || "own");
            assert_eq!(
                crate::support::threads::with_few_threads(threads, few),
                "own"
            );
            // The first of the threads only waits for the others to start.
            assert_eq!(worked.into_inner(), usize::saturating_sub(threads, 1));
        }
    }

    #[test]
    fn the_folders_that_come_next_are_read_at_once() {
        let (started, starts) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        let gone = Mutex::new(gone);
        let read = |folder: &Path| {
            started.send(folder.to_owned()).unwrap();
            // Held until both have started, or the test has failed.
            let _ = lock_even_if_poisoned(&gone).recv_timeout(Duration::from_secs(20));
            read_whole(folder.to_owned())
        };
        let names = ["b", "c"].map(PathBuf::from);
        with_readers(3, read, |ahead| {
            assert_eq!(ahead.take(Path::new("a"), names.iter().cloned()), None);
            let mut both = [0, 1].map(|_| starts.recv_timeout(Duration::from_secs(10)).unwrap());
            both.sort();
            assert_eq!(both, names);
            go.send(()).unwrap();
            go.send(()).unwrap();
            for name in &names {
                assert_eq!(ahead.take(name, std::iter::empty()).as_ref(), Some(name));
            }
        });
    }

    /// Risk: the walk waits for ever for a folder whose reader is gone.
    #[test]
    #[should_panic(expected = "a reader fails")]
    fn a_reader_that_panics_does_not_hold_the_walk() {
        let (started, starts) = std::sync::mpsc::channel();
        let read = |_: &Path| -> Read<()> {
            started.send(()).unwrap();
            panic!("a reader fails")
        };
        with_readers(2, read, |ahead| {
            ahead.take(Path::new("a"), std::iter::once("b".into()));
            starts.recv().unwrap();
            assert_eq!(ahead.take(Path::new("b"), std::iter::empty()), None);
        });
    }
}
