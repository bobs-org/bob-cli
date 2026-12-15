//! Exact bytes from vault Git history, for recovering the text of old
//! reading copies. Every file version found is keyed by the SHA-256 of its
//! bytes, and recovery only ever looks one up by the digest a reading
//! recorded, so a match is exact or there is none: nothing is guessed.
//!
//! Only a vault that is its own repository's top level is searched. A vault
//! nested inside another checkout would read that repository's history,
//! which is not the vault's.

use std::{
    collections::{BTreeMap, HashSet},
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

use crate::native::{kept_versions::sha256_hex, ob};

/// One version of a file in vault Git: its exact bytes and the newest commit
/// found holding them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitBlob {
    pub(crate) commit: String,
    pub(crate) bytes: Vec<u8>,
    /// Where the commit falls in the log searched, newest first: a smaller
    /// age is a newer commit.
    pub(crate) age: usize,
}

/// Every file version found, by the SHA-256 of its bytes.
pub(crate) type Blobs = BTreeMap<String, GitBlob>;

/// Fail unless vault Git history can be read for this vault.
fn require_vault_git(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
) -> Result<(), String> {
    match ob::detect_git_worktree(bob_dir, child_env) {
        Ok(true) => Ok(()),
        Ok(false) => Err("vault is not a git repository".to_string()),
        Err(error) => Err(error),
    }
}

/// Every version one note ever had, following renames (`git log --follow`).
/// When the same bytes appear in several commits, the newest one names them.
pub(crate) fn note_blobs(bob_dir: &Path, note: &Path) -> Result<Blobs, String> {
    let child_env = ob::child_env();
    require_vault_git(bob_dir, &child_env)?;
    let shown = note.to_string_lossy().replace('\\', "/");
    let mut command = ob::git_command_literal(bob_dir, &child_env);
    command.args([
        "log",
        "--follow",
        "--pretty=format:%H",
        "--name-only",
        "--",
        &shown,
    ]);
    let output = command
        .output()
        .map_err(|error| format!("could not run git log: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git log --follow failed: {}", stderr.trim()));
    }
    let records = parse_follow_log(&String::from_utf8_lossy(&output.stdout));
    let specs = records
        .iter()
        .map(|(commit, path)| format!("{commit}:{path}"))
        .collect::<Vec<_>>();
    let contents = cat_file_batch(bob_dir, &child_env, &specs)?;
    let mut blobs = Blobs::new();
    for (age, ((commit, _), bytes)) in
        records.into_iter().zip(contents).enumerate()
    {
        let Some(bytes) = bytes else {
            continue;
        };
        blobs.entry(sha256_hex(&bytes)).or_insert(GitBlob {
            commit,
            bytes,
            age,
        });
    }
    Ok(blobs)
}

/// Every Markdown file version ever committed under `pathspecs` (notes and
/// folders), including merge results. One `git log` and one
/// `git cat-file --batch` read them all, so an album's 76 records cost two
/// processes, not one per record.
pub(crate) fn markdown_blobs(
    bob_dir: &Path,
    pathspecs: &[String],
) -> Result<Blobs, String> {
    let child_env = ob::child_env();
    require_vault_git(bob_dir, &child_env)?;
    let mut command = ob::git_command_literal(bob_dir, &child_env);
    command
        .args(["log", "-m", "--raw", "--no-abbrev", "--format=%H", "--"])
        .args(pathspecs);
    let output = command
        .output()
        .map_err(|error| format!("could not run git log: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git log failed: {}", stderr.trim()));
    }
    let objects = parse_raw_log(&String::from_utf8_lossy(&output.stdout));
    let specs = objects
        .iter()
        .map(|(object, _)| object.clone())
        .collect::<Vec<_>>();
    let contents = cat_file_batch(bob_dir, &child_env, &specs)?;
    let mut blobs = Blobs::new();
    for (age, ((_, commit), bytes)) in
        objects.into_iter().zip(contents).enumerate()
    {
        let Some(bytes) = bytes else {
            continue;
        };
        blobs.entry(sha256_hex(&bytes)).or_insert(GitBlob {
            commit,
            bytes,
            age,
        });
    }
    Ok(blobs)
}

/// `git log --follow --name-only` output as (commit, path) pairs, newest
/// first.
pub(crate) fn parse_follow_log(text: &str) -> Vec<(String, String)> {
    let mut records = Vec::new();
    let mut commit = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if is_commit_id(line) {
            commit = Some(line.to_string());
            continue;
        }
        if let Some(hash) = commit.take() {
            records.push((hash, line.to_string()));
        }
    }
    records
}

