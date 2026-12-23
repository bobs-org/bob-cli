//! The command line that a refused or previewed write prints, so that the
//! same write can run again once the caller has confirmed it.
//!
//! It names the vault by its absolute path, so it works from any directory,
//! quotes every value for a POSIX shell, and never carries `--dry-run`. Each
//! command repeats its own options.

use std::path::Path;

/// A command line under construction. The first word is the command itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RerunLine(Vec<String>);

impl RerunLine {
    pub(crate) fn new(command: &str) -> Self {
        Self(vec![command.to_owned()])
    }

    /// For a command that takes its vault only from `BOB_DIR`.
    pub(crate) fn in_vault(command: &str, vault: &Path) -> Self {
        Self::new(&format!(
            "BOB_DIR={} {command}",
            shell_quote(&absolute(vault))
        ))
    }

    /// Name the vault with `--bob-dir`.
    pub(crate) fn vault(&mut self, vault: &Path) {
        self.path("--bob-dir", vault);
    }

    /// A file or directory, by its absolute path.
    pub(crate) fn path(&mut self, flag: &str, path: &Path) {
        self.value(flag, &absolute(path));
    }

    pub(crate) fn value(&mut self, flag: &str, value: &str) {
        self.0.push(flag_value(flag, value));
    }

    pub(crate) fn option(&mut self, flag: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.value(flag, value);
        }
    }

    pub(crate) fn values<'a>(
        &mut self,
        flag: &str,
        values: impl IntoIterator<Item = &'a String>,
    ) {
        for value in values {
            self.value(flag, value);
        }
    }

    pub(crate) fn switch(&mut self, flag: &str, on: bool) {
        if on {
            self.0.push(flag.to_owned());
        }
    }

    /// The last argument, which may start with a dash.
    pub(crate) fn text(&mut self, text: &str) {
        self.texts([text]);
    }

    /// The last arguments, if there are any.
    pub(crate) fn texts(
        &mut self,
        texts: impl IntoIterator<Item = impl AsRef<str>>,
    ) {
        let mut texts = texts.into_iter().peekable();
        if texts.peek().is_some() {
            self.0.push("--".to_owned());
        }
        self.0.extend(texts.map(|text| shell_quote(text.as_ref())));
    }

    /// The line with one more option, first where it is easy to see.
    pub(crate) fn approving(&self, flag: &str, value: &str) -> String {
        let mut words = self.0.clone();
        words.insert(1, flag_value(flag, value));
        words.join(" ")
    }

    pub(crate) fn finish(self) -> String {
        self.0.join(" ")
    }
}

fn absolute(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// A value that starts with a dash would read as another option.
fn flag_value(flag: &str, value: &str) -> String {
    let joint = if value.starts_with('-') { "=" } else { " " };
    format!("{flag}{joint}{}", shell_quote(value))
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The arguments a POSIX shell makes of `line`.
#[cfg(test)]
pub(crate) fn shell_words(line: &str) -> Vec<String> {
    let script =
        format!("set -- {line}; for a; do printf '%s\\0' \"$a\"; done");
    let output = std::process::Command::new("sh")
        .args(["-c", &script])
        .output()
        .expect("run sh");
    assert!(output.status.success(), "{line}");
    let words = String::from_utf8(output.stdout).expect("UTF-8");
    words.split_terminator('\0').map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("a"), "'a'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn a_line_quotes_values_and_keeps_dashes_apart() {
        let mut line = RerunLine::in_vault("bob x", Path::new("/it's"));
        line.option("--none", None);
        line.values("--match", &["a b".to_owned(), "-c".to_owned()]);
        line.switch("--offline", true);
        line.switch("--reopen", false);
        line.text("-note");
        assert_eq!(
            line.approving("--agent-todos", "0a"),
            "BOB_DIR='/it'\\''s' bob x --agent-todos '0a' --match 'a b' \
             --match='-c' --offline -- '-note'"
        );
        let words = shell_words(&line.finish());
        assert_eq!(words[0], "BOB_DIR=/it's");
        assert_eq!(
            words[3..],
            ["--match", "a b", "--match=-c", "--offline", "--", "-note"]
        );
    }
}
