//! The rerun line that a capture confirmation prints.
//!
//! It repeats the refused or previewed capture exactly: the same vault,
//! draft, choices, and safety checks, plus the digests that approve what
//! the caller has been shown. It never carries `--dry-run`.

use super::*;

/// Digests to pass back. Give only one that the caller has already seen.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Approvals<'a> {
    pub(super) mail_close: Option<&'a str>,
    pub(super) agent_todos: Option<&'a str>,
}

struct Rerun(Vec<String>);

impl Rerun {
    fn value(&mut self, flag: &str, value: &str) {
        self.0.push(format!("{flag} {}", shell_quote(value)));
    }

    fn option(&mut self, flag: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.value(flag, value);
        }
    }

    fn values(&mut self, flag: &str, values: &[String]) {
        for value in values {
            self.value(flag, value);
        }
    }

    fn switch(&mut self, flag: &str, on: bool) {
        if on {
            self.0.push(flag.to_string());
        }
    }
}

pub(super) fn confirmation_command(
    request: &CaptureRequest,
    approvals: Approvals<'_>,
) -> String {
    let mut rerun = Rerun(vec!["bob capture".to_string()]);
    rerun.option("--agent-todos", approvals.agent_todos);
    rerun.option("--mail-close", approvals.mail_close);
    // Absolute, so the line works from any directory and with any BOB_DIR.
    let vault = std::path::absolute(&request.bob_dir)
        .unwrap_or_else(|_| request.bob_dir.clone());
    rerun.value("--bob-dir", &vault.to_string_lossy());
    rerun.option("--route", request.forced_route.as_deref());
    rerun.option("--section", request.forced_section.as_deref());
    match request.forced_sub_bullet_target.as_ref() {
        Some(SubBulletTarget::BlockId(id)) => rerun.value("--task", id),
        Some(SubBulletTarget::Ref { line, digest }) => {
            rerun.value("--task-ref", &format!("{line}:{digest}"));
        }
        None => {}
    }
    rerun.option("--drawer", request.forced_drawer.as_deref());
    if let Some(picks) = request.pull_in.as_ref() {
        rerun.value("--pull-in", &pull_in_value(picks));
    }
    for pick in &request.inbox_routes {
        rerun.value("--inbox-route", &inbox_route_value(pick));
    }
    if let Some(picks) = request.move_in.as_ref() {
        rerun.value("--move-in", &move_in_value(picks));
    }
    rerun.values("--complete-offer", &request.complete_offers);
    rerun.values("--cancel-offer", &request.cancel_offers);
    rerun.option("--jump-offer", request.jump_offer.as_deref());
    rerun.values("--carry", &request.carry);
    rerun.option("--took", request.took_raw.as_deref());
    rerun.option("--gap-note", request.gap_note.as_deref());
    rerun.option("--template-origin", request.template_origin.as_deref());
    rerun.switch("--clip", request.forced_clip.is_some());
    rerun.switch("--no-clip", request.no_clip);
    rerun.switch("--no-ref", request.no_ref);
    rerun.switch("--copy-text", request.copy_text);
    rerun.option(
        "--expect-clip-sha256",
        request.expect_clip_sha256.as_deref(),
    );
    rerun.option(
        "--expect-past-windows",
        request.expect_past_windows.as_deref(),
    );
    rerun.switch("--refuse-override", request.refuse_override);
    rerun.switch("--req-choice", request.req_choice);
    rerun.switch(
        "--require-inbox-route-choice",
        request.require_inbox_route_choice,
    );
    rerun.switch("--require-pull-in-choice", request.require_pull_in_choice);
    rerun.0.push("--".to_string());
    rerun.0.push(shell_quote(&request.raw_text));
    rerun.0.join(" ")
}

fn pull_in_value(picks: &PullInPicks) -> String {
    match picks {
        PullInPicks::All => "all".to_string(),
        PullInPicks::None => "none".to_string(),
        PullInPicks::Tokens { numbers, keys } => {
            let mut tokens: Vec<String> =
                numbers.iter().map(ToString::to_string).collect();
            tokens.extend(keys.iter().cloned());
            tokens.join(",")
        }
    }
}

fn inbox_route_value(pick: &InboxRoutePick) -> String {
    match pick {
        InboxRoutePick::KeepAll => "keep".to_string(),
        InboxRoutePick::Answer {
            selector,
            destination,
        } => match destination {
            Some(note) => format!("{selector}={note}"),
            None => format!("{selector}="),
        },
    }
}

