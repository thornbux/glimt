//! How a step on a name in the file system failed.

/// As file_io judged it where the step was made (`file_io::Stepped`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StepFailed {
    /// The file system answered that it did nothing.
    SurelyNot,
    /// A share may have done the step and lost its answer, so the file may be under both names or
    /// only the new one.
    MayHaveBeenDone,
}
