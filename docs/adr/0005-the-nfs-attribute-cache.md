# 5. The NFS attribute cache

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

On NFS, the attribute cache can make Glimt refuse once to write a sidecar or collection that
nobody changed, as changed after its read. The next edit takes a new look and goes through.