fn move_in_value(picks: &super::move_choice::MoveInPicks) -> String {
    match picks {
        super::move_choice::MoveInPicks::All => "all".to_string(),
        super::move_choice::MoveInPicks::None => "none".to_string(),
        super::move_choice::MoveInPicks::Tokens(tokens) => tokens
            .iter()
            .map(|pick| {
                if pick.sigil == ':' {
                    format!(":{}", pick.selector)
                } else {
                    pick.selector.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(","),
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("a"), "'a'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    /// Options that a rerun line adds itself or leaves out on purpose.
    const NOT_REPEATED: &[&str] = &[
        "agent-todos",
        "bob-dir",
        "dry-run",
        "expand",
        "format",
        "help",
        "mail-close",
        "text",
    ];
    const DRAFT: &str = "it's \"new\" $HOME `x` \\ *\n- TODO: next\n";

    fn request(argv: &[&str]) -> CaptureRequest {
        let argv = std::iter::once("capture").chain(argv.iter().copied());
        let matches = build_cli()
            .try_get_matches_from(argv)
            .unwrap_or_else(|error| panic!("{error}"));
        CaptureRequest::from_matches(&matches)
            .unwrap_or_else(|error| panic!("{}", error.message))
    }

    /// The arguments a POSIX shell makes of `line`.
    fn shell_words(line: &str) -> Vec<String> {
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

    #[test]
    fn a_rerun_line_repeats_every_option() {
        let task = ["--route", "work", "--task", "ship", "--drawer", "A b's"];
        let task_ref = ["--route", "work", "--task-ref", "12:0123abcd"];
        let section = ["--route", "work", "--section", "It's here"];
        let choices = [
            "--pull-in",
            "1,work.md#^a",
            "--inbox-route",
            "1=job",
            "--inbox-route",
            "keep",
            "--move-in",
            "1,:2",
            "--complete-offer",
            "1",
            "--cancel-offer",
            "2=no longer needed",
            "--jump-offer",
            "1",
            "--carry",
            "3",
            "--took",
            "25",
            "--gap-note",
            "a break",
            "--template-origin",
            "abc123",
            "--copy-text",
            "--no-ref",
        ];
        let checks = [
            "--clip",
            "--expect-clip-sha256",
            "00ff",
            "--expect-past-windows",
            "0900-0930",
            "--refuse-override",
            "--req-choice",
            "--require-inbox-route-choice",
            "--require-pull-in-choice",
        ];
        let sets: [&[&str]; 6] = [
            &task,
            &task_ref,
            &section,
            &choices,
            &checks,
            &["--no-clip"],
        ];
        for flags in sets {
            let argv = [&["-b", "/a b's/vault", "-d"], flags, &["--", DRAFT]];
            let mut first = request(&argv.concat());
            let line = confirmation_command(
                &first,
                Approvals {
                    mail_close: Some("0a0a0a0a0a0a"),
                    agent_todos: Some("1b1b1b1b1b1b"),
                },
            );
            let words = shell_words(&line);
            assert_eq!(words[..2], ["bob", "capture"]);
            let words: Vec<&str> =
                words[2..].iter().map(String::as_str).collect();
            let second = request(&words);

            // A rerun is the same request, for real and approved.
            first.dry_run = false;
            first.mail_close = Some("0a0a0a0a0a0a".to_owned());
            first.agent_todos = Some("1b1b1b1b1b1b".to_owned());
            assert_eq!(format!("{second:?}"), format!("{first:?}"), "{line}");
        }

        // A new option must join a set above, or NOT_REPEATED.
        for option in build_cli().get_arguments() {
            let name = option.get_id().as_str();
            let flag = format!("--{name}");
            assert!(
                NOT_REPEATED.contains(&name)
                    || sets.concat().contains(&flag.as_str()),
                "the rerun line drops {flag}"
            );
        }
    }

    #[test]
    fn a_rerun_line_offers_only_the_approvals_it_was_given() {
        let request = request(&["-b", "/vault", "--", "Buy milk"]);
        assert_eq!(
            confirmation_command(&request, Approvals::default()),
            "bob capture --bob-dir '/vault' -- 'Buy milk'"
        );
        assert_eq!(
            confirmation_command(
                &request,
                Approvals {
                    mail_close: Some("0a0a0a0a0a0a"),
                    ..Approvals::default()
                }
            ),
            "bob capture --mail-close '0a0a0a0a0a0a' --bob-dir '/vault' -- \
             'Buy milk'"
        );
    }
}
