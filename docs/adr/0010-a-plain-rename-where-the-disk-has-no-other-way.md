# 10. A plain rename where the disk has no other way

Status: decided by the maintainer (2026-12-10). This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

Glimt renames in the one way that a probe with hidden names of its own (`.glimt-probe-*`)
found the disk to allow, once per mount and run, a failed probe again a minute later
(`file_io::rename_never_over`). Facts that rest on an EIO are kept only once a second probe
finds them again. The probe writes one byte into its first file, as rclone uploads a file never
written to only after its close, which can come after the probe's removal. On a full disk that
write fails, and so does the probe: on a full MTP device or an rclone remote over its quota,
renames and moves then fail and are told, where 0.118 renamed plainly. Where the disk has
neither RENAME_NOREPLACE nor hard links
(rclone, s3fs, MTP), and for a folder where
only a link can be made (sshfs, NFSv3), a rename is a plain rename after a look that found
nothing at the new name. A file that another program puts at the new name in the moment
between that look and the rename is written over. The same holds for every disk when a file of
the user's is written again (`file_io::replace`, `replace_name_with`): a version that another
program saves at the name in the moment between the look that the file is still the one read
and the rename of the new version is written over.

A copy and an unlink in place of the plain rename was tried in 0.112 and taken out after two
must findings in a row (#326): it refused renames where a link's error was taken for another
user's file, and on a disk that ignores case its unlink of the "old" name removed the photo.
The plain rename is one step on the server, so the file is never lost on Glimt's side.

A rename to another spelling of the same name on a disk that the probe found to ignore case goes
through a hidden name, in two renames, each to a free name in the way the disk allows: never a
plain rename onto the name itself, which FAT and rclone answer as done and keep the old
spelling, and never a link and an unlink. Rename and Rename Many note the hidden name in their
plan, and Rename Folder in its log (a `via` record), so a start after a kill between the two
renames finishes or undoes them.
