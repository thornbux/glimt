//! Reads the next folders of a tree on a share ahead of its walk, as many at once as the share
//! gives more for.

use crate::support::threads::{at_once, lock_even_if_poisoned};
use std::collections::{HashMap, HashSet};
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
/// How long after more readers gave nothing they are tried again, twice as long each time.
const TRIED_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// The names that a folder's own cost counts as, so that empty folders count too.
const A_FOLDER_COUNTS_AS: usize = 20;

/// What a reader read of a folder.
pub(crate) struct Read<T> {
    /// `None` when the walk must read the folder itself.
    pub(crate) what: Option<T>,
    /// How many names the folder gave.
    pub(crate) names: usize,
    /// Whether an image went first, so that the time says nothing of the share.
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

/// How many folders are read at once: twice as many as long as that gives `WORTH_IT` times as many
/// names a second, and else as before.
#[derive(Debug)]
struct Pace {
    at_most: usize,
    at_once: usize,
    /// The names a second that half as many gave, while `at_once` is tried.
    half_gave: Option<f64>,
    /// The names a second when `at_once` was settled on. A share that gives less than half of it
    /// has changed.
    settled_at: f64,
    try_more_at: Option<Instant>,
    try_more_after: Duration,
    /// Folders begun before `at_once` changed, which are not measured.
    begun_before: usize,
    measured_since: Option<Instant>,
    folders: usize,
    names: usize,
}

impl Pace {
    fn new(at_most: usize) -> Self {
        Pace {
            at_most,
            at_once: AT_FIRST.min(at_most),
            half_gave: None,
            settled_at: 0.0,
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
        self.names += names + A_FOLDER_COUNTS_AS;
        let time = now.saturating_duration_since(since);
        if time < MEASURED_FOR || self.folders < 2 * self.at_once {
            return;
        }
        let gives = self.names as f64 / time.as_secs_f64();
        self.measure_from(now);
        let before = self.at_once;
        self.judge(gives, now);
        if self.at_once != before {
            (self.measured_since, self.begun_before) = (None, reading);
        }
    }

    fn measure_from(&mut self, now: Instant) {
        (self.measured_since, self.folders, self.names) = (Some(now), 0, 0);
    }

    /// `at_once` folders at a time gave `gives` names a second.
    fn judge(&mut self, gives: f64, now: Instant) {
        if let Some(half_gave) = self.half_gave.take() {
            if gives < half_gave * WORTH_IT {
                self.at_once /= 2;
                self.settled_at = half_gave;
                self.try_more_at = Some(now + self.try_more_after);
                self.try_more_after *= 2;
                return;
            }
            self.try_more_after = TRIED_AGAIN_AFTER;
        } else if gives < self.settled_at / 2.0 {
            *self = Pace::new(self.at_most);
            return;
        } else if self.try_more_at.is_some_and(|at| now < at) {
            return;
        }
        self.settled_at = gives;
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
    let folders = lock_even_if_poisoned(&ahead.folders);
    let (read, names) = folders.so_far;
    if read > 0 {
        eprintln!(
            "folders read ahead: {read}, {:.0} names a second, at last {} at once",
            names as f64 / began.elapsed().as_secs_f64(),
            folders.pace.at_once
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

    /// The numbers of folders read at once over `seconds`, on a share that gives `names(at_once)`
    /// names a second in folders of 80 names.
    fn paces(
        pace: &mut Pace,
        now: &mut Instant,
        seconds: f64,
        names: fn(usize) -> f64,
    ) -> Vec<usize> {
        let (end, mut seen) = (*now + Duration::from_secs_f64(seconds), vec![pace.at_once]);
        while *now < end {
            *now += Duration::from_secs_f64(100.0 / names(pace.at_once));
            pace.folder_read(80, false, pace.at_once - 1, *now);
            if seen.last() != Some(&pace.at_once) {
                seen.push(pace.at_once);
            }
        }
        seen
    }

    /// Risk: a share with one slow disk gets a queue that the image shown waits behind, or a fast
    /// one stays slow.
    #[test]
    fn as_many_folders_are_read_at_once_as_the_share_gives_more_for() {
        let far_away: fn(usize) -> f64 = |at_once| 10_000.0 * at_once as f64;
        let one_disk: fn(usize) -> f64 = |_| 500.0;
        let (mut pace, mut now) = (Pace::new(8), Instant::now());
        assert_eq!(paces(&mut pace, &mut now, 3.0, far_away), [2, 4, 8]);
        assert_eq!(paces(&mut pace, &mut now, 30.0, far_away), [8]);
        // It becomes slow: two again, and four tried now and then, less and less often.
        let seen = paces(&mut pace, &mut now, 60.0, one_disk);
        assert_eq!(seen, [8, 2, 4, 2, 4, 2, 4, 2]);
        // And fast again.
        assert_eq!(paces(&mut pace, &mut now, 90.0, far_away).last(), Some(&8));
        // A kind of mount that serves fewer gets no more.
        let mut pace = Pace::new(4);
        assert_eq!(paces(&mut pace, &mut now, 60.0, far_away), [2, 4]);
    }

    /// Risk: the time that an image took is counted as the share's, and the readers go up or down
    /// for it.
    #[test]
    fn a_folder_that_gave_way_to_an_image_is_not_measured() {
        let (mut pace, mut now) = (Pace::new(8), Instant::now());
        for n in 0..200 {
            now += Duration::from_millis(50);
            pace.folder_read(80, n % 3 == 0, 1, now);
        }
        assert_eq!(pace.at_once, AT_FIRST);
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
