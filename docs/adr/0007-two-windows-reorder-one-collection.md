# 7. Two windows reorder one collection

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

When two windows change one collection's order within the moment before the other's watcher
has listed it, the later Move or Sort puts every entry it lists in its own order. No entry is
lost: `collections::reorder` keeps every entry the file holds and changes only their order.
