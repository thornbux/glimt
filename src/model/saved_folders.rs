//! What each folder of a share held when it was last read, kept beside the saved file lists
//! (`saved_list`) and under the same setting, one file for each folder. A folder that has the same
//! times as then is not read again, so a large tree on a slow share is read once, also when Glimt
//! closed before all of it was. Refresh (F5) reads every folder anew.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

use crate::files::config::OwnPath;
use crate::model::listing::{FolderTimes, ListedName, Types, is_listed, lists_folder_named};
use crate::model::saved_list::{
    Fields, SaveTicket, WRITES_A_FOLDER, packed, put_bytes, unpack, write_or_tell,
};
use crate::support::threads::lock_even_if_poisoned;

/// The folders saved of the place that a listing reads.
#[derive(Clone)]
pub(crate) struct SavedFolders {
    /// The place, as the listing names it and by its real path, by which the folders are saved.
    dir: PathBuf,
    real_dir: PathBuf,
    types: Types,
    /// The endings of the files a listing holds. With a format added or taken away, by another
    /// build or a desktop file, every folder is read again.
    formats: Vec<u8>,
    ticket: SaveTicket,
    /// What was saved before is not used, only written over.
    reads_anew: bool,
    /// Where each mount in the place is, by its real path, with whether its folders are saved
    /// (`tells_its_changes`).
    mounts: Vec<(PathBuf, bool)>,
}

impl SavedFolders {
    pub(crate) fn for_listing(
        dir: &Path,
        types: Types,
        ticket: SaveTicket,
        reads_anew: bool,
    ) -> SavedFolders {
        use crate::files::base::mounts::{mounted_type_or_test, mounts_below_or_test};
        let real_dir = crate::files::base::paths::real_dir(dir);
        let of_place = mounted_type_or_test(&real_dir).is_some_and(|kind| tells_its_changes(&kind));
        let mut mounts = vec![(real_dir.clone(), of_place)];
        mounts.extend(
            mounts_below_or_test(&real_dir)
                .into_iter()
                .map(|(at, what)| {
                    let what = what.to_string_lossy();
                    (at, what.split(' ').next().is_some_and(tells_its_changes))
                }),
        );
        SavedFolders {
            dir: dir.to_path_buf(),
            real_dir,
            mounts,
            types,
            formats: crate::model::listing::listed_endings()
                .join(" ")
                .into_bytes(),
            ticket,
            reads_anew,
        }
    }

    /// With the times `folder` has now, before it is read, or `None` while it has not settled.
    pub(crate) fn with_times_of(&self, folder: &Path) -> Option<(&SavedFolders, FolderTimes)> {
        Some((self, FolderTimes::settled_now(folder)?))
    }

    /// The file, named by the MD5 of the key, and the key. `None` for a folder outside the place or
    /// on a mount whose folders are not saved, and without a cache folder.
    fn file(&self, folder: &Path) -> Option<(OwnPath, Vec<u8>)> {
        let real = self.real_dir.join(folder.strip_prefix(&self.dir).ok()?);
        let on = (self.mounts.iter()).filter(|(at, _)| real.starts_with(at));
        if !on.max_by_key(|(at, _)| at.components().count())?.1 {
            return None;
        }
        let mut key = real.as_os_str().as_encoded_bytes().to_vec();
        key.extend(b"\0one folder\0");
        key.push(u8::from(self.types.hidden));
        let file = crate::files::config::saved_list_file(&crate::images::thumbs::md5(&key))?;
        Some((file, key))
    }

    /// The folders in `folder` and its images, when it has the `times` it had as they were saved.
    /// The file is untrusted, as a saved list is.
    pub(crate) fn recall(
        &self,
        folder: &Path,
        times: FolderTimes,
    ) -> Option<(Vec<PathBuf>, Vec<ListedName>)> {
        if self.reads_anew {
            return None;
        }
        let (file, key) = self.file(folder)?;
        let bytes = crate::images::decode::read_limited(&file).ok()?;
        let (dirs, images) = self.parse_folder(&bytes, &key, times)?;
        Some((dirs.iter().map(|name| folder.join(name)).collect(), images))
    }

    /// Written at once by the thread that read the folder. In the queue of the settings and marks,
    /// the folders of a large tree would hold those back, and the close of the window. A folder
    /// with nothing to list is not saved, as one that is gone for a moment reads as empty.
    pub(crate) fn keep(
        &self,
        folder: &Path,
        times: FolderTimes,
        (dirs, images): (&[PathBuf], &[ListedName]),
    ) {
        let Some((file, key)) = self.file(folder) else {
            return;
        };
        if dirs.is_empty() && images.is_empty() {
            return;
        }
        let bytes = packed(&self.unpacked_folder(&key, times, dirs, images));
        // Cleared since, or with the setting turned off, nothing is written after the clearing.
        let _writing = lock_even_if_poisoned(&WRITES_A_FOLDER);
        if self.ticket.is_current() {
            write_or_tell(&file, &bytes, &self.ticket);
        }
    }

