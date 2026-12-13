# 11. After a sudden end, photos and sidecars are kept and Glimt's own data is best effort

Status: decided by the maintainer (2026-12-13). This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a change to it is the maintainer's to decide.

## The limit

A sudden end is Glimt stopping in the middle of a job without a chance to finish it: a power cut,
a battery that runs out, a hard reset of a computer that froze, the kernel's out-of-memory killer,
a logout or shutdown that kills the programs still running, a force quit of a window that hangs,
or a crash. The tests stand for all of these with `kill -9`. A share that stops answering in the
middle of a step counts the same way.

After a sudden end, or on such a share:

- **a photo is never lost.** Each step on a photo is one rename, one move to the trash or one
  copy, so it is at its old name, at its new name (or at both, for a move to another disk), or
  in the trash;
- **a sidecar (an XMP file) is never lost**, but it may stay at its photo's old name or folder
  when its photo has moved;
- **Glimt's own data is best effort:** the stars, the marks 1–6 and the entries of collections may
  stay at a file's old name, or be lost, when the end came between the steps of a Move, a Copy, a
  Delete, a Rename or an Undo.

In ordinary use, without a sudden end and on a disk or share that answers, Glimt's own data
follows its file as before: a star or a collection entry lost or put on another file is a must
fix.

Rename Many is not limited by this record. A swap through hidden names that a sudden end cuts
short leaves a photo under a hidden name, where the user sees it as gone, so its plan and the
repair at the next start stay.

## Why

The repair of Glimt's own data after a sudden end (the job logs of a Move, a Copy and a Delete,
what the next start decides from them, and the waits on a share that stopped answering) is a large
part of `src/files/` and of its tests, and many audit findings of the releases up to 0.121 were
about it. A user meets it only when Glimt stops in the moment between two steps of a job. Geeqie
repairs nothing after such an end. The maintainer chose to keep the promise that matters to the
user, that no photo or sidecar is lost, and to let the rest be best effort.

## What follows

- An audit ranks a finding that needs a sudden end, or a share that stops answering mid-step, and
  touches only Glimt's own data or a sidecar's place, as hardening, not as must or should.
- The code that repairs Glimt's own data after a sudden end stays until a cleanup release takes it
  out. Each such removal is the maintainer's to decide and gets a line in the CHANGELOG.
