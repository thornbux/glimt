# 6. A kill before Rename Many's plan goes

Status: decided by the maintainer. This is a limit of the kind that
[RELEASING.md](../RELEASING.md), *Limits that are decided, not chased*, describes: an
audit does not report a case it covers, and a new limit or a change to this one is the
maintainer's to decide.

## The limit

When Glimt is killed between the end of a Rename Many's renames and the removal of its plan,
which waits until the window has followed them, the next start gives each photo again the
marks and stars it had at its old name when the job began, or when a start's Finish of it
began, or when the user left the names as they are, and then follows them. A mark changed at a
photo's old name while its Rename Many, or that Finish, ran is lost then. Until the plan goes,
its files refuse every change, mark and star.

The plan of a Rename Many whose old names were put back, by the job after a failure or a Stop,
or by a start, stays too, with a `left 0` record, until the window has taken back to each
photo the mark set at its new name while the job ran. A start after a kill before then takes
them back again, but only from the new names that held no mark when the job began, as the
first follow left those without one. A new name that held a stale mark then, left behind by a
file gone from that name, is left out, as its mark now cannot be told from one set while the
job ran. So a clear of such a stale mark, made in another window during the job at a name
with no file, does not reach the photo when Glimt is killed before the window's follow.
