//! The mount table: which mount holds a path, its type, and whether that type is a share.

use crate::files::base::read::read_system_file;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// Where each descriptor that Glimt holds open is a link to its file (`path_through`).
pub(in crate::files) const DESCRIPTORS: &str = "/proc/self/fd";

/// The FUSE file systems that serve a network folder (`is_network`). Each name is the subtype its
/// program gives the mount: libfuse's default, the program's own name, or the one it sets itself
/// (onedriver, goofys, juicefs). blobfuse2 and go-mtpfs mount as plain "fuse" with their name as
/// the source, which `type_of` takes as the subtype.
const NETWORK_FUSE: [&str; 18] = [
    "blobfuse2",
    "go-mtpfs",
    "sshfs",
    "rclone",
    "gvfsd-fuse",
    "kio-fuse",
    "s3fs",
    "gcsfuse",
    "curlftpfs",
    "smbnetfs",
    "glusterfs",
    "ceph-fuse",
    "simple-mtpfs",
    "jmtpfs",
    "onedriver",
    "google-drive-ocamlfuse",
    "goofys",
    "juicefs",
];

/// The types of file system, as /proc/self/mountinfo or udev names them, that are known to be on a
/// disk of this computer or in its memory. Every other type counts as a share (`is_remote`).
/// fuseblk is FUSE on a block device, such as NTFS through ntfs-3g. autofs only holds the place
/// where another file system is mounted on demand, which has an entry of its own on top of it. The
/// kernel's own file systems from proc on hold no user's files, and rpc_pipefs and nfsd are NFS's
/// control files on this computer, not a share.
const LOCAL_FILE_SYSTEMS: [&str; 57] = [
    "ext2",
    "ext3",
    "ext4",
    "xfs",
    "btrfs",
    "f2fs",
    "vfat",
    "msdos",
    "exfat",
    "ntfs",
    "ntfs3",
    "fuseblk",
    "zfs",
    "bcachefs",
    "jfs",
    "reiserfs",
    "nilfs2",
    "hfs",
    "hfsplus",
    "apfs",
    "ufs",
    "tmpfs",
    "ramfs",
    "overlay",
    "squashfs",
    "erofs",
    "iso9660",
    "udf",
    "ecryptfs",
    "cramfs",
    "romfs",
    "minix",
    "hpfs",
    "affs",
    "befs",
    "autofs",
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "securityfs",
    "debugfs",
    "tracefs",
    "pstore",
    "bpf",
    "mqueue",
    "hugetlbfs",
    "configfs",
    "fusectl",
    "binfmt_misc",
    "efivarfs",
    "nsfs",
    "selinuxfs",
    "rpc_pipefs",
    "nfsd",
];

#[cfg(test)]
thread_local! {
    // By `mounts_in` on this thread.
    pub(crate) static MOUNT_TABLES_PARSED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// A line of /proc/self/mountinfo.
pub(in crate::files) struct Mount<'a> {
    id: &'a [u8],
    /// The id of the mount this one is on.
    parent: &'a [u8],
    /// As major:minor.
    dev: &'a [u8],
    /// The folder of its file system that it shows: "/" for the whole file system, and a folder in
    /// it for a bind mount of that folder.
    root: &'a [u8],
    at: PathBuf,
    /// Such as ext4, vfat or fuse.rclone.
    kind: &'a [u8],
    /// Such as /dev/sdb1, //nas/photos or a FUSE program's name.
    pub(in crate::files) source: &'a [u8],
    /// Its file system's, such as btrfs's subvol=/@data.
    options: &'a [u8],
}

/// As /proc/self/mountinfo names it: vfat, cifs, nfs4, fuse.rclone, fuse.gvfsd-fuse and so on.
/// `None` when that cannot be read. The path is taken as it is, not with its links resolved, as
/// that would wait on a share that does not answer. A disk through FUSE, such as exFAT through
/// exfat-fuse or NTFS through ntfs-3g, is only "fuseblk" there, so its type is the one udev found
/// on the disk when udev knows it (not in a container or a Flatpak without the devices).
pub(crate) fn file_system_type(path: &Path) -> Option<String> {
    let mounts = read_mount_table().ok()?;
    file_system_type_in(&mounts, path, |dev| {
        let udev = format!("/run/udev/data/b{}", String::from_utf8_lossy(dev));
        let udev = read_system_file(Path::new(&udev)).ok()?;
        file_system_type_in_udev(std::str::from_utf8(&udev).ok()?)
    })
}

/// As `file_system_type`, but a disk through FUSE as "fuseblk", not as the type udev found on the
/// disk. That is the type of the driver that serves the mount, which decides what its sync does
/// (`is_put_on_disk_by_one_sync`).
pub(crate) fn mounted_type(path: &Path) -> Option<String> {
    let mounts = read_mount_table().ok()?;
    mounted_type_in(&mounts, path)
}

