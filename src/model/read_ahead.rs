//! Reads the next folders of a tree on a share ahead of its walk, several at once.

use crate::support::threads::lock_even_if_poisoned;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// What the readers have read and are to read, by the folders' paths.
pub(crate) struct ReadAhead<T> {
    folders: Mutex<Folders<T>>,
    changed: Condvar,
    readers: usize,
}

struct Folders<T> {
    /// The one the walk comes to first is last.
    wanted: Vec<PathBuf>,
    reading: HashSet<PathBuf>,
    /// `None` for one that the walk must read itself.
    read: HashMap<PathBuf, Option<T>>,
    ended: bool,
}

impl<T> ReadAhead<T> {
    /// What a reader read of `folder`, waited for when it is being read. `None` when the walk must
    /// read it itself. `next` are the folders the walk comes to after it, the first of them first.
    pub(crate) fn take(&self, folder: &Path, next: impl Iterator<Item = PathBuf>) -> Option<T> {
        if self.readers < 2 {
            return None;
        }
        let mut folders = lock_even_if_poisoned(&self.folders);
        // Few enough that the folders read take little memory.
        let mut wanted: Vec<PathBuf> = (next.take(2 * self.readers))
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

    fn read_until_ended(&self, read: &impl Fn(&Path) -> Option<T>) {
        while let Some(folder) = self.next_to_read() {
            let mut reading = Reading {
                ahead: self,
                folder,
                read: None,
            };
            reading.read = read(&reading.folder);
        }
    }

    /// Waits until a folder is wanted. `None` when the walk has ended.
    fn next_to_read(&self) -> Option<PathBuf> {
        let mut folders = lock_even_if_poisoned(&self.folders);
        loop {
            if folders.ended {
                return None;
            }
            if let Some(folder) = folders.wanted.pop() {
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
    read: Option<T>,
}

impl<T> Drop for Reading<'_, T> {
    fn drop(&mut self) {
        let mut folders = lock_even_if_poisoned(&self.ahead.folders);
        let folder = std::mem::take(&mut self.folder);
        folders.reading.remove(&folder);
        folders.read.insert(folder, self.read.take());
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

/// How many threads read the folders of a tree on a mount of `kind`, the walk's own among them.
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

/// Runs `walk` in this thread, with `readers` less one threads that `read` the folders it asks for
/// ahead (`ReadAhead::take`). `read` gives `None` for a folder that the walk must read itself.
pub(crate) fn with_readers<T: Send, R>(
    readers: usize,
    read: impl Fn(&Path) -> Option<T> + Sync,
    walk: impl FnOnce(&ReadAhead<T>) -> R,
) -> R {
    let ahead = ReadAhead {
        folders: Mutex::new(Folders {
            wanted: Vec::new(),
            reading: HashSet::new(),
            read: HashMap::new(),
            ended: false,
        }),
        changed: Condvar::new(),
        readers,
    };
    if readers < 2 {
        return walk(&ahead);
    }
    // One thread starts the others once the walk asks for folders ahead, so a share that does not
    // answer for the tree's own folder holds no more than this one and the walk's.
    let start_the_readers = || {
        if ahead.is_asked_for_folders() {
            let read_on = || ahead.read_until_ended(&read);
            beside(readers - 2, read_on, read_on);
        }
    };
    beside(1, start_the_readers, || {
        let _ends = EndsReaders(&ahead);
        walk(&ahead)
    })
}

/// Runs `own` in this thread as soon as `count` threads that run `work` are started. When the
/// system refuses one of them, this panics without running `own`, once those started have ended.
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
    crate::support::threads::at_once(works, |()| {
        if let Some(own) = own.take() {
            done = Some(own());
        }
    });
    done.unwrap_or_else(|| unreachable!("at_once gives back the first work"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_folders_that_come_next_are_read_at_once() {
        let (started, starts) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel::<()>();
        let gone = Mutex::new(gone);
        let read = |folder: &Path| {
            started.send(folder.to_owned()).unwrap();
            // Held until both have started, or the test has failed.
            let _ = lock_even_if_poisoned(&gone).recv_timeout(Duration::from_secs(20));
            Some(folder.to_owned())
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
        let read = |_: &Path| -> Option<()> {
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
