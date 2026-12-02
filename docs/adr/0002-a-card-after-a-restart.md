# 2. A card after a restart

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

After a restart, a card whose volume cannot be read (in the Flatpak, or when its entry in
`/dev/disk/by-uuid` cannot be read) is told apart by its device alone. The number the kernel
gave it when it was put in holds only until the restart.