/// The place of the mount that holds `path`, which the work on one share has in common. gvfs serves
/// every share through one mount, with a folder for each share in it, so a path there is in the
/// folder of its share. `None` when the mount table cannot be read. The path is taken as it is, as
/// in `file_system_type`.
pub(crate) fn mount_point_of(path: &Path) -> Option<PathBuf> {
    let mounts = read_mount_table().ok()?;
    mount_point_in(&mounts, path)
}

/// As `mount_point_of`.
fn mount_point_in(mountinfo: &[u8], path: &Path) -> Option<PathBuf> {
    let mounts = mounts_in(mountinfo);
    let mount = mount_holding(&mounts, path)?;
    let share = (mount.kind == b"fuse.gvfsd-fuse")
        .then(|| path.strip_prefix(&mount.at).ok()?.components().next())
        .flatten();
    Some(share.map_or_else(|| mount.at.clone(), |share| mount.at.join(share)))
}

/// Where `path` is in its file system: the folder that the mount holding it shows, with the rest of
/// the path below the mount point. A bind mount of /srv/photos at ~/photos gives /srv/photos/2024
/// for ~/photos/2024, and the empty folder ~/photos under it, while the bind is not mounted, gives
/// /home/u/photos. A whole file system gives the path from its top, whether the host or a Flatpak
/// shows it. `None` when the mount table cannot be read or does not tell. The path is taken as it
/// is, as in `file_system_type`.
pub(crate) fn path_in_file_system(path: &Path) -> Option<PathBuf> {
    let mounts = read_mount_table().ok()?;
    path_in_file_system_in(&mounts, path)
}

/// As `path_in_file_system`.
fn path_in_file_system_in(mountinfo: &[u8], path: &Path) -> Option<PathBuf> {
    let mounts = mounts_in(mountinfo);
    let mount = mount_holding(&mounts, path)?;
    let below = path.strip_prefix(&mount.at).ok()?;
    let root = unescape_mount(mount.root);
    Some(match below.as_os_str().is_empty() {
        true => root,
        false => root.join(below),
    })
}

/// As `mounted_type`.
pub(in crate::files) fn mounted_type_in(mountinfo: &[u8], path: &Path) -> Option<String> {
    file_system_type_in(mountinfo, path, |_| None)
}

/// From `udev`, a device's file in /run/udev/data, as blkid found it on the disk. `None` when blkid
/// found none.
fn file_system_type_in_udev(udev: &str) -> Option<String> {
    let kind = (udev.lines().filter_map(|l| l.split_once('=')))
        .find_map(|(key, value)| (key == "E:ID_FS_TYPE").then_some(value))?;
    (!kind.is_empty()).then(|| kind.to_owned())
}

/// For the user, of `kind` (from `file_system_type`). A FUSE mount without a subtype is named by
/// its source (`type_of`), which can be a URL or a path with a user's name in it, so such a name is
/// shown as plain "fuse". A program's name, the subtype or source of the other FUSE mounts, has
/// only letters, digits and `-_.+`.
pub(crate) fn shown_type(kind: &str) -> crate::support::format::ShownText {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
    match kind.strip_prefix("fuse.") {
        Some(source) if !source.chars().all(is_name) => {
            crate::support::format::ShownText::untranslated("fuse")
        }
        _ => crate::support::format::escaped_name(kind),
    }
}

/// A mount of type `kind` (from `file_system_type`) may be on another computer or in a cloud. Every
/// type that is not known to be local (`LOCAL_FILE_SYSTEMS`) counts, so ceph, afs, virtiofs, vboxsf
/// and a type that Glimt does not know yet are judged as shares (#322). A fuseblk mount (NTFS or
/// exFAT on a local disk) is not a share. Every other FUSE mount counts, also a local one such as
/// gocryptfs, so the delete dialog does not call the folder a network folder.
pub(crate) fn is_remote(kind: &str) -> bool {
    !LOCAL_FILE_SYSTEMS.contains(&kind)
}

/// Each look at a file is a round trip to another computer or a cloud: a type other than FUSE that
/// `is_remote` counts (SMB, NFS, 9p, ceph, virtiofs …), or one of the FUSE file systems named in
/// `NETWORK_FUSE`, or a FUSE mount without a subtype whose source is another computer
/// (`names_another_computer`). A local FUSE mount, such as a KDE Vault (gocryptfs, cryfs), a
/// mergerfs pool, bindfs or the Flatpak's document portal, is not, although `is_remote` counts it.
/// The FUSE file systems are named one by one, because a network one left out only has its sizes
/// summed, while a local one taken for a network one would lose them and be called a network
/// folder.
pub(crate) fn is_network(kind: &str) -> bool {
    (kind.strip_prefix("fuse.")).map_or(is_remote(kind) && kind != "fuse", |name| {
        NETWORK_FUSE.contains(&name) || names_another_computer(name)
    })
}

