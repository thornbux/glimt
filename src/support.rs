//! What the rest of Glimt is built on: threads and their counts, text for the user, the interface's
//! languages, and what the tests and the release tests use.

pub(crate) mod choices;
pub(crate) mod file_kinds;
pub(crate) mod format;
pub(crate) mod instance;
pub(crate) mod job_folders;
pub(crate) mod lang;
pub(crate) mod notice;
#[cfg(test)]
pub(crate) mod source_rules;
pub(crate) mod test_hooks;
#[cfg(test)]
pub(crate) mod test_support;
pub(crate) mod threads;