/// `git log --raw --no-abbrev --format=%H` output as each Markdown blob
/// object id with the newest commit whose tree holds it, newest first. Only
/// the new side of a change is a commit's own content; `-m` lists a merge's
/// result against each parent, so merged bytes are found too.
fn parse_raw_log(text: &str) -> Vec<(String, String)> {
    let mut objects: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    let mut commit: Option<&str> = None;
    for line in text.lines() {
        if is_commit_id(line.trim()) {
            commit = Some(line.trim());
            continue;
        }
        let (Some(rest), Some(commit)) = (line.strip_prefix(':'), commit)
        else {
            continue;
        };
        let Some((meta, paths)) = rest.split_once('\t') else {
            continue;
        };
        if !paths
            .split('\t')
            .any(|path| path.trim_matches('"').ends_with(".md"))
        {
            continue;
        }
        let Some(object) = meta.split_whitespace().nth(3) else {
            continue;
        };
        if is_commit_id(object)
            && object.bytes().any(|byte| byte != b'0')
            && seen.insert(object.to_string())
        {
            objects.push((object.to_string(), commit.to_string()));
        }
    }
    objects
}

fn is_commit_id(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The bytes of each object spec (`<commit>:<path>` or an object id), in
/// order, through one `git cat-file --batch`. A missing object, or one that
/// is not a blob, is `None`.
fn cat_file_batch(
    bob_dir: &Path,
    child_env: &ob::ChildEnv,
    specs: &[String],
) -> Result<Vec<Option<Vec<u8>>>, String> {
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    let mut command: Command = ob::git_command_literal(bob_dir, child_env);
    command
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not run git cat-file: {error}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "git cat-file has no stdin".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "git cat-file has no stdout".to_string())?;
    let input = specs
        .iter()
        .flat_map(|spec| [spec.as_bytes(), b"\n"])
        .flatten()
        .copied()
        .collect::<Vec<_>>();
    // Write and read at once: a large history fills both pipes.
    let output = std::thread::scope(|scope| {
        let writer = scope.spawn(move || -> io::Result<()> {
            stdin.write_all(&input)?;
            drop(stdin);
            Ok(())
        });
        let mut output = Vec::new();
        let read = stdout.read_to_end(&mut output);
        let wrote = writer.join().unwrap_or_else(|_| {
            Err(io::Error::other("git cat-file writer panicked"))
        });
        read.and(wrote).map(|()| output)
    })
    .map_err(|error| format!("read git cat-file output: {error}"))?;
    let status = child
        .wait()
        .map_err(|error| format!("wait for git cat-file: {error}"))?;
    if !status.success() {
        return Err(format!("git cat-file --batch failed: {status}"));
    }
    parse_batch(&output, specs.len())
}

/// `git cat-file --batch` output: per request, `<oid> <type> <size>\n`
/// then the bytes and a newline, or `<spec> missing\n`.
fn parse_batch(
    output: &[u8],
    count: usize,
) -> Result<Vec<Option<Vec<u8>>>, String> {
    let malformed = || "git cat-file --batch output is malformed".to_string();
    let mut results = Vec::with_capacity(count);
    let mut at = 0;
    while results.len() < count {
        let end = output[at..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|offset| at + offset)
            .ok_or_else(malformed)?;
        let header = String::from_utf8_lossy(&output[at..end]);
        at = end + 1;
        let fields = header.rsplitn(3, ' ').collect::<Vec<_>>();
        let size = match fields.as_slice() {
            [size, kind, _] if size.bytes().all(|b| b.is_ascii_digit()) => {
                Some((*kind == "blob", size.parse::<usize>().ok()))
            }
            _ => None,
        };
        let Some((is_blob, Some(size))) = size else {
            // `missing`, `ambiguous`, or another bodiless reply.
            results.push(None);
            continue;
        };
        let body = output.get(at..at + size).ok_or_else(malformed)?;
        results.push(is_blob.then(|| body.to_vec()));
        at += size + 1;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::{parse_batch, parse_follow_log, parse_raw_log};

    #[test]
    fn follow_log_pairs_commit_and_path() {
        let text = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa

post.md
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb

old/post.md
";
        assert_eq!(
            parse_follow_log(text),
            vec![
                (
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                    "post.md".to_string()
                ),
                (
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                    "old/post.md".to_string()
                ),
            ]
        );
    }

    #[test]
    fn raw_log_keeps_new_markdown_blobs_with_their_newest_commit() {
        let new = "1".repeat(40);
        let old = "2".repeat(40);
        let image = "3".repeat(40);
        let zero = "0".repeat(40);
        let text = format!(
            "{a}\n\n:100644 100644 {old} {new} M\talbum/one.md\n:100644 100644 {zero} {image} A\talbum/pic.png\n{b}\n\n:000000 100644 {zero} {old} A\talbum/one.md\n:100644 100644 {old} {new} R100\told.md\t\"album/caf\\303\\251.md\"\n",
            a = "a".repeat(40),
            b = "b".repeat(40),
        );
        assert_eq!(
            parse_raw_log(&text),
            vec![(new, "a".repeat(40)), (old, "b".repeat(40))]
        );
    }

    #[test]
    fn batch_output_reads_blobs_and_skips_misses() {
        let output = b"1111111111111111111111111111111111111111 blob 5\nhello\nabc:post.md missing\n2222222222222222222222222222222222222222 tree 3\nxyz\n3333333333333333333333333333333333333333 blob 0\n\n";
        assert_eq!(
            parse_batch(output, 4).unwrap(),
            vec![Some(b"hello".to_vec()), None, None, Some(Vec::new())]
        );
        assert!(parse_batch(b"1111 blob 9\nshort\n", 1).is_err());
    }
}
