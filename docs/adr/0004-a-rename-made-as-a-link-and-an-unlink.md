# 4. A rename made as a link and an unlink

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

Where a rename is made as a hard link and an unlink, as on a file system without
RENAME_NOREPLACE (NFSv3, or FAT, NTFS and exFAT through FUSE), a hard link that another program
makes at the new name between Glimt's look and its link counts as the rename done. Both names
are then one file, so nothing is lost.