/// For the source of a FUSE mount without a subtype: a URL ("https://host/dav", as davfs2 gives) or
/// a host's folder ("me@host:/photos"). A local source, a path ("/mnt/a:/mnt/b") or a name, does
/// not.
fn names_another_computer(source: &str) -> bool {
    let host = source.split_once(':').map(|(host, _)| host);
    source.contains("://") || host.is_some_and(|host| !host.is_empty() && !host.contains('/'))
}

/// Of the mounts whose mount points are in the folders below `dir`, a disk through FUSE as
/// "fuseblk". None when the mount table cannot be read. The path is taken as it is, as in
/// `file_system_type`.
pub(crate) fn mounted_types_below(dir: &Path) -> Vec<String> {
    let mountinfo = read_mount_table().unwrap_or_default();
    mounted_types_below_in(&mountinfo, dir)
}

/// As `mounted_types_below`.
fn mounted_types_below_in(mountinfo: &[u8], dir: &Path) -> Vec<String> {
    (mounts_in(mountinfo).iter())
        .filter(|m| m.at != dir && m.at.starts_with(dir))
        .map(type_of)
        .collect()
}

/// Each as its mount point and what it shows there: its type, its source and the folder of its file
/// system. A mount made again, as an automount is after it was let go, is the same one. None when
/// the table cannot be read.
pub(crate) fn mounts_below(dir: &Path) -> HashSet<(PathBuf, OsString)> {
    let mountinfo = read_mount_table().unwrap_or_default();
    (mounts_in(&mountinfo).into_iter())
        .filter(|m| m.at != dir && m.at.starts_with(dir))
        .map(|m| {
            (
                m.at,
                OsString::from_vec([m.kind, m.source, m.root].join(&b' ')),
            )
        })
        .collect()
}

/// Of the mount in `mountinfo`, the bytes of /proc/self/mountinfo, that holds `path`. It goes down
/// from the top mount through the mounts on each one, as the kernel walks a path. Of the mounts on
/// one mount that start the path, the one with the shortest mount point hides the others, because a
/// longer one could only have been put there before it. Of two at the same place, the later one is
/// on top. The text is read as bytes, because a mount point may have a name that is not UTF-8.
/// `device_type` gives the type of a fuseblk mount's disk from its device's numbers.
pub(in crate::files) fn file_system_type_in(
    mountinfo: &[u8],
    path: &Path,
    device_type: impl Fn(&[u8]) -> Option<String>,
) -> Option<String> {
    file_system_type_among(&mounts_in(mountinfo), path, device_type)
}

/// /proc/self/mountinfo, the system's own file of each mount's place, type and source. It is the
/// one read of that file, and the check of the reads on a share
/// (`source_rules::background_reads_on_a_share_go_through_the_gate`) knows it by its name for no
/// read of the user's files.
pub(in crate::files) fn read_mount_table() -> std::io::Result<Vec<u8>> {
    read_system_file(Path::new("/proc/self/mountinfo"))
}

/// From each line of /proc/self/mountinfo that is whole.
pub(in crate::files) fn mounts_in(mountinfo: &[u8]) -> Vec<Mount<'_>> {
    #[cfg(test)]
    MOUNT_TABLES_PARSED.set(MOUNT_TABLES_PARSED.get() + 1);
    (mountinfo.split(|&b| b == b'\n'))
        .filter_map(mount_line)
        .collect()
}

/// As `file_system_type_in`, for a caller that looks up many paths in one table parsed once.
pub(in crate::files) fn file_system_type_among(
    mounts: &[Mount],
    path: &Path,
    device_type: impl Fn(&[u8]) -> Option<String>,
) -> Option<String> {
    let found = mount_holding(mounts, path)?;
    (found.kind == b"fuseblk")
        .then(|| device_type(found.dev))
        .flatten()
        .or_else(|| Some(type_of(found)))
}

/// As Glimt names it: the type that /proc/self/mountinfo gives, and for a FUSE mount without a
/// subtype, plain "fuse", "fuse." with the mount's source. Such a program gives its own name as the
/// source (blobfuse2, go-mtpfs) or what it serves (davfs2's URL), so that `is_network` can tell a
/// network one from a local one (#257). Any other source, also one plain word, is left out, as it
/// can be a user's name or a folder of theirs, and the type is then plain "fuse" (#320).
fn type_of(mount: &Mount) -> String {
    let source = String::from_utf8_lossy(mount.source);
    let tells = NETWORK_FUSE.contains(&&*source) || names_another_computer(&source);
    match mount.kind == b"fuse" && tells {
        true => format!("fuse.{source}"),
        false => String::from_utf8_lossy(mount.kind).into_owned(),
    }
}

