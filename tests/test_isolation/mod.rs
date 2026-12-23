//! Private state, cache, and lock paths for the `bob` children that
//! integration tests spawn.
//!
//! `bob_command()` hands its caller a bare `Command`, so no value can own the
//! child's directory and remove it on drop. All of them live under one root
//! per test process instead, and an exit handler removes that root. libtest
//! also exits normally after a failed test, so only a killed test process
//! leaves its root behind.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock,
    },
};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static NEXT: AtomicUsize = AtomicUsize::new(0);

extern "C" fn remove_root() {
    if let Some(root) = ROOT.get() {
        let _ = fs::remove_dir_all(root);
    }
}

fn root() -> &'static Path {
    ROOT.get_or_init(|| {
        let root = tempfile::Builder::new()
            .prefix("bob-cli-test-iso-")
            .tempdir()
            .expect("create test isolation root")
            .keep();
        // SAFETY: `remove_root` is a plain function that never unwinds.
        let status = unsafe { libc::atexit(remove_root) };
        assert_eq!(status, 0, "register test isolation cleanup");
        root
    })
}

/// Create a directory that no other spawned `bob` uses. It is removed when
/// the test process exits.
pub(crate) fn isolation_dir() -> PathBuf {
    let dir = root().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(&dir).expect("create test isolation directory");
    dir
}
