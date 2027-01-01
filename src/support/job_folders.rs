//! The folders that one job's sidecar locks have looked up, kept until the job ends.

use crate::support::threads::OneJob;
use std::path::PathBuf;

thread_local! {
    /// The folders whose sidecars this thread's job locked one at a time (`xmp::lock_sidecar`),
    /// each with who it was when it was looked at (`disk_identity`) and who it is for its sidecars'
    /// locks (`folder_id`), while the job holds `FoldersOfOneJob`. A folder that is still who it
    /// was is not looked at again within the job, so stars set on 500,000 files of one folder read
    /// the mount table once. `None` outside a job, where each lock looks its folder up.
    static FOLDERS_OF_THE_JOB: std::cell::RefCell<Option<FoldersLocked>> =
        const { std::cell::RefCell::new(None) };
}

/// As `files::base::identity` tells it, which this module lies below.
type DiskIdentity = Result<(u64, u64), PathBuf>;

/// Of `FOLDERS_OF_THE_JOB`, each with who it was when it was looked at and its `folder_id`.
pub(crate) type FoldersLocked =
    std::collections::HashMap<PathBuf, (DiskIdentity, Option<DiskIdentity>)>;

/// Keeps the folders that this thread's sidecar locks look up (`FOLDERS_OF_THE_JOB`) for one job,
/// until it is dropped at the job's end (`threads::told_work`). The next job looks each folder up
/// again, as it may since have been mounted anew with another file system at the same device and
/// inode, or a link to it pointed elsewhere (#171). It is not `Send`, so it is dropped on the
/// thread whose folders it keeps, and it borrows the `threads::OneJob` that only `told_work` makes,
/// so it cannot outlive that job (#346).
pub(crate) struct FoldersOfOneJob<'job>(std::marker::PhantomData<(*const (), &'job OneJob)>);

impl<'job> FoldersOfOneJob<'job> {
    pub(crate) fn for_this_job(_job: &'job OneJob) -> Self {
        FOLDERS_OF_THE_JOB.set(Some(FoldersLocked::new()));
        FoldersOfOneJob(std::marker::PhantomData)
    }
}

impl Drop for FoldersOfOneJob<'_> {
    fn drop(&mut self) {
        FOLDERS_OF_THE_JOB.set(None);
    }
}

/// The folders kept for this thread's job, or `None` outside one. Only `FoldersOfOneJob` starts and
/// ends the keeping.
pub(crate) fn with_folders_of_the_job<R>(f: impl FnOnce(Option<&mut FoldersLocked>) -> R) -> R {
    FOLDERS_OF_THE_JOB.with_borrow_mut(|known| f(known.as_mut()))
}