/// As `file_system_type_in` finds it. A path through a descriptor (`path_through`) is looked up by
/// the opened folder's own path. `None` when no mount holds it, when a chroot leaves it unknown, or
/// when the descriptor's link cannot be read.
pub(in crate::files) fn mount_holding<'a>(
    mounts: &'a [Mount<'a>],
    path: &Path,
) -> Option<&'a Mount<'a>> {
    // A path through a descriptor is on the opened folder's mount, not on /proc.
    let path = &*named_without_descriptor(path)?;
    let ids: std::collections::HashSet<&[u8]> = mounts.iter().map(|m| m.id).collect();
    // The top mounts are those whose parent is not in the table, or which are their own parent.
    let on = |m: &Mount, under: Option<&[u8]>| match under {
        Some(id) => m.parent == id && m.id != id,
        None => !ids.contains(m.parent) || m.parent == m.id,
    };
    let (mut under, mut found) = (None, None);
    // Each step goes one mount further down, so a table that loops ends too.
    for _ in 0..mounts.len() {
        // Backwards, so that of two at the same place the later one is the first found.
        let mut here = (mounts.iter().rev()).filter(|m| on(m, under) && path.starts_with(&m.at));
        let Some(next) = here.clone().min_by_key(|m| m.at.as_os_str().len()) else {
            break;
        };
        // A chroot shows several top mounts when they are on mounts outside it. Which of them a
        // path reaches depends on whether each was mounted before the chroot was made, which the
        // table does not tell, so the type is not known.
        if under.is_none() && here.any(|m| m.at != next.at) {
            return None;
        }
        under = Some(next.id);
        found = Some(next);
    }
    found
}

/// The host's gio puts a trash at the top of the mount that holds `path` too: a whole file system,
/// a whole btrfs subvolume, or a folder that the host mounted on a folder of another disk. gio
/// walks up from a file while the folder above is on the same device, so it stops at such a mount's
/// top. False for a mount of a folder that the Flatpak made of a host's folder at its own path, and
/// also when the mount table cannot be read or does not tell. The path is taken as it is, as in
/// `file_system_type`.
pub(crate) fn is_mounted_whole(path: &Path) -> bool {
    let mounts = read_mount_table().unwrap_or_default();
    is_mounted_whole_in(&mounts, path)
}

/// As `is_mounted_whole`. A mount of a folder is told by the mount that holds the folder above its
/// mount point. The Flatpak's own mounts are on the top mount of its sandbox, a tmpfs the host does
/// not have, so the host's folder above is not seen, and the mount is refused. A mount on a mount
/// seen is the host's, carried into the sandbox, as is one on the Flatpak's mount of a host's
/// folder: gio stops at its top when the folder above is on another device, and walks on past it
/// when it is on the same one. The name of the place tells nothing (#161, #162).
fn is_mounted_whole_in(mountinfo: &[u8], path: &Path) -> bool {
    let mounts = mounts_in(mountinfo);
    let Some(mount) = mount_holding(&mounts, path) else {
        return false;
    };
    let root = unescape_mount(mount.root);
    // The root of a btrfs mount starts with its subvolume, which the host mounted whole.
    let subvol = (mount.kind == b"btrfs")
        .then(|| (mount.options.split(|&b| b == b',')).find_map(|o| o.strip_prefix(b"subvol=")))
        .flatten()
        .map(unescape_mount);
    let folder = (subvol.as_deref()).and_then(|subvol| root.strip_prefix(subvol).ok());
    if folder.unwrap_or(&root).file_name().is_none() {
        return true;
    }
    let ids: std::collections::HashSet<&[u8]> = mounts.iter().map(|m| m.id).collect();
    let above = (mount.at.parent()).and_then(|above| mount_holding(&mounts, above));
    above.is_some_and(|above| {
        let is_top = !ids.contains(above.parent) || above.parent == above.id;
        !is_top && above.dev != mount.dev
    })
}

/// `None` for a line that is not whole. The fields are the mount's id, its parent's id, the device,
/// the folder of the file system that is mounted, the mount point and the mount's options. Optional
/// fields follow, ended by a lone "-", and then the type, the source and the file system's options.
fn mount_line(line: &[u8]) -> Option<Mount<'_>> {
    let mut fields = line.split(|&b| b == b' ');
    let (id, parent, dev) = (fields.next()?, fields.next()?, fields.next()?);
    let (root, at) = (fields.next()?, unescape_mount(fields.next()?));
    let mut after = fields.skip_while(|f| *f != b"-").skip(1);
    let kind = after.next()?;
    let (source, options) = (
        after.next().unwrap_or_default(),
        after.next().unwrap_or_default(),
    );
    Some(Mount {
        id,
        parent,
        dev,
        root,
        at,
        kind,
        source,
        options,
    })
}

