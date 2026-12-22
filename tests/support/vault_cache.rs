//! Shared subprocess helpers for the vault-cache consumer parity matrix.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, SystemTime},
};

use serde_json::Value;
use sha2::{Digest, Sha256};

#[path = "../exec_stub/mod.rs"]
mod exec_stub;

pub struct Harness {
    temp: tempfile::TempDir,
    vault: PathBuf,
    cache_home: PathBuf,
}

#[allow(dead_code)] // each consumer crate uses a subset of these helpers
impl Harness {
    pub fn new() -> Self {
        let temp =
            tempfile::tempdir().expect("create cache-test temp directory");
        let vault = temp.path().join("vault");
        let cache_home = temp.path().join("cache");
        fs::create_dir_all(&vault).expect("create cache-test vault");
        Self {
            temp,
            vault,
            cache_home,
        }
    }

    pub fn vault(&self) -> &Path {
        &self.vault
    }

    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.vault.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create note parent");
        }
        fs::write(&path, contents).expect("write test note");
        path
    }

    pub fn age_file(&self, path: &Path) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open note to set mtime")
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::now() - Duration::from_secs(10)),
            )
            .expect("set note mtime outside the racy window");
    }

    #[allow(dead_code)] // Each integration crate includes this module independently.
    pub fn run(&self, binary: &Path, args: &[&str], bypass: bool) -> Output {
        self.command(binary, args, bypass)
            .output()
            .expect("run cached consumer subprocess")
    }

    pub fn command(
        &self,
        binary: &Path,
        args: &[&str],
        bypass: bool,
    ) -> Command {
        let mut command = Command::new(binary);
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("BOB_DIR", &self.vault)
            .env("BOB_CONFIG_FILE", self.vault.join("missing-config.yml"))
            .env("BOB_NOW", "2026-07-10 12:00:00")
            .env("XDG_CACHE_HOME", &self.cache_home)
            .env_remove("DATE")
            .env_remove("BOB_NO_CACHE");
        if bypass {
            command.env("BOB_NO_CACHE", "1");
        }
        command
    }

    pub fn cache_file(&self, namespace: &str) -> PathBuf {
        let canonical_vault = fs::canonicalize(&self.vault).unwrap();
        let key = hex::encode(Sha256::digest(
            canonical_vault.to_string_lossy().as_bytes(),
        ));
        self.cache_home
            .join("bob-cli/vault-cache")
            .join(key)
            .join(format!("{namespace}.json"))
    }

    pub fn copy_binary(&self, source: &Path, name: &str) -> PathBuf {
        let copied = self.temp.path().join(name);
        // `fs::copy` would hold the copy open for writing, and a child forked by
        // another test meanwhile would make running it fail as "Text file busy".
        exec_stub::copy_executable_stub(source, &copied);
        copied.canonicalize().unwrap()
    }

    #[allow(dead_code)] // Only cache parity suites that poison sentinels need this.
    pub fn poison_fact(
        &self,
        cache_file: &Path,
        relative_path: &str,
        index: usize,
        field: &str,
        value: &str,
    ) {
        let mut envelope: Value =
            serde_json::from_slice(&fs::read(cache_file).expect("read cache"))
                .expect("valid cache envelope");
        let facts = envelope["files"][relative_path]["facts"]
            .as_array_mut()
            .expect("cached facts");
        assert!(index < facts.len(), "requested cache fact exists");
        let mut target = &mut facts[index];
        for segment in field.split('.') {
            if let Ok(array_index) = segment.parse::<usize>() {
                target = &mut target[array_index];
            } else {
                target = &mut target[segment];
            }
        }
        *target = Value::String(value.to_string());
        fs::write(cache_file, serde_json::to_vec(&envelope).unwrap())
            .expect("write cache sentinel");
    }

    pub fn read_envelope(&self, cache_file: &Path) -> Value {
        serde_json::from_slice(
            &fs::read(cache_file).expect("read cache envelope"),
        )
        .expect("valid cache envelope")
    }
}

pub fn assert_same_output(left: &Output, right: &Output) {
    assert_eq!(left.status.code(), right.status.code());
    assert_eq!(left.stdout, right.stdout);
    assert_eq!(left.stderr, right.stderr);
}
