# 8. A job log on a share that stopped answering

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

When a job log that a kill left names a share that stopped answering, the start's look at it
waits for that share with the busy pointer shown, and `--remote … --wait` answers at its
client's time limit. The files that the plans of Rename Many found at that start name wait too
(since 0.125 only those; a delete's and a Rename Folder's log hold no names): a rename, move,
delete, turn saved, mark or star on one, or a copy, move, rename, save or new folder that would
take one of their names, is refused until the window has followed the plans the start decided,
and for the rest of the session for the names that a plan keeps for a later start. A
crop, Export Frames or Copy for Sharing takes such a name for one already taken. Keywords and
comments are still written, to the sidecar beside the file. Nothing is lost: the log and the
marks it holds are kept until the look gets a sure answer.