/// The kernel writes a space, a tab, a line break and a backslash in a mount point as a backslash
/// and three octal digits.
fn unescape_mount(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        match bytes.get(i..i + 4) {
            Some([b'\\', digits @ ..]) if digits.iter().all(|d| (b'0'..=b'7').contains(d)) => {
                out.push(
                    digits
                        .iter()
                        .fold(0u8, |n, d| n.wrapping_mul(8) + (d - b'0')),
                );
                i += 4;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

/// By the name that the user and the mount table know `path` by. A path that `path_through` made,
/// `/proc/self/fd/N/…`, gets the opened folder's own path in place of the descriptor's link, and
/// any other path is given back as it is. The link is read from /proc, which reads no disk. `None`
/// when the descriptor's link cannot be read.
pub(in crate::files) fn named_without_descriptor(
    path: &Path,
) -> Option<std::borrow::Cow<'_, Path>> {
    let Ok(rest) = path.strip_prefix(DESCRIPTORS) else {
        return Some(std::borrow::Cow::Borrowed(path));
    };
    let mut parts = rest.components();
    let descriptor = parts.next()?;
    let folder = std::fs::read_link(Path::new(DESCRIPTORS).join(descriptor)).ok()?;
    Some(std::borrow::Cow::Owned(folder.join(parts.as_path())))
}

#[cfg(test)]
mod tests {
    use crate::support::test_support::broken;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    /// The system's list of mounts and udev's file of a disk, damaged in any way, are read without
    /// a panic. A mount point's name is the user's, or comes with a stick.
    #[test]
    fn survives_broken_mountinfo() {
        let seed = b"36 35 98:0 / /media/a\\040b rw,noatime master:1 - fuseblk /dev/sdb1 rw\n\
            22 1 0:21 / / rw - ext4 /dev/root rw\n";
        for bytes in broken(seed) {
            let path = Path::new("/media/a b/x.jpg");
            super::file_system_type_in(&bytes, path, |_| Some("exfat".into()));
            super::is_mounted_whole_in(&bytes, path);
            super::mount_point_in(&bytes, path);
        }
        for bytes in broken(b"S:disk/by-uuid/1\nE:ID_FS_TYPE=exfat\n") {
            super::file_system_type_in_udev(&String::from_utf8_lossy(&bytes));
        }
    }

    /// Risk: a notice shows a FUSE mount's source, with the user's name in it (#312).
    #[test]
    fn a_fuse_mounts_source_is_not_shown() {
        for (kind, shown) in [
            ("fuse.rclone", "fuse.rclone"),
            ("fuse.blobfuse2", "fuse.blobfuse2"),
            ("fuse.https://me@dav.example/photos", "fuse"),
            ("fuse.me@host:/photos", "fuse"),
            ("fuse./home/me/a:/home/me/b", "fuse"),
            ("nfs4", "nfs4"),
        ] {
            assert_eq!(super::shown_type(kind), shown, "{kind}");
        }
    }

    /// A Flatpak with --filesystem=host shows a folder of the host's own file system (/srv) by a
    /// bind mount of that folder alone, over a tmpfs of its own. Risk: the trash by hand puts a
    /// `.Trash-UID` at its top, where the host's file managers never look (#108). A disk mounted on
    /// its own (a stick) is whole.
    #[test]
    fn tells_a_bind_mount_of_a_folder_from_a_whole_file_system() {
        let mounts = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:1 /srv /srv rw - ext4 /dev/sda1 rw\n\
            3 1 8:1 /run/media /run/media rw - ext4 /dev/sda1 rw\n\
            4 3 8:17 / /run/media/me/STICK rw - vfat /dev/sdb1 rw\n\
            5 1 8:33 /a\\040b /mnt/a\\040b rw - ext4 /dev/sdc1 rw\n";
        let whole = |p: &str| super::is_mounted_whole_in(mounts, Path::new(p));
        assert!(!whole("/srv"));
        assert!(!whole("/srv/photos/a.jpg"));
        assert!(whole("/run/media/me/STICK"));
        assert!(!whole("/run/media/me"));
        assert!(!whole("/mnt/a b"));
        assert!(whole("/tmp"));
        assert!(!super::is_mounted_whole_in(b"", Path::new("/")));
    }

    /// The host's gio puts a trash at the top of its own mount too, though its root is not "/": a
    /// btrfs subvolume, also one named as its mount point, and a folder the host mounts at a place
    /// of another name. A Flatpak's bind of a folder is told through --filesystem=host, =home and
    /// =/some/dir, on ext4, btrfs, overlay and vfat.
    #[test]
    fn tells_a_hosts_own_mount_from_a_flatpaks_bind_of_a_folder() {
        let whole = |mounts: &[u8], p: &str| super::is_mounted_whole_in(mounts, Path::new(p));
        // --filesystem=host on Fedora's btrfs, with a second disk of a subvolume of its own.
        let host = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 0:40 /root/srv /srv rw - btrfs /dev/sda3 rw,seclabel,subvolid=256,subvol=/root\n\
            3 1 0:40 /root/mnt /mnt rw - btrfs /dev/sda3 rw,seclabel,subvolid=256,subvol=/root\n\
            4 3 0:41 /@data /mnt/data rw - btrfs /dev/sdd1 rw,subvolid=257,subvol=/@data\n\
            5 1 0:42 /home /home rw - btrfs /dev/sda3 rw,seclabel,subvolid=258,subvol=/home\n\
            6 3 8:49 /photos /mnt/pictures rw - ext4 /dev/sdd2 rw\n\
            7 1 0:43 /opt /opt rw - overlay overlay rw,lowerdir=/l,upperdir=/u,workdir=/w\n\
            8 3 0:44 / /mnt/ov rw - overlay overlay rw,lowerdir=/l,upperdir=/u,workdir=/w\n";
        assert!(!whole(host, "/srv"));
        assert!(!whole(host, "/mnt"));
        assert!(whole(host, "/mnt/data"));
        assert!(whole(host, "/home"));
        assert!(whole(host, "/mnt/pictures"));
        assert!(!whole(host, "/opt"));
        assert!(whole(host, "/mnt/ov"));
        // --filesystem=home with /home a disk of its own, and --filesystem=/some/dir in a folder of
        // a subvolume, of a stick and of a host's bind mount of a folder.
        let dirs = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:2 /u /home/u rw - ext4 /dev/sda2 rw\n\
            3 1 0:41 /@data/photos /mnt/data/photos rw - btrfs /dev/sdd1 rw,subvol=/@data\n\
            4 1 8:17 /DCIM /run/media/u/STICK/DCIM rw - vfat /dev/sdb1 rw\n\
            5 1 8:49 /photos/2024 /mnt/pictures/2024 rw - ext4 /dev/sdd2 rw\n";
        for top in ["/home/u", "/mnt/data/photos", "/run/media/u/STICK/DCIM"] {
            assert!(!whole(dirs, top), "{top}");
        }
        assert!(!whole(dirs, "/mnt/pictures/2024"));
        assert!(super::is_remote("fuse.portal"));
    }

    /// By the mount that holds it: a bind mount's folder below the folder it shows, and the empty
    /// mount point under it, while the bind is not mounted, at its own path on the disk above
    /// (#270). Risk: a folder behind a bind mount is placed wrongly, and its job log is judged
    /// done.
    #[test]
    fn places_a_folder_in_its_file_system() {
        let mounted = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 8:1 /srv/photos /home/u/photos rw - ext4 /dev/sda1 rw\n\
            3 1 8:17 / /run/media/u/STICK rw - vfat /dev/sdb1 rw\n";
        let place = |mounts: &[u8], p: &str| super::path_in_file_system_in(mounts, Path::new(p));
        let path = |p: &str| Some(PathBuf::from(p));
        assert_eq!(
            place(mounted, "/home/u/photos/2024"),
            path("/srv/photos/2024")
        );
        assert_eq!(place(mounted, "/home/u/photos"), path("/srv/photos"));
        assert_eq!(place(mounted, "/run/media/u/STICK/DCIM"), path("/DCIM"));
        assert_eq!(place(mounted, "/run/media/u/STICK"), path("/"));
        let not_mounted = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n";
        assert_eq!(place(not_mounted, "/home/u/photos"), path("/home/u/photos"));
        assert_eq!(place(b"", "/home/u/photos"), None);
        // The real table places its own top.
        assert!(super::path_in_file_system(Path::new("/")).is_some());
    }

    /// A trash goes at its top where it is on another device than the folder above, as gio stops
    /// there, also at a place of the same name (#161). One on the same device as the folder above,
    /// where gio walks on, and one on the sandbox's own top, whose folder above on the host is not
    /// seen, get none, also at a place of another name (#162). Risk: the Flatpak trashes into a
    /// folder that gio does not take for the mount's trash.
    #[test]
    fn tells_a_hosts_mount_of_a_folder_by_the_folder_above_it() {
        let whole = |mounts: &[u8], p: &str| super::is_mounted_whole_in(mounts, Path::new(p));
        let mounts = b"1 0 0:30 / / rw - tmpfs tmpfs rw\n\
            2 1 8:2 /u /home/u rw - ext4 /dev/sda2 rw\n\
            3 2 8:1 /photos /home/u/photos rw - ext4 /dev/sda1 rw\n\
            4 2 8:2 /u/old /home/u/older rw - ext4 /dev/sda2 rw\n\
            5 1 8:1 /srv/photos /pictures rw - ext4 /dev/sda1 rw\n";
        assert!(whole(mounts, "/home/u/photos/2024"));
        assert!(!whole(mounts, "/home/u/older"));
        assert!(!whole(mounts, "/pictures"));
        assert!(!whole(mounts, "/home/u"));
    }

    /// As the kernel goes down through the mounts: the later one where two are at the same place,
    /// and a mount added later at /mnt that hides one at /mnt/card added before it. A mount point
    /// with a space in it is read as the kernel writes it, and one whose name is not UTF-8 is found
    /// too. A mount point that only starts with the same letters does not hold the path.
    #[test]
    fn finds_the_mount_that_holds_a_path() {
        use std::os::unix::ffi::OsStrExt;
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 8:33 / /media/me/K\xf8RT rw shared:5 - vfat /dev/sdc1 rw\n\
            3 1 0:50 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n\
            4 1 8:17 / /media/me/CARD\\040ONE rw - vfat /dev/sdb1 rw\n\
            5 1 0:51 / /mnt/cloud rw - fuse.rclone remote: rw\n\
            6 5 0:52 / /mnt/cloud rw - cifs //nas/photos rw\n\
            7 1 8:49 / /mnt/old/card rw - vfat /dev/sdd1 rw\n\
            8 1 0:53 / /mnt/old rw - tmpfs tmpfs rw\n\
            9 8 8:65 / /mnt/old/new rw - exfat /dev/sde1 rw\n\
            10 11 8:81 / /srv/card rw - vfat /dev/sdf1 rw\n\
            11 1 0:54 / /srv rw - tmpfs tmpfs rw\n\
            12 1 8:97 / /media/me/EXFAT rw - fuseblk /dev/sdg1 rw,user_id=0\n\
            13 1 8:113 / /media/me/NTFS rw - fuseblk /dev/sdh1 rw,user_id=0\n\
            broken\n";
        let udev = |dev: &[u8]| (dev == b"8:97").then(|| "exfat".to_owned());
        let kind = |p: &str| super::file_system_type_in(mounts, Path::new(p), udev);
        assert_eq!(kind("/home/me/a.jpg").as_deref(), Some("ext4"));
        let gvfs = "/run/user/1000/gvfs/sftp:host=nas/a.jpg";
        assert_eq!(kind(gvfs).as_deref(), Some("fuse.gvfsd-fuse"));
        // A phone (mtp://) or a camera (gphoto2://) opened through gvfs is on its FUSE mount too,
        // so it counts as a network folder, and no trash is offered there.
        for device in ["mtp:host=SAMSUNG_123/Phone/DCIM", "gphoto2:host=Canon/DCIM"] {
            let found = kind(&format!("/run/user/1000/gvfs/{device}/a.jpg")).unwrap();
            assert!(
                super::is_network(&found) && super::is_remote(&found),
                "{device}"
            );
        }
        assert_eq!(kind("/media/me/CARD ONE/DCIM").as_deref(), Some("vfat"));
        assert_eq!(kind("/media/me/CARD").as_deref(), Some("ext4"));
        assert_eq!(kind("/mnt/cloud/a.jpg").as_deref(), Some("cifs"));
        assert_eq!(kind("/mnt/cloudy").as_deref(), Some("ext4"));
        assert_eq!(kind("/mnt/old/card/a.jpg").as_deref(), Some("tmpfs"));
        assert_eq!(kind("/mnt/old/new/a.jpg").as_deref(), Some("exfat"));
        // A mount moved onto another keeps its place in the table, before the one it is on.
        assert_eq!(kind("/srv/card/a.jpg").as_deref(), Some("vfat"));
        // exFAT through FUSE is known by the type udev found on its disk, when udev knows it.
        assert_eq!(kind("/media/me/EXFAT/a.jpg").as_deref(), Some("exfat"));
        assert_eq!(kind("/media/me/NTFS/a.jpg").as_deref(), Some("fuseblk"));
        let udev_file = "S:disk/by-uuid/1234-ABCD\nE:ID_FS_USAGE=filesystem\nE:ID_FS_TYPE=exfat\n";
        assert_eq!(
            super::file_system_type_in_udev(udev_file).as_deref(),
            Some("exfat")
        );
        assert_eq!(super::file_system_type_in_udev("E:ID_FS_TYPE=\n"), None);
        let latin1 = Path::new(OsStr::from_bytes(b"/media/me/K\xf8RT/a.jpg"));
        assert_eq!(
            super::file_system_type_in(mounts, latin1, udev).as_deref(),
            Some("vfat")
        );
        assert!(super::is_remote("fuse.rclone") && super::is_remote("cifs"));
        assert!(!super::is_remote("fuseblk") && !super::is_remote("vfat"));
        // A type not known to be local counts as a share, also one Glimt has no name for (#322).
        assert!(super::is_remote("virtiofs") && super::is_remote("vboxsf"));
        assert!(!super::is_remote("ext4") && !super::is_remote("exfat"));
        // An automount's place and the kernel's own file systems are on this computer.
        assert!(!super::is_remote("autofs") && !super::is_remote("proc"));
    }

    /// One that names another computer (davfs2's URL, a host's folder) or a network program
    /// (blobfuse2, go-mtpfs) is a network folder, and a local one is not, though both count as
    /// remote, so that no trash is offered there (#257).
    #[test]
    fn a_plain_fuse_mount_is_told_by_its_source() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:60 / /mnt/dav rw - fuse https://dav.example.com/remote.php rw,user_id=0\n\
            3 1 0:61 / /mnt/blob rw - fuse blobfuse2 rw\n\
            4 1 0:62 / /mnt/phone rw - fuse go-mtpfs rw\n\
            5 1 0:63 / /mnt/nas rw - fuse me@nas:/photos rw\n\
            6 1 0:64 / /mnt/pool rw - fuse /mnt/a:/mnt/b rw\n\
            7 1 0:65 / /mnt/vault rw - fuse vault rw\n\
            8 1 0:66 / /mnt/disk rw - autofs systemd-1 rw\n";
        let kind = |p: &str| {
            let path = Path::new(p);
            super::file_system_type_in(mounts, path, |_| None).unwrap()
        };
        for network in [
            "/mnt/dav/a.jpg",
            "/mnt/blob",
            "/mnt/phone",
            "/mnt/nas/a.jpg",
        ] {
            let found = kind(network);
            assert!(super::is_network(&found), "{network}: {found}");
            assert!(super::is_remote(&found), "{network}: {found}");
        }
        for local in ["/mnt/pool/a.jpg", "/mnt/vault"] {
            let found = kind(local);
            assert!(!super::is_network(&found), "{local}: {found}");
            assert!(super::is_remote(&found), "{local}: {found}");
        }
        // A source of one plain word may be a user's name, and is not shown (#320).
        assert_eq!(super::shown_type(&kind("/mnt/vault")), "fuse");
        let below = super::mounted_types_below_in(mounts, Path::new("/mnt"));
        assert_eq!(below.iter().filter(|k| super::is_network(k)).count(), 4);
        assert!(super::is_remote("fuse") && !super::is_network("fuse"));
    }

    /// The top mounts are those whose parents are outside the chroot. One that alone starts a path
    /// holds it. Where several at different places start it, the one the path reaches is not known,
    /// and neither is a path that no top mount starts.
    #[test]
    fn a_chroot_with_several_top_mounts_answers_only_what_it_knows() {
        let mounts = b"30 20 0:60 / / rw - tmpfs tmpfs rw\n\
            31 20 0:5 / /proc rw - proc proc rw\n\
            32 30 8:17 / /card rw - vfat /dev/sdb1 rw\n";
        let none = |_: &[u8]| None;
        let kind = |m: &[u8], p: &str| super::file_system_type_in(m, Path::new(p), none);
        assert_eq!(kind(mounts, "/proc/1/status"), None);
        assert_eq!(kind(mounts, "/card/a.jpg").as_deref(), Some("vfat"));
        assert_eq!(kind(mounts, "/home/a.jpg").as_deref(), Some("tmpfs"));
        let no_root = b"31 20 0:5 / /proc rw - proc proc rw\n\
            33 20 0:6 / /dev rw - devtmpfs udev rw\n";
        assert_eq!(kind(no_root, "/proc/1").as_deref(), Some("proc"));
        assert_eq!(kind(no_root, "/home/a.jpg"), None);
    }

    /// Those whose mount points are inside it, not the folder's own mount, nor one beside it whose
    /// name only starts with the same letters.
    #[test]
    fn finds_the_mounts_below_a_folder() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:50 / /home/u/Pictures/nas rw - cifs //nas/p rw\n\
            3 1 0:51 / /home/u/Pictures rw - ext4 /dev/sdb1 rw\n\
            4 1 0:52 / /home/u/Pictures2 rw - fuse.sshfs h: rw\n";
        let below = |dir: &str| super::mounted_types_below_in(mounts, Path::new(dir));
        assert_eq!(below("/home/u/Pictures"), ["cifs"]);
        assert_eq!(below("/home/u/Pictures/nas"), Vec::<String>::new());
        assert_eq!(below("/home"), ["cifs", "ext4", "fuse.sshfs"]);
    }

    /// On gvfs, which serves every share through one mount, it is the folder of the path's share,
    /// so that each share has a turn of its own.
    #[test]
    fn finds_the_mount_point_of_a_path() {
        let mounts = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
            2 1 0:50 / /home/u/Pictures/nas rw - cifs //nas/p rw\n\
            3 1 0:51 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n";
        let at = |path: &str| super::mount_point_in(mounts, Path::new(path));
        assert_eq!(at("/home/u/Pictures/a.jpg"), Some("/".into()));
        let nas = Some("/home/u/Pictures/nas".into());
        assert_eq!(at("/home/u/Pictures/nas/b/a.jpg"), nas);
        assert_eq!(
            at("/run/user/1000/gvfs/smb-share:server=n,share=p/a.jpg"),
            Some("/run/user/1000/gvfs/smb-share:server=n,share=p".into())
        );
        assert_eq!(
            at("/run/user/1000/gvfs"),
            Some("/run/user/1000/gvfs".into())
        );
    }
}
