//! Self-removing scratch directories for lib tests.
//!
//! Test-only code: production paths must never call this.

use std::{ops::Deref, path::Path};

/// A unique directory under the system temp directory. It dereferences to
/// its path and is removed on drop, so a failed test cleans up as well.
pub(crate) struct TestDir(tempfile::TempDir);

impl TestDir {
    pub(crate) fn new(prefix: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(prefix)
                .tempdir()
                .expect("create test directory"),
        )
    }

    pub(crate) fn as_path(&self) -> &Path {
        self.0.path()
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.as_path()
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}
