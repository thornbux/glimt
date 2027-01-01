//! How files change on disk: file operations and their jobs, the trash, the one way each kind of
//! write is made, Glimt's own files and their backup, Rename Many's journal, and the external
//! programs and desktop portals that do work on files.

pub(crate) mod backup;
pub(crate) mod base;
pub(crate) mod config;
pub(crate) mod delete_plan;
pub(crate) mod delete_steps;
pub(crate) mod external;
pub(crate) mod file_io;
pub(crate) mod file_ops;
pub(crate) mod folder_ops;
pub(crate) mod job_decisions;
pub(crate) mod job_log;
pub(crate) mod jobs;
pub(crate) mod journal;
pub(crate) mod new_names;
#[cfg(feature = "portals")]
pub(crate) mod portal;
pub(crate) mod rename_plan;
pub(crate) mod rename_steps;
pub(crate) mod renames;
pub(crate) mod sidecar_writes;
pub(crate) mod transfer_plan;
pub(crate) mod transfer_steps;
pub(crate) mod trash;