    /// Each entry as a byte that tells an image from a folder, its name, and an image's identity.
    fn unpacked_folder(
        &self,
        key: &[u8],
        times: FolderTimes,
        dirs: &[PathBuf],
        images: &[ListedName],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for field in [key, &self.formats, &times.as_bytes()] {
            put_bytes(&mut out, field);
        }
        for name in dirs.iter().filter_map(|dir| dir.file_name()) {
            out.push(0);
            put_bytes(&mut out, name.as_encoded_bytes());
        }
        for (name, identity) in images {
            out.push(1);
            put_bytes(&mut out, name.as_encoded_bytes());
            out.extend(identity.map_or(0, std::num::NonZeroU64::get).to_le_bytes());
        }
        out
    }

    /// `None` when the file is damaged, of another folder, other times or other formats, or holds a
    /// name that a listing of the folder would not.
    fn parse_folder(
        &self,
        bytes: &[u8],
        key: &[u8],
        times: FolderTimes,
    ) -> Option<(Vec<OsString>, Vec<ListedName>)> {
        let plain = unpack(bytes)?;
        let mut fields = Fields(&plain);
        let is_of_this = fields.bytes()? == key
            && fields.bytes()? == self.formats
            && fields.bytes()? == times.as_bytes();
        if !is_of_this {
            return None;
        }
        let (mut dirs, mut images) = (Vec::new(), Vec::new());
        while !fields.0.is_empty() {
            let is_image = match fields.u8()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            let name = OsString::from_vec(fields.bytes()?.to_vec());
            if !is_one_name(&name) {
                return None;
            }
            if is_image {
                let identity = std::num::NonZeroU64::new(fields.u64()?);
                is_listed(Path::new(&name), self.types).then_some(())?;
                images.push((name, identity));
            } else {
                lists_folder_named(name.as_encoded_bytes(), self.types).then_some(())?;
                dirs.push(name);
            }
        }
        Some((dirs, images))
    }
}

/// Whether a folder on a mount of this kind surely gets another time when a file in it is made,
/// renamed or removed. Others, such as a phone or a camera over FUSE, may give every folder the
/// same time for ever, and its new photos would not be seen.
fn tells_its_changes(kind: &str) -> bool {
    matches!(kind, "cifs" | "smb3" | "nfs" | "nfs4" | "fuse.sshfs")
}

/// One that leads out of the folder is refused, as the window would show and decode it.
fn is_one_name(name: &OsString) -> bool {
    let bytes = name.as_encoded_bytes();
    let mut steps = Path::new(name).components();
    matches!((steps.next(), steps.next()), (Some(Component::Normal(only)), None) if only == name)
        && !bytes.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::{SavedFolders, packed};
    use crate::model::listing::{FolderTimes, ListedName, Types};
    use crate::model::saved_list::{SaveTicket, SavesStopped};
    use crate::support::test_support::broken;
    use std::path::{Path, PathBuf};

    fn saved() -> SavedFolders {
        crate::files::base::mounts::test_mount(Path::new("/photos"), Some("cifs"));
        let ticket = SaveTicket::now(&SavesStopped::default(), &Default::default());
        SavedFolders::for_listing(Path::new("/photos"), Types::every(false), ticket, false)
    }

    #[test]
    fn survives_broken_saved_folder() {
        let (saved, times) = (saved(), FolderTimes::of_test(7));
        let (_, key) = saved.file(Path::new("/photos/sub")).unwrap();
        let dirs = [PathBuf::from("/photos/sub/deeper")];
        let bytes = saved.unpacked_folder(&key, times, &dirs, &[("a.jpg".into(), None)]);
        for broken in broken(&packed(&bytes)) {
            let _ = saved.parse_folder(&broken, &key, times);
        }
        for broken in broken(&bytes) {
            let _ = saved.parse_folder(&packed(&broken), &key, times);
        }
    }

    /// Risk: a file of the cache that is made by another program, gives the list a name
    /// outside the folder, or hides the files of a format added since.
    #[test]
    fn only_what_a_listing_of_the_folder_can_hold_is_read_back() {
        let (saved, times) = (saved(), FolderTimes::of_test(7));
        let (_, key) = saved.file(Path::new("/photos/sub")).unwrap();
        let image = |name: &str| -> Vec<ListedName> { vec![(name.into(), 9.try_into().ok())] };
        let dirs = [PathBuf::from("/photos/sub/deeper")];
        let bytes = saved.unpacked_folder(&key, times, &dirs, &image("a.jpg"));
        let back = saved.parse_folder(&packed(&bytes), &key, times).unwrap();
        assert_eq!(back, (vec!["deeper".into()], image("a.jpg")));
        for name in [
            "../a.jpg",
            "/etc/a.jpg",
            "b/a.jpg",
            "a.jpg/",
            ".a.jpg",
            "a.txt",
            "",
        ] {
            let bytes = packed(&saved.unpacked_folder(&key, times, &[], &image(name)));
            assert_eq!(saved.parse_folder(&bytes, &key, times), None, "{name}");
        }
        let (_, other) = saved.file(Path::new("/photos/other")).unwrap();
        assert_eq!(saved.parse_folder(&packed(&bytes), &other, times), None);
        let later = FolderTimes::of_test(8);
        assert_eq!(saved.parse_folder(&packed(&bytes), &key, later), None);
        let mut formats = bytes.clone();
        let at = 4 + key.len() + 4;
        formats[at] ^= 1;
        assert_eq!(saved.parse_folder(&packed(&formats), &key, times), None);
    }
}
