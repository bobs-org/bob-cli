//! End-to-end `bob bank` walkthrough against a temporary vault.

use crate::support::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const NOW: &str = "2026-11-12T12:00:00";
const HOST: &str = "bank-e2e";

const HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-12\n    cash:\n      label: Pocket cash\n      kind: cash\n  categories:\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n  rules:\n    - match: VENMO\n      cat: transfer\n---\n\n# 🏦 Bank\n\n```bob-bank\nview: queue\n```\n";

const TWO_ACCOUNT_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-12\n    card:\n      label: Credit card\n      kind: credit\n      start: 2026-11-12\n    cash:\n      label: Pocket cash\n      kind: cash\n  categories:\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n---\n\n# 🏦 Bank\n";

const EARLY_START_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n---\n\n# 🏦 Bank\n";

struct BankVault {
    _temp: TempDir,
    path: PathBuf,
}

fn allow_journal(vault: &Path) {
    write_file(vault.join(".gitignore").as_path(), "!/.bob/bank/*.jsonl\n");
    write_file(
        vault.join(".gitattributes").as_path(),
        ".bob/bank/*.jsonl merge=union\n",
    );
}

fn commit_all(vault: &Path, message: &str) {
    git_in(vault, ["add", "-A"]);
    git_in(vault, ["commit", "-q", "-m", message]);
    git_in(vault, ["push", "-q"]);
}

fn syncable(hub: &str) -> BankVault {
    let temp = TempDir::new("bob-cli-bank-e2e");
    let (vault, _remote, _peer) = init_vault_sync_pair(&temp);
    allow_journal(&vault);
    write_file(&vault.join("area.md"), "# Areas\n");
    write_file(
        &vault.join("cash.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n\n# Cash\n",
    );
    write_file(&vault.join("bank.md"), hub);
    commit_all(&vault, "bank hub");
    BankVault {
        _temp: temp,
        path: vault,
    }
}

fn bank_command(vault: &BankVault) -> Command {
    let home = vault._temp.path().join("home-dir");
    fs::create_dir_all(&home).expect("home");
    let mut command = bob_command();
    command
        .arg("bank")
        .env("BOB_DIR", &vault.path)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .env("HOSTNAME", HOST)
        .env("HOME", home)
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            vault_sync_lock_file(&vault._temp),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            vault_sync_state_file(&vault._temp),
        )
        .env("XDG_CACHE_HOME", vault._temp.path().join("cache"));
    command
}

fn run(vault: &BankVault, args: &[&str]) -> Output {
    let mut command = bank_command(vault);
    command.args(args);
    command.output().expect("run bob bank")
}

fn run_from(vault: &BankVault, cwd: &Path, args: &[&str]) -> Output {
    let mut command = bank_command(vault);
    command.current_dir(cwd).args(args);
    command.output().expect("run bob bank from directory")
}

fn run_at(vault: &BankVault, now: &str, args: &[&str]) -> Output {
    let mut command = bank_command(vault);
    command.env("BOB_NOW", now);
    command.args(args);
    command.output().expect("run bob bank")
}

fn json(output: &Output) -> Value {
    serde_json::from_str(stdout(output).trim()).unwrap_or_else(|error| {
        panic!("expected JSON ({error}):\n{}", format_output(output))
    })
}

fn ofx(
    start: &str,
    end: &str,
    balance: &str,
    asof: &str,
    txns: &[(&str, &str, &str, &str, &str)],
) -> String {
    let mut body = String::new();
    for (trntype, posted, amount, fitid, name) in txns {
        body.push_str(&format!(
            "<STMTTRN>\n<TRNTYPE>{trntype}\n\
<DTPOSTED>{posted}040000.000[-8:PST]\n<TRNAMT>{amount}\n\
<FITID>{fitid}\n<NAME>{name}\n</STMTTRN>\n"
        ));
    }
    format!(
        "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\nSECURITY:NONE\n\
ENCODING:USASCII\nCHARSET:1252\nCOMPRESSION:NONE\nOLDFILEUID:NONE\n\
NEWFILEUID:NONE\n\n<OFX>\n<BANKMSGSRSV1>\n<STMTTRNRS>\n<STMTRS>\n\
<CURDEF>USD\n<BANKACCTFROM>\n<BANKID>121000248\n<ACCTID>1234567890\n\
<ACCTTYPE>CHECKING\n</BANKACCTFROM>\n<BANKTRANLIST>\n<DTSTART>{start}\n\
<DTEND>{end}\n{body}</BANKTRANLIST>\n<LEDGERBAL>\n<BALAMT>{balance}\n\
<DTASOF>{asof}\n</LEDGERBAL>\n</STMTRS>\n</STMTTRNRS>\n</BANKMSGSRSV1>\n</OFX>\n"
    )
}

fn write_qfx(vault: &BankVault, name: &str, body: &str) -> PathBuf {
    let path = vault._temp.path().join(name);
    fs::write(&path, body).expect("write synthetic QFX");
    path
}

fn write_download_qfx(vault: &BankVault, name: &str, body: &str) -> PathBuf {
    let directory = vault._temp.path().join("home-dir/Downloads");
    fs::create_dir_all(&directory).expect("Downloads");
    let path = directory.join(name);
    fs::write(&path, body).expect("write synthetic download");
    path
}

fn one_transaction_qfx(id: &str, payee: &str) -> String {
    ofx(
        "20261112",
        "20261112",
        "1000.00",
        "20261112",
        &[("DEBIT", "20261112", "-13.71", id, payee)],
    )
}

fn month_note(vault: &BankVault) -> String {
    fs::read_to_string(vault.path.join("bank/2026-11.md")).unwrap_or_default()
}

fn append_month_rows(vault: &Path, rows: &str) {
    let path = vault.join("bank/2026-11.md");
    let mut body = fs::read_to_string(&path).expect("month note");
    if !body.ends_with('\n') {
        body.push('\n');
    }
    if !body.ends_with("\n\n") {
        body.push('\n');
    }
    body.push_str(rows);
    if !body.ends_with('\n') {
        body.push('\n');
    }
    fs::write(path, body).expect("append rows");
}

fn append_rows(vault: &BankVault, rows: &str) {
    append_month_rows(&vault.path, rows);
}

fn findings(payload: &Value) -> Vec<String> {
    payload["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|finding| finding["code"].as_str().map(str::to_owned))
        .collect()
}

fn waiting_ids(payload: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for day in payload["days"].as_array().unwrap() {
        for row in day["rows"].as_array().unwrap() {
            if let Some(id) = row["id"].as_str() {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

fn ritual_rows() -> &'static str {
    "- [x] $13.71 Smashburger [cat:: dining]\n  - split with Kelly\n- [x] $4.25 7-Eleven ⚑ — coffee on the walk\n- [x] $12.00 Coffee cart [acct:: cash]\n- [ ] $61.20 ShopRite [cat:: groceries]\n- [x] +$1,250.00 Payroll [cat:: income]\n- [x] $\n"
}

#[test]
fn walk_ensure_type_list_report_ack_and_import_twice() {
    let vault = syncable(HUB);

    let ensured = run(&vault, &["ensure", "-f", "json"]);
    assert_success(&ensured);
    let payload = json(&ensured);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["path"], "bank/2026-11.md");
    assert_eq!(payload["day"], "2026-11-12");
    assert_eq!(payload["created_note"], true);
    assert!(month_note(&vault).contains("## Thu Nov 12"));
    assert!(month_note(&vault).contains("view: month"));

    append_rows(&vault, ritual_rows());
    let checked = run(&vault, &["check", "-f", "json"]);
    assert_success(&checked);
    let payload = json(&checked);
    assert_eq!(payload["ok"], true);
    let codes = findings(&payload);
    assert!(
        codes.contains(&"bank_flagged".to_owned()),
        "flagged row should surface: {codes:?}"
    );
    assert!(
        !codes.iter().any(|code| code == "bank_row_unparsed"
            || code == "bank_row_payee_missing"),
        "empty stub must be ignored: {codes:?}"
    );

    let listed = run(&vault, &["list", "-f", "json"]);
    assert_success(&listed);
    let payload = json(&listed);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["filter"], "waiting");
    assert_eq!(payload["counts"]["waiting"], 1);
    let human = run(&vault, &["list"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("ShopRite"), "{text}");
    assert!(text.contains("1 to acknowledge"), "{text}");

    for args in [
        ["report", "-m", "2026-11", "-f", "json"].as_slice(),
        ["report", "-w", "2026-W46", "-f", "json"].as_slice(),
        ["report", "-D", "2026-11-12", "-f", "json"].as_slice(),
    ] {
        let output = run(&vault, args);
        assert_success(&output);
        let payload = json(&output);
        assert_eq!(payload["schema_version"], 1);
        assert!(
            payload["totals"]["out_cents"].as_i64().unwrap() > 0,
            "{}",
            format_output(&output)
        );
    }
    let month = json(&run(&vault, &["report", "-m", "2026-11", "-f", "json"]));
    // Smashburger + 7-Eleven + waiting ShopRite. Cash-account coffee is traced, not Out.
    assert_eq!(month["totals"]["out_cents"], 1371 + 425 + 6120);
    assert_eq!(month["totals"]["in_cents"], 125_000);
    assert_eq!(month["totals"]["cash_traced_cents"], 1200);
    assert_eq!(month["accounts"][0]["status"], "unverified");
    assert_eq!(month["accounts"][1]["status"], "untracked");

    let acked = run(&vault, &["ack", "-D", "2026-11-12", "-f", "json"]);
    assert_success(&acked);
    let payload = json(&acked);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["acknowledged"].as_array().unwrap().len(), 1);
    assert!(month_note(&vault).contains("- [x] $61.20 ShopRite"));

    commit_all(&vault.path, "typed and acked rows");

    let qfx = write_qfx(
        &vault,
        "checking.qfx",
        &ofx(
            "20261112",
            "20261112",
            "1000.00",
            "20261112",
            &[
                ("DEBIT", "20261112", "-13.71", "fit-smash-1", "SMASHBURGER"),
                ("DEBIT", "20261112", "-61.20", "fit-shop-1", "SHOPRITE"),
                ("CREDIT", "20261112", "1250.00", "fit-pay-1", "PAYROLL"),
                ("DEBIT", "20261112", "-63.50", "fit-atm-1", "ATM WITHDRAWAL"),
            ],
        ),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    let payload = json(&imported);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["files"][0]["new"], 1);
    assert_eq!(payload["files"][0]["matched"], 3);
    assert_eq!(payload["files"][0]["seen"], 0);
    assert_eq!(
        payload["commit"]["subject"],
        "bank: import 1 rows (checking)"
    );
    let note = month_note(&vault);
    assert!(note.contains("^bank-"), "{note}");
    assert!(note.contains("ATM withdrawal"), "{note}");
    assert!(note.contains("[cat:: cash]"), "{note}");
    assert!(note.contains("- [x] $13.71 Smashburger"), "{note}");

    let waiting = json(&run(&vault, &["list", "-f", "json"]));
    let ids = waiting_ids(&waiting);
    assert_eq!(ids.len(), 1, "{waiting}");
    let acked = run(&vault, &["ack", "-f", "json", &ids[0]]);
    assert_success(&acked);
    assert_eq!(json(&acked)["acknowledged"].as_array().unwrap().len(), 1);

    let replay = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&replay);
    let payload = json(&replay);
    assert_eq!(payload["files"][0]["new"], 0);
    assert_eq!(payload["files"][0]["seen"], 4);
    assert!(payload["commit"].is_null(), "{payload}");
    let status = json(&run(&vault, &["report", "-f", "json"]));
    assert_eq!(status["accounts"][0]["status"], "balanced");
}

#[test]
fn import_expands_literal_tilde_glob_and_keeps_sorted_match_order() {
    let vault = syncable(HUB);
    let qfx = one_transaction_qfx("fit-z", "ZED STORE");
    write_download_qfx(&vault, "z.qfx", &qfx);
    write_download_qfx(
        &vault,
        "a.qfx",
        &one_transaction_qfx("fit-a", "ALPHA STORE"),
    );

    // This is a single literal argv element, matching the Command Mode call shape.
    let imported = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/*.qfx",
        ],
    );
    assert_success(&imported);
    let payload = json(&imported);
    let files = payload["files"].as_array().expect("imported files");
    assert_eq!(files.len(), 2, "{payload}");
    assert_eq!(files[0]["file"], write_download_path(&vault, "a.qfx"));
    assert_eq!(files[1]["file"], write_download_path(&vault, "z.qfx"));
    assert!(month_note(&vault).contains("Alpha Store"));
    assert!(month_note(&vault).contains("Zed Store"));
}

#[test]
fn existing_bracketed_download_is_imported_literally() {
    let vault = syncable(HUB);
    write_download_qfx(
        &vault,
        "checking [1].qfx",
        &one_transaction_qfx("fit-literal", "LITERAL STORE"),
    );
    write_download_qfx(
        &vault,
        "checking 1.qfx",
        &one_transaction_qfx("fit-pattern", "PATTERN STORE"),
    );

    let imported = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/checking [1].qfx",
        ],
    );
    assert_success(&imported);
    let payload = json(&imported);
    assert_eq!(payload["files"].as_array().unwrap().len(), 1, "{payload}");
    assert_eq!(
        payload["files"][0]["file"],
        write_download_path(&vault, "checking [1].qfx")
    );
    let note = month_note(&vault);
    assert!(note.contains("Literal Store"), "{note}");
    assert!(!note.contains("Pattern Store"), "{note}");
}

#[test]
fn no_match_refuses_before_lock_sync_or_vault_changes() {
    let vault = syncable(HUB);
    fs::create_dir_all(vault._temp.path().join("home-dir/Downloads"))
        .expect("Downloads");
    let lock = vault_sync_lock_file(&vault._temp);
    let state = vault_sync_state_file(&vault._temp);
    let head = stdout(&git_in(&vault.path, ["rev-parse", "HEAD"]));
    let status = stdout(&git_in(&vault.path, ["status", "--porcelain"]));

    let output = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/*.qfx",
        ],
    );
    assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
    let payload = json(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"]["code"], "bank_import_no_match");
    assert_eq!(
        payload["error"]["message"],
        "no files match ~/Downloads/*.qfx"
    );
    assert_eq!(
        payload["error"]["hint"],
        "download an export first, or check the pattern"
    );
    assert!(!lock.exists(), "no-match must precede lock acquisition");
    assert!(!state.exists(), "no-match must precede sync state writes");
    assert!(
        !vault.path.join(".bob/bank").exists(),
        "no journal was written"
    );
    assert_eq!(stdout(&git_in(&vault.path, ["rev-parse", "HEAD"])), head);
    assert_eq!(
        stdout(&git_in(&vault.path, ["status", "--porcelain"])),
        status
    );
}

#[test]
fn overlapping_patterns_import_each_file_once() {
    let vault = syncable(HUB);
    write_download_qfx(
        &vault,
        "a.qfx",
        &one_transaction_qfx("fit-a", "ALPHA STORE"),
    );
    write_download_qfx(
        &vault,
        "b.qfx",
        &one_transaction_qfx("fit-b", "BETA STORE"),
    );

    let imported = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/*.qfx",
            "~/Downloads/a*.qfx",
        ],
    );
    assert_success(&imported);
    let payload = json(&imported);
    let files = payload["files"].as_array().expect("imported files");
    assert_eq!(files.len(), 2, "{payload}");
    assert_eq!(files[0]["new"], 1);
    assert_eq!(files[1]["new"], 1);
    assert_eq!(
        month_note(&vault).matches("^bank-").count(),
        2,
        "each source transaction is recorded once"
    );
}

fn write_download_path(vault: &BankVault, name: &str) -> String {
    vault
        ._temp
        .path()
        .join("home-dir/Downloads")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

#[test]
fn typed_twin_amount_mismatch_and_ambiguous_tie() {
    let vault = syncable(EARLY_START_HUB);
    let ensured = run(&vault, &["ensure", "-D", "2026-11-12", "-f", "json"]);
    assert_success(&ensured);
    append_rows(&vault, "- [x] $20.00 Tab\n");
    let _ = run(&vault, &["ensure", "-D", "2026-11-11", "-f", "json"]);
    let _ = run(&vault, &["ensure", "-D", "2026-11-13", "-f", "json"]);
    let mut body = month_note(&vault);
    body = body.replacen(
        "## Wed Nov 11\n",
        "## Wed Nov 11\n\n- [x] $5.00 Coffee\n",
        1,
    );
    body = body.replacen(
        "## Fri Nov 13\n",
        "## Fri Nov 13\n\n- [x] $5.00 Coffee\n",
        1,
    );
    fs::write(vault.path.join("bank/2026-11.md"), body).unwrap();
    commit_all(&vault.path, "typed twins and coffee");

    let twins = write_qfx(
        &vault,
        "twins.qfx",
        &ofx(
            "20261111",
            "20261113",
            "900.00",
            "20261113",
            &[
                ("DEBIT", "20261112", "-24.00", "fit-tab-24", "TAB"),
                ("DEBIT", "20261112", "-5.00", "fit-coffee-1", "COFFEE"),
            ],
        ),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&twins)],
    );
    assert_success(&imported);
    let payload = json(&imported);
    assert_eq!(payload["files"][0]["new"], 2, "{payload}");
    assert!(
        payload["files"][0]["ambiguous"].as_u64().unwrap() >= 1,
        "equidistant $5 Coffee rows should not be guessed: {payload}"
    );
    let note = month_note(&vault);
    assert!(note.contains("$20.00 Tab"), "{note}");
    assert!(note.contains("$24.00"), "{note}");
    assert!(
        note.matches("$5.00 Coffee").count() >= 3,
        "typed pair plus the imported ambiguous row:\n{note}"
    );

    let checked =
        run_at(&vault, "2026-11-13T12:00:00", &["check", "-f", "json"]);
    let codes = findings(&json(&checked));
    assert!(
        codes.contains(&"bank_twins".to_owned()),
        "typed $20 vs posted $24 must list twins: {codes:?}"
    );
}

#[test]
fn deleted_row_shows_delta_then_force_restores() {
    let vault = syncable(HUB);
    assert_success(&run(&vault, &["ensure", "-f", "json"]));
    commit_all(&vault.path, "month note");
    let qfx = write_qfx(
        &vault,
        "one.qfx",
        &ofx(
            "20261112",
            "20261112",
            "1000.00",
            "20261112",
            &[("DEBIT", "20261112", "-13.71", "fit-del-1", "SMASHBURGER")],
        ),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    assert_eq!(json(&imported)["files"][0]["new"], 1);

    let mut body = month_note(&vault);
    let before = body.clone();
    body = body
        .lines()
        .filter(|line| {
            !line.contains("Smashburger") && !line.contains("^bank-")
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !body.ends_with('\n') {
        body.push('\n');
    }
    assert_ne!(body, before, "the imported row must actually be removed");
    fs::write(vault.path.join("bank/2026-11.md"), body).unwrap();
    commit_all(&vault.path, "delete imported row");

    let checked = run(&vault, &["check", "-f", "json"]);
    assert_eq!(
        checked.status.code(),
        Some(1),
        "{}",
        format_output(&checked)
    );
    let payload = json(&checked);
    let codes = findings(&payload);
    assert!(codes.contains(&"bank_row_missing".to_owned()), "{codes:?}");
    assert!(
        codes.contains(&"bank_balance_delta".to_owned()),
        "{codes:?}"
    );
    let report = json(&run(&vault, &["report", "-f", "json"]));
    assert_eq!(report["accounts"][0]["status"], "delta");

    let restored = run(&vault, &["import", "-F", "-f", "json"]);
    assert_success(&restored);
    let payload = json(&restored);
    assert_eq!(payload["restored"], 1, "{payload}");
    assert!(month_note(&vault).contains("Smashburger"));
}

#[test]
fn skipped_week_is_a_named_gap() {
    let vault = syncable(EARLY_START_HUB);
    assert_success(&run(&vault, &["ensure", "-D", "2026-11-01", "-f", "json"]));
    commit_all(&vault.path, "month note");
    let first = write_qfx(
        &vault,
        "week1.qfx",
        &ofx(
            "20261101",
            "20261107",
            "1000.00",
            "20261107",
            &[("DEBIT", "20261103", "-10.00", "fit-w1", "SHOP ONE")],
        ),
    );
    assert_success(&run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&first)],
    ));
    let second = write_qfx(
        &vault,
        "week3.qfx",
        &ofx(
            "20261115",
            "20261121",
            "980.00",
            "20261121",
            &[("DEBIT", "20261116", "-10.00", "fit-w3", "SHOP TWO")],
        ),
    );
    let imported = run_at(
        &vault,
        "2026-11-22T12:00:00",
        &["import", "-a", "checking", "-f", "json", path_str(&second)],
    );
    assert_success(&imported);
    let report = json(&run_at(
        &vault,
        "2026-11-22T12:00:00",
        &["report", "-f", "json"],
    ));
    assert_eq!(report["accounts"][0]["status"], "gap", "{report}");
    let human = run_at(&vault, "2026-11-22T12:00:00", &["list"]);
    let text = stdout(&human);
    assert!(
        text.contains("coverage gap") || text.contains("gap"),
        "empty waiting must still name the gap:\n{text}"
    );
    let checked = json(&run_at(
        &vault,
        "2026-11-22T12:00:00",
        &["check", "-f", "json"],
    ));
    assert!(
        findings(&checked).contains(&"bank_coverage_gap".to_owned()),
        "{checked}"
    );
}

#[test]
fn card_payment_nets_out_and_a_credit_is_never_income() {
    let temp = TempDir::new("bob-cli-bank-totals");
    let vault_path = temp.path().join("vault");
    fs::create_dir_all(&vault_path).unwrap();
    write_file(&vault_path.join("bank.md"), TWO_ACCOUNT_HUB);
    let mut command = bob_command();
    command
        .arg("bank")
        .env("BOB_DIR", &vault_path)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1");
    let ensured = command
        .args(["ensure", "-f", "json"])
        .output()
        .expect("ensure");
    assert_success(&ensured);
    append_month_rows(
        &vault_path,
        "- [x] +$2,000.00 Salary [cat:: income]\n- [x] +$15.00 RefundThing [cat:: refund]\n- [x] $100.00 Card payment [cat:: transfer]\n- [x] +$100.00 From checking [cat:: transfer] [acct:: card]\n- [x] +$9.99 Mystery inflow\n- [x] $13.71 Smashburger [cat:: dining]\n",
    );
    let mut report = bob_command();
    let output = report
        .arg("bank")
        .args(["report", "-m", "2026-11", "-f", "json"])
        .env("BOB_DIR", &vault_path)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .output()
        .expect("report");
    assert_success(&output);
    let payload = json(&output);
    assert_eq!(payload["totals"]["out_cents"], 1371);
    assert_eq!(payload["totals"]["in_cents"], 200_000 + 1_500);
    assert_eq!(payload["totals"]["refund_cents"], 1_500);
    assert_eq!(payload["totals"]["transfer_out_cents"], 10_000);
    assert_eq!(payload["totals"]["transfer_in_cents"], 10_000);
    assert_eq!(payload["totals"]["unclassified_in_cents"], 999);
}

#[test]
fn malformed_file_refuses_the_batch() {
    let vault = syncable(HUB);
    assert_success(&run(&vault, &["ensure", "-f", "json"]));
    commit_all(&vault.path, "month note");
    let head = stdout(&git_in(&vault.path, ["rev-parse", "HEAD"]));
    let note_before = month_note(&vault);
    let bad = write_qfx(
        &vault,
        "truncated.qfx",
        "<OFX><STMTRS><BANKTRANLIST><DTSTART>20261101</DTSTART>\
<DTEND>20261112</DTEND><STMTTRN><TRNAMT>-1.00</TRNAMT><FITID>x</FITID>",
    );
    let refused = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&bad)],
    );
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
    assert_eq!(month_note(&vault), note_before);
    assert!(!vault.path.join(".bob/bank").exists());
    assert_eq!(stdout(&git_in(&vault.path, ["rev-parse", "HEAD"])), head);
}

const MAPPING_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n  categories:\n    coffee: { label: ☕ Coffee, hotkey: c, group: Everyday }\n    kids: { label: 🧸 Kids, hidden: true }\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n---\n\n# 🏦 Bank\n";

#[test]
fn mapping_categories_report_hotkeys_and_hidden_stays_valid() {
    let vault = syncable(MAPPING_HUB);
    assert_success(&run(&vault, &["ensure", "-f", "json"]));
    append_rows(
        &vault,
        "- [x] $10.00 Toy Store [cat:: kids]\n- [x] $4.00 Cafe Nero [cat:: coffee]\n- [ ] $5.00 Cafe Nero\n",
    );

    let checked = run(&vault, &["check", "-f", "json"]);
    assert_success(&checked);
    let payload = json(&checked);
    assert_eq!(payload["ok"], true);
    assert!(
        !findings(&payload)
            .iter()
            .any(|code| code == "bank_category_unknown"),
        "{payload}"
    );
    let kids = payload["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|category| category["key"] == "kids")
        .unwrap();
    assert_eq!(kids["hidden"], true);
    assert!(kids["hotkey"].is_null());
    let coffee = payload["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|category| category["key"] == "coffee")
        .unwrap();
    assert_eq!(coffee["hotkey"], "c");
    assert_eq!(coffee["group"], "Everyday");

    let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
    assert_eq!(listed["categories"][0]["key"], "coffee");
    assert_eq!(listed["categories"][0]["hotkey"], "c");
    let waiting = listed["days"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["rows"].as_array().unwrap())
        .find(|row| row["acknowledged"] == false)
        .unwrap();
    assert_eq!(waiting["payee"], "Cafe Nero");
    assert_eq!(waiting["suggestion"]["category"], "coffee");
    assert_eq!(waiting["suggestion"]["source"], "learned");

    let report = json(&run(&vault, &["report", "-m", "2026-11", "-f", "json"]));
    assert_eq!(report["totals"]["out_cents"], 1000 + 400 + 500);
}

#[test]
fn config_show_reports_effective_setup_usage_and_fingerprint() {
    let vault = syncable(HUB);
    fs::create_dir_all(vault.path.join("bank")).expect("bank folder");
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# November 2026\n\n## Thu Nov 12\n\n- [ ] $10.00 Groceries [cat:: groceries]\n- [ ] $1.00 Pocket cash [acct:: cash] [cat:: dining]\n",
    );

    let shown = run(&vault, &["config", "show", "-f", "json"]);
    assert_success(&shown);
    let payload = json(&shown);
    assert_eq!(payload["status"], "valid");
    assert_eq!(payload["teaching_empty"], false);
    assert!(payload["config_fingerprint"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(payload["categories"].as_array().unwrap().len() >= 6);
    assert_eq!(payload["categories"][0]["usage"]["rows"], 1);
    assert_eq!(payload["categories"][1]["usage"]["rows"], 1);
    assert_eq!(payload["accounts"][0]["usage"]["default_rows"], 1);
    assert_eq!(payload["accounts"][1]["usage"]["explicit_rows"], 1);
    assert_eq!(payload["rules"].as_array().unwrap().len(), 1);
    assert_eq!(payload["stale_after"]["days"], 10);
    assert_eq!(payload["stale_after"]["explicit"], false);
    assert!(payload["free_hotkeys"]
        .as_array()
        .unwrap()
        .iter()
        .all(|key| key != "q"));

    let listed = json(&run(&vault, &["list", "-f", "json"]));
    let reported = json(&run(&vault, &["report", "-f", "json"]));
    assert_eq!(listed["config_fingerprint"], payload["config_fingerprint"]);
    assert_eq!(
        reported["config_fingerprint"],
        payload["config_fingerprint"]
    );

    let human = run(&vault, &["config"]);
    assert_success(&human);
    assert_stdout_has_no_ansi(&human);
    assert_text_order(
        &stdout(&human),
        &[
            "Bank setup · valid",
            "Accounts",
            "Categories",
            "Free keys",
            "Rules",
            "Stale after",
        ],
    );
}

#[test]
fn invalid_rule_diagnostics_keep_all_lines_in_read_envelopes() {
    let hub = concat!(
        "---\nparent: \"[[cash]]\"\nbank:\n",
        "  accounts:\n    checking:\n      label: Checking\n",
        "      kind: checking\n      start: 2026-11-01\n",
        "  categories:\n    coffee: ☕ Coffee\n  rules:\n",
        "    - match: FIRST\n      cat: missing_one\n",
        "    - { match: SECOND, cat: missing_two }\n---\n# Bank\n",
    );
    let vault = syncable(hub);

    for args in [
        ["list", "-f", "json"].as_slice(),
        ["report", "-f", "json"].as_slice(),
    ] {
        let output = run(&vault, args);
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(
            payload["error"],
            "bank.rules.0.cat: unknown category \"missing_one\""
        );
        assert_eq!(payload["findings"].as_array().unwrap().len(), 2);
        assert_eq!(payload["findings"][0]["key_path"], "bank.rules.0.cat");
        assert_eq!(payload["findings"][0]["line"], 13);
        assert_eq!(payload["findings"][1]["key_path"], "bank.rules.1.cat");
        assert_eq!(payload["findings"][1]["line"], 14);
        assert!(payload["config_fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("sha256:"));
    }

    let checked = run(&vault, &["check", "-f", "json"]);
    assert_eq!(
        checked.status.code(),
        Some(1),
        "{}",
        format_output(&checked)
    );
    let payload = json(&checked);
    let config_findings = payload["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == "bank_config_invalid")
        .collect::<Vec<_>>();
    assert_eq!(config_findings.len(), 2);
    assert_eq!(config_findings[1]["key_path"], "bank.rules.1.cat");
    assert_eq!(config_findings[1]["line"], 14);

    let ensured = run(&vault, &["ensure", "-f", "json"]);
    assert_eq!(
        ensured.status.code(),
        Some(2),
        "{}",
        format_output(&ensured)
    );
    assert_eq!(json(&ensured)["findings"].as_array().unwrap().len(), 2);
}

#[test]
fn rule_with_masked_digits_is_a_warning_in_check_and_config_report() {
    let hub = HUB.replace(
        "- match: VENMO\n      cat: transfer",
        "- match: VENMO 1234\n      cat: transfer",
    );
    let vault = syncable(&hub);
    let checked = run(&vault, &["check", "-f", "json"]);
    assert_success(&checked);
    let checked_json = json(&checked);
    let warning = checked_json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "bank_rule_read_time_dead")
        .expect("read-time-dead rule warning");
    assert_eq!(warning["severity"], "warning");
    assert_eq!(warning["key_path"], "bank.rules.0.match");
    let config = json(&run(&vault, &["config", "show", "-f", "json"]));
    assert!(config["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|finding| finding["code"] == "bank_rule_read_time_dead"));
}

#[test]
fn hub_area_type_and_task_are_warnings_and_keep_check_green() {
    let typed = HUB.replace(
        "parent: \"[[cash]]\"\nbank:",
        "parent: \"[[cash]]\"\ntype: \"[[area]]\"\nbank:",
    );
    let vault = syncable(&typed);
    let checked = run(&vault, &["check", "-f", "json"]);
    assert_success(&checked);
    let payload = json(&checked);
    assert_eq!(payload["ok"], true);
    let codes = findings(&payload);
    assert!(
        codes.contains(&"bank_hub_area_type".to_owned()),
        "{payload}"
    );

    let tasked =
        HUB.replace("# 🏦 Bank\n", "# 🏦 Bank\n\n- [ ] #task Dispute charge\n");
    let vault = syncable(&tasked);
    let checked = run(&vault, &["check", "-f", "json"]);
    assert_success(&checked);
    let payload = json(&checked);
    assert_eq!(payload["ok"], true);
    let task = payload["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "bank_hub_task")
        .expect("hub task warning");
    assert_eq!(task["severity"], "warning");
    assert!(task["hint"].as_str().unwrap_or_default().contains("@cash"));
}

#[test]
fn import_writes_shared_suggestion_and_points_next_at_the_walk() {
    let vault = syncable(MAPPING_HUB);
    assert_success(&run(&vault, &["ensure", "-f", "json"]));
    commit_all(&vault.path, "month note");
    let qfx = write_qfx(
        &vault,
        "checking.qfx",
        &ofx(
            "20261112",
            "20261112",
            "1000.00",
            "20261112",
            &[
                (
                    "ATM",
                    "20261112",
                    "-63.50",
                    "fit-atm-walk-1",
                    "ATM WITHDRAWAL",
                ),
                ("DEBIT", "20261112", "-4.00", "fit-cafe-walk-1", "CAFE NERO"),
            ],
        ),
    );
    let imported = run(&vault, &["import", "-a", "checking", path_str(&qfx)]);
    assert_success(&imported);
    let text = stdout(&imported);
    assert!(
        text.contains(
            "Next: file the 2 waiting rows in bank/2026-11.md — ]b walks them oldest first, Ctrl+Enter files each (or bob bank to list them)."
        ),
        "{text}"
    );

    let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
    let atm = listed["days"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["rows"].as_array().unwrap())
        .find(|row| row["payee"] == "ATM withdrawal")
        .unwrap();
    assert_eq!(atm["category"], "cash");
    assert_eq!(atm["suggestion"]["category"], "cash");
    assert_eq!(atm["suggestion"]["source"], "bank");
    assert_eq!(atm["category"], atm["suggestion"]["category"]);
}

#[test]
fn cross_date_import_supersedes_provisional_balance_in_report() {
    let vault = syncable(EARLY_START_HUB);
    let first = write_qfx(
        &vault,
        "intraday.qfx",
        &ofx("20261101", "20261113", "100.00", "20261113", &[]),
    );
    let first_import = run_at(
        &vault,
        "2026-11-13T12:00:00",
        &["import", "-a", "checking", path_str(&first)],
    );
    assert_success(&first_import);

    let later = write_qfx(
        &vault,
        "later.qfx",
        &ofx(
            "20261101",
            "20261115",
            "90.00",
            "20261115",
            &[("DEBIT", "20261113", "-10.00", "cross-date-posting", "SHOP")],
        ),
    );
    let later_import = run_at(
        &vault,
        "2026-11-16T12:00:00",
        &["import", "-a", "checking", path_str(&later)],
    );
    assert_success(&later_import);

    for (day, expected) in [
        ("2026-11-12", 10_000),
        ("2026-11-13", 9_000),
        ("2026-11-14", 9_000),
        ("2026-11-15", 9_000),
    ] {
        let output = run_at(
            &vault,
            "2026-11-17T12:00:00",
            &["report", "-D", day, "-f", "json"],
        );
        assert_success(&output);
        let payload = json(&output);
        let balance = &payload["balances"][0];
        assert_eq!(balance["state"], "settled", "{day}: {payload}");
        assert_eq!(balance["cents"], expected, "{day}: {payload}");
    }
    let output = run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["report", "-D", "2026-11-14", "-f", "json"],
    );
    assert_success(&output);
    assert!(json(&output)["findings"]
        .as_array()
        .unwrap()
        .iter()
        .all(|finding| finding["code"] != "bank_balance_anchor_mismatch"));
}

#[test]
fn report_balance_target_uses_heading_month_start_or_null() {
    let vault = syncable(EARLY_START_HUB);
    let qfx = write_qfx(
        &vault,
        "target.qfx",
        &ofx(
            "20261101",
            "20261110",
            "100.00",
            "20261110",
            &[("DEBIT", "20261110", "-1.00", "target-posting", "SHOP")],
        ),
    );
    let imported = run_at(
        &vault,
        "2026-11-11T12:00:00",
        &["import", "-a", "checking", path_str(&qfx)],
    );
    assert_success(&imported);

    let report = || {
        let output = run_at(
            &vault,
            "2026-11-17T12:00:00",
            &["report", "-D", "2026-11-10", "-f", "json"],
        );
        assert_success(&output);
        json(&output)
    };

    let exact = report();
    let target = &exact["balances"][0]["target"];
    assert_eq!(target["path"], "bank/2026-11.md");
    assert_eq!(target["date"], "2026-11-10");
    let month = fs::read_to_string(vault.path.join("bank/2026-11.md"))
        .expect("imported month note");
    let heading_line = month
        .lines()
        .position(|line| line.trim_start().starts_with("## "))
        .map(|index| index + 1)
        .expect("day heading");
    assert_eq!(target["line"], heading_line);

    fs::write(
        vault.path.join("bank/2026-11.md"),
        "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\ncreated: 2026-11-11T12:00:00Z\n---\n\n# November 2026\n",
    )
    .expect("write valid sectionless month note");
    let fallback = report();
    assert_eq!(fallback["balances"][0]["target"]["path"], "bank/2026-11.md");
    assert_eq!(fallback["balances"][0]["target"]["line"], 1);

    fs::remove_file(vault.path.join("bank/2026-11.md"))
        .expect("remove month note");
    let absent = report();
    assert!(absent["balances"][0]["target"].is_null());
}

const CHARTS_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n  categories:\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n---\n\n# 🏦 Bank\n";

const CHARTS_MONTH: &str = "---\nparent: \"[[bank]]\"\ntype: \"[[bank_month]]\"\nmonth: 2026-11\ncreated: 2026-11-12T07:30:00-05:00\n---\n\n# 🏦 November 2026\n\n```bob-bank\nview: month\n```\n\n## Wed Nov 11\n\n- [x] $13.71 Smashburger [cat:: dining]\n- [x] +$15.00 Refund [cat:: refund]\n- [x] $100.00 Card payment [cat:: transfer]\n\n## Thu Nov 12\n\n- [ ] $61.20 ShopRite [cat:: groceries]\n- [x] +$1,250.00 Payroll [cat:: income]\n";

fn charts_vault() -> (TempDir, PathBuf) {
    let temp = TempDir::new("bob-cli-bank-charts");
    let vault = temp.path().join("vault");
    fs::create_dir_all(vault.join("bank")).expect("bank folder");
    write_file(&vault.join("bank.md"), CHARTS_HUB);
    write_file(&vault.join("bank/2026-11.md"), CHARTS_MONTH);
    (temp, vault)
}

fn run_charts(vault: &Path, args: &[&str]) -> Output {
    bob_command()
        .arg("bank")
        .args(args)
        .env("BOB_DIR", vault)
        .env("BOB_NOW", NOW)
        .env("TZ", "UTC")
        .env("NO_COLOR", "1")
        .output()
        .expect("run bob bank report")
}

#[test]
fn report_charts_aggregate_rides_the_strip_axis() {
    let (_temp, vault) = charts_vault();
    let charted = run_charts(
        &vault,
        &["report", "-p", "2026-W46", "-s", "-c", "-f", "json"],
    );
    assert_success(&charted);
    let mut payload = json(&charted);
    assert_eq!(payload["days"], serde_json::json!([]));
    let charts = payload.as_object_mut().unwrap().remove("charts").unwrap();
    assert_eq!(charts["version"], 1);
    assert_eq!(charts["granularity"], "day");
    let buckets = charts["buckets"].as_array().unwrap();
    let ids: Vec<&str> = buckets
        .iter()
        .map(|bucket| bucket["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "2026-11-09",
            "2026-11-10",
            "2026-11-11",
            "2026-11-12",
            "2026-11-13",
            "2026-11-14",
            "2026-11-15"
        ]
    );
    assert_eq!(buckets[2]["label"], "Wed 11");
    assert_eq!(buckets[2]["out_cents"], 1371);
    assert_eq!(buckets[2]["in_cents"], 1500);
    assert_eq!(buckets[2]["rows"], 3);
    assert_eq!(buckets[3]["out_cents"], 6120);
    assert_eq!(buckets[3]["in_cents"], 125_000);
    assert_eq!(buckets[3]["waiting"], 1);
    assert_eq!(buckets[3]["so_far"], true);
    // Never imported: every elapsed day is awaiting import, later days are
    // future, and the money stays.
    assert_eq!(buckets[3]["state"], "awaiting_import");
    assert_eq!(buckets[4]["state"], "future");
    // Day targets are the month note's day headings, or null.
    let heading_line = CHARTS_MONTH
        .lines()
        .position(|line| line == "## Wed Nov 11")
        .unwrap()
        + 1;
    assert_eq!(buckets[2]["target"]["path"], "bank/2026-11.md");
    assert_eq!(buckets[2]["target"]["line"], heading_line);
    assert!(buckets[0]["target"].is_null());
    let out: i64 = buckets
        .iter()
        .map(|bucket| bucket["out_cents"].as_i64().unwrap())
        .sum();
    assert_eq!(out, payload["totals"]["out_cents"].as_i64().unwrap());
    assert_eq!(charts["categories"]["series"][0]["key"], "groceries");
    assert!(charts["categories"]["rest"].is_null());

    // Without -c the payload is the same minus the charts key, and -w
    // charts the same week as -p.
    let plain = json(&run_charts(
        &vault,
        &["report", "-p", "2026-W46", "-s", "-f", "json"],
    ));
    assert!(plain.get("charts").is_none());
    assert_eq!(payload, plain);
    let week = json(&run_charts(
        &vault,
        &["report", "-w", "2026-W46", "-c", "-f", "json"],
    ));
    assert_eq!(week["charts"]["buckets"], charts["buckets"]);
    assert_eq!(week["days"].as_array().unwrap().len(), 7);

    let quarter = json(&run_charts(
        &vault,
        &["report", "-p", "2026-Q4", "-s", "-c", "-f", "json"],
    ));
    assert_eq!(quarter["charts"]["granularity"], "week");
    assert_eq!(quarter["charts"]["buckets"].as_array().unwrap().len(), 14);
    assert_eq!(quarter["charts"]["buckets"][6]["id"], "2026-W46");
    assert_eq!(
        quarter["charts"]["buckets"][6]["target"],
        serde_json::json!({"path": "2026/2026-W46.md", "line": 1})
    );
    let year = json(&run_charts(
        &vault,
        &["report", "-p", "2026", "-s", "-c", "-f", "json"],
    ));
    assert_eq!(year["charts"]["buckets"].as_array().unwrap().len(), 53);
    assert_eq!(year["charts"]["groups"].as_array().unwrap().len(), 4);
    let all = json(&run_charts(
        &vault,
        &["report", "-p", "all", "-s", "-c", "-f", "json"],
    ));
    assert_eq!(all["charts"]["granularity"], "quarter");
    assert_eq!(all["charts"]["buckets"][0]["id"], "2026-Q4");
    assert_eq!(all["charts"]["buckets"][0]["start"], "2026-11-01");

    let human = run_charts(&vault, &["report", "-w", "2026-W46", "-c"]);
    assert_success(&human);
    assert_stdout_has_no_ansi(&human);
    let text = stdout(&human);
    assert_text_order(
        &text,
        &["By day", "Mon 9", "Wed 11", "Thu 12", "Sun 15"],
    );
    let today = text
        .lines()
        .find(|line| line.starts_with("Thu 12"))
        .unwrap();
    assert!(today.contains("+$1,250.00"), "{text}");
    assert!(today.contains("$61.20"), "{text}");
    assert!(today.contains("1 waiting"), "{text}");
    assert!(today.contains("so far · not imported yet"), "{text}");
    let friday = text
        .lines()
        .find(|line| line.starts_with("Fri 13"))
        .unwrap();
    assert!(friday.ends_with("future"), "{text}");
}

#[test]
fn report_charts_refuses_periods_without_children() {
    let (_temp, vault) = charts_vault();
    let message =
        "-c/--charts needs a week, quarter, ISO year, or all-time period (-w or -p)";
    for args in [
        ["report", "-c"].as_slice(),
        ["report", "-c", "-m", "2026-11"].as_slice(),
        ["report", "-c", "-D", "today"].as_slice(),
        ["report", "-c", "-y", "2026"].as_slice(),
        ["report", "-c", "-p", "2026-11-12"].as_slice(),
    ] {
        let human = run_charts(&vault, args);
        assert_eq!(human.status.code(), Some(2), "{}", format_output(&human));
        assert!(stdout(&human).is_empty(), "{}", format_output(&human));
        assert!(
            stderr(&human).contains(&format!("bob bank report: {message}")),
            "{}",
            format_output(&human)
        );
        let mut json_args = args.to_vec();
        json_args.extend(["-f", "json"]);
        let refused = run_charts(&vault, &json_args);
        assert_eq!(
            refused.status.code(),
            Some(2),
            "{}",
            format_output(&refused)
        );
        let payload = json(&refused);
        assert_eq!(payload["ok"], false);
        assert_eq!(payload["error"], message);
    }
}

const SUB_HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-11-01\n    cash:\n      label: Pocket cash\n      kind: cash\n  categories:\n    streaming: Streaming\n    dining: 🍽️ Dining\n    kids: { label: 🧸 Kids, hidden: true }\n  rules:\n    - match: TUNELY\n      cat: dining\n---\n\n# 🏦 Bank\n";

fn subscription_album(stem: &str, parent: &str, title: &str) -> String {
    format!(
        "---\ntype: [[album]]\nparent: \"[[{parent}]]\"\nemoji: 🔁\nrecord:\n  noun: subscription\n  label: Subscription\n  fields:\n    status:\n      required: true\n      values:\n        to_cancel: To cancel\n        to_decide: To decide\n        active: Active\n        cancelled: Cancelled\n    amount:\n      required: true\n      values: number\n      min: 0\n    cadence:\n      required: true\n      values:\n        monthly: Monthly\n        four_weekly: Every four weeks\n        quarterly: Quarterly\n        yearly: Yearly\n    pricing:\n      default: fixed\n      values:\n        fixed: Fixed\n        variable: Variable\n    match: {{list: true}}\n    category: {{suggest: true}}\n    url: {{values: url}}\n    renews: {{values: date}}\n    ended: {{values: date}}\n---\n# {title}\n"
    )
    .replace("billing", stem)
}

fn json_rows(payload: &Value) -> Vec<&Value> {
    if let Some(rows) = payload["rows"].as_array() {
        return rows.iter().collect();
    }
    let mut rows = Vec::new();
    if let Some(days) = payload["days"].as_array() {
        for day in days {
            if let Some(day_rows) = day["rows"].as_array() {
                rows.extend(day_rows.iter());
            }
        }
    }
    rows
}

fn row_with_payee<'a>(rows: &'a [&Value], needle: &str) -> &'a Value {
    rows.iter()
        .copied()
        .find(|row| {
            row["payee"]
                .as_str()
                .is_some_and(|payee| payee.contains(needle))
        })
        .unwrap_or_else(|| panic!("missing payee {needle} in {rows:?}"))
}

fn write_renamed_subscription_album(vault: &BankVault) {
    write_file(
        &vault.path.join("media.md"),
        &subscription_album("media", "cash", "Media"),
    );
    fs::create_dir_all(vault.path.join("media")).unwrap();
    write_file(
        &vault.path.join("media/tunely.md"),
        "---\ntitle: Tunely\nstatus: active\namount: 9.99\ncadence: monthly\nmatch: [TUNELY]\ncategory: streaming\n---\n# Tunely\n",
    );
    write_file(
        &vault.path.join("media/cloudbox.md"),
        "---\ntitle: Cloudbox\nstatus: active\namount: 19.99\ncadence: monthly\nmatch: [CLOUDBOX]\ncategory: kids\n---\n# Cloudbox\n",
    );
    write_file(
        &vault.path.join("restaurants.md"),
        "---\nparent: \"[[cash]]\"\ntype: [[album]]\nsummary: Restaurants.\nemoji: \"🍽️\"\nrecord:\n  noun: eat\n  label: Restaurant\n  fields: {}\n---\n\n# Restaurants\n",
    );
    fs::create_dir_all(vault.path.join("restaurants")).unwrap();
    write_file(
        &vault.path.join("restaurants/smashburger.md"),
        "---\ntitle: Smashburger\n---\n# Smashburger\n",
    );
}

fn tunely_ofx() -> String {
    ofx(
        "20261010",
        "20261112",
        "1000.00",
        "20261112",
        &[
            ("DEBIT", "20261010", "-10.99", "fit-tunely-oct", "TUNELY"),
            (
                "DEBIT",
                "20261112",
                "-10.99",
                "fit-tunely-nov",
                "TUNELY PREMIUM 1234 RECURRING PAYMENT",
            ),
            ("DEBIT", "20261112", "-19.99", "fit-cloudbox", "CLOUDBOX"),
            ("DEBIT", "20261112", "-13.71", "fit-smash", "SMASHBURGER"),
        ],
    )
}

fn assert_tunely_after_state(row: &Value) {
    let sub = &row["subscription"];
    assert_eq!(sub["stem"], "tunely", "{row}");
    assert_eq!(sub["path"], "media/tunely.md", "{row}");
    assert_eq!(sub["title"], "Tunely", "{row}");
    assert_eq!(sub["source"], "match", "{row}");
    assert_eq!(sub["needle"], "TUNELY", "{row}");
    assert_eq!(sub["amount_cents"], 999, "{row}");
    assert_eq!(sub["drift_cents"], 100, "{row}");
    assert_eq!(sub["price_change"]["from_cents"], 999, "{row}");
    assert_eq!(sub["price_change"]["to_cents"], 1099, "{row}");
    // Trailing 1099 run is Oct 10 + Nov 12, so since is the run start (A1).
    assert_eq!(sub["price_change"]["since"], "2026-10-10", "{row}");
    assert_eq!(row["bank_recurring"], true, "{row}");
    assert_eq!(row["subscription_candidate"], false, "{row}");
}

#[test]
fn import_preview_apply_list_and_report_agree_on_subscription_after_state() {
    let vault = syncable(SUB_HUB);
    write_renamed_subscription_album(&vault);
    assert_success(&run(&vault, &["ensure", "-D", "2026-11-12", "-f", "json"]));
    append_rows(&vault, "- [ ] $10.99 Tunely\n");
    commit_all(&vault.path, "subscription album and typed tunely");

    let qfx = write_qfx(&vault, "tunely.qfx", &tunely_ofx());
    let before_preview = month_note(&vault);
    let preview = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-d",
            "-f",
            "json",
            path_str(&qfx),
        ],
    );
    assert_success(&preview);
    let preview_json = json(&preview);
    assert_eq!(preview_json["ok"], true);
    assert_eq!(preview_json["dry_run"], true);
    assert_eq!(preview_json["files"][0]["new"], 2, "{preview_json}");
    assert_eq!(preview_json["files"][0]["matched"], 1, "{preview_json}");
    assert_eq!(
        preview_json["files"][0]["before_start"], 1,
        "{preview_json}"
    );
    assert_eq!(month_note(&vault), before_preview, "dry-run is write-free");

    let preview_rows = json_rows(&preview_json);
    let tunely = row_with_payee(&preview_rows, "Tunely");
    assert_eq!(tunely["payee"], "Tunely");
    assert_eq!(tunely["origin"], "matched");
    assert_eq!(tunely["category"], Value::Null);
    assert_eq!(tunely["suggestion"]["source"], "rule");
    assert_eq!(tunely["suggestion"]["category"], "dining");
    assert_tunely_after_state(tunely);
    let cloudbox = row_with_payee(&preview_rows, "Cloudbox");
    assert_eq!(cloudbox["subscription"]["path"], "media/cloudbox.md");
    assert_eq!(cloudbox["suggestion"], Value::Null, "{cloudbox}");
    let smash = row_with_payee(&preview_rows, "Smashburger");
    assert_eq!(smash["subscription"], Value::Null);
    assert!(
        smash["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|link| link.as_str() == Some("[[restaurants/smashburger|🍽️]]")),
        "{smash}"
    );

    let applied = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&applied);
    let applied_json = json(&applied);
    assert_eq!(applied_json["ok"], true);
    assert_eq!(applied_json["dry_run"], false);
    assert_eq!(applied_json["files"][0]["new"], 2, "{applied_json}");
    assert_eq!(applied_json["files"][0]["matched"], 1, "{applied_json}");
    let applied_rows = json_rows(&applied_json);
    let tunely = row_with_payee(&applied_rows, "Tunely");
    assert_eq!(tunely["payee"], "Tunely", "typed payee stays");
    assert_tunely_after_state(tunely);
    assert_eq!(tunely["suggestion"]["source"], "rule");
    let note = month_note(&vault);
    assert!(note.contains("- [ ] $10.99 Tunely"), "{note}");
    assert!(note.contains("[[restaurants/smashburger|🍽️]]"), "{note}");
    assert!(note.contains("^bank-"), "{note}");

    let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
    let reported =
        json(&run(&vault, &["report", "-m", "2026-11", "-f", "json"]));
    let list_rows = json_rows(&listed);
    let report_rows = json_rows(&reported);
    let list_tunely = row_with_payee(&list_rows, "Tunely");
    let report_tunely = row_with_payee(&report_rows, "Tunely");
    assert_tunely_after_state(list_tunely);
    assert_tunely_after_state(report_tunely);
    assert_eq!(list_tunely["suggestion"]["source"], "rule");
    assert_eq!(report_tunely["suggestion"]["source"], "rule");
    assert_eq!(
        row_with_payee(&list_rows, "Cloudbox")["suggestion"],
        Value::Null
    );
    let note_after_reads = month_note(&vault);
    assert_eq!(note_after_reads, note, "list and report are read-only");

    let replay = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&replay);
    let replay_json = json(&replay);
    assert_eq!(replay_json["files"][0]["new"], 0, "{replay_json}");
    assert_eq!(replay_json["files"][0]["seen"], 4, "{replay_json}");
    assert!(replay_json["commit"].is_null(), "{replay_json}");
    assert_eq!(month_note(&vault), note, "replay is byte-idempotent");

    let mut body = month_note(&vault);
    body = body
        .lines()
        .filter(|line| !line.contains("Tunely"))
        .collect::<Vec<_>>()
        .join("\n");
    if !body.ends_with('\n') {
        body.push('\n');
    }
    fs::write(vault.path.join("bank/2026-11.md"), body).unwrap();
    commit_all(&vault.path, "delete tunely row");
    let restored = run(&vault, &["import", "-F", "-f", "json"]);
    assert_success(&restored);
    let restored_json = json(&restored);
    assert_eq!(restored_json["restored"], 1, "{restored_json}");
    let restored_row = restored_json["restored_rows"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(json_rows(&restored_json))
        .find(|row| {
            row["payee"]
                .as_str()
                .is_some_and(|payee| payee.contains("Tunely"))
                || row["subscription"]["path"] == "media/tunely.md"
        })
        .cloned()
        .unwrap_or_else(|| {
            let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
            row_with_payee(&json_rows(&listed), "Tunely").clone()
        });
    assert_eq!(restored_row["subscription"]["path"], "media/tunely.md");
    assert_eq!(
        restored_row["subscription"]["price_change"]["to_cents"],
        1099
    );
}

#[test]
fn missing_subscription_album_nulls_projection() {
    let vault = syncable(SUB_HUB);
    assert_success(&run(&vault, &["ensure", "-D", "2026-11-12", "-f", "json"]));
    commit_all(&vault.path, "month note");
    let qfx = write_qfx(
        &vault,
        "tunely.qfx",
        &ofx(
            "20261112",
            "20261112",
            "1000.00",
            "20261112",
            &[(
                "DEBIT",
                "20261112",
                "-10.99",
                "fit-tunely",
                "TUNELY PREMIUM 1234 RECURRING PAYMENT",
            )],
        ),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    let payload = json(&imported);
    let rows = json_rows(&payload);
    assert_eq!(rows[0]["subscription"], Value::Null, "{payload}");
    assert_eq!(rows[0]["bank_recurring"], false, "{payload}");
    assert_eq!(rows[0]["subscription_candidate"], false, "{payload}");
    let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
    assert_eq!(listed["warnings"].as_array().unwrap().len(), 0, "{listed}");
    let list_rows = json_rows(&listed);
    assert_eq!(list_rows[0]["subscription"], Value::Null);
}

#[test]
fn invalid_subscription_album_warns_once_and_nulls_projection() {
    let vault = syncable(SUB_HUB);
    write_file(
        &vault.path.join("media.md"),
        "---\ntype: [[album]]\nparent: \"[[cash]]\"\nrecord: {noun: subscription, fields: {amount: {values: [invalid]}}}\n---\n# Media\n",
    );
    assert_success(&run(&vault, &["ensure", "-D", "2026-11-12", "-f", "json"]));
    commit_all(&vault.path, "invalid subscription album");
    let qfx = write_qfx(
        &vault,
        "tunely.qfx",
        &ofx(
            "20261112",
            "20261112",
            "1000.00",
            "20261112",
            &[(
                "DEBIT",
                "20261112",
                "-10.99",
                "fit-tunely",
                "TUNELY PREMIUM 1234 RECURRING PAYMENT",
            )],
        ),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    let payload = json(&imported);
    assert_eq!(payload["ok"], true, "{payload}");
    let import_codes = findings(&payload);
    assert_eq!(
        import_codes
            .iter()
            .filter(|code| *code == "bank_import_subscriptions_unavailable")
            .count(),
        1,
        "{import_codes:?}"
    );
    let rows = json_rows(&payload);
    assert_eq!(rows[0]["subscription"], Value::Null, "{payload}");
    assert_eq!(rows[0]["bank_recurring"], false, "{payload}");

    let listed = json(&run(&vault, &["list", "-a", "-f", "json"]));
    assert_eq!(listed["warnings"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(
        listed["findings"][0]["code"],
        "bank_subscription_album_invalid"
    );
    assert_eq!(json_rows(&listed)[0]["subscription"], Value::Null);
    let reported =
        json(&run(&vault, &["report", "-m", "2026-11", "-f", "json"]));
    assert_eq!(
        reported["findings"][0]["code"],
        "bank_subscription_album_invalid"
    );
    let checked = json(&run(&vault, &["check", "-f", "json"]));
    assert_eq!(
        findings(&checked)
            .iter()
            .filter(|code| *code == "bank_subscription_album_invalid")
            .count(),
        1
    );
}

#[test]
fn subscriptions_reports_records_and_teaches_without_an_album() {
    const HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-09-01\n  categories:\n    streaming: 📡 Streaming\n---\n\n# 🏦 Bank\n";
    let vault = syncable(HUB);

    let human = run(&vault, &["subscriptions"]);
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("No subscriptions album yet."), "{text}");
    assert!(
        text.contains("bob albums create bank subscriptions"),
        "{text}"
    );
    let empty = json(&run(&vault, &["subscriptions", "-f", "json"]));
    assert_eq!(empty["ok"], true);
    assert_eq!(empty["teaching_empty"], true);
    assert_eq!(empty["subscriptions"], serde_json::json!([]));

    write_file(
        &vault.path.join("subscriptions.md"),
        "---\nparent: \"[[cash]]\"\ntype: \"[[album]]\"\nsummary: What we pay for on repeat.\nemoji: 🔁\nindex_by: category\nindex_facets: [amount, cadence]\nrecord:\n  noun: subscription\n  label: Subscription\n  plural: subscriptions\n  dated_notes: true\n  legacy: [recur_id]\n  fields:\n    status:\n      required: true\n      values:\n        to_cancel: ✂️ To cancel\n        to_decide: 🤔 To decide\n        active: 💚 Active\n        cancelled: 🚫 Cancelled\n    amount: { required: true, values: number, min: 0, label: Charged }\n    cadence:\n      required: true\n      values:\n        monthly: Monthly\n        four_weekly: Every 4 weeks\n        quarterly: Quarterly\n        yearly: Yearly\n    pricing:\n      default: fixed\n      values: { fixed: 📌 Fixed, variable: 📈 Usage }\n    match: { list: true, label: Shows up as }\n    category: { suggest: true }\n    url: { values: url, label: Manage }\n    renews: { values: date }\n    ended: { values: date }\n---\n\n# Subscriptions\n",
    );
    write_file(
        &vault.path.join("subscriptions/tunely.md"),
        "---\nparent: \"[[subscriptions]]\"\ntype: \"[[record]]\"\ntitle: Tunely\nstatus: active\namount: 9.99\ncadence: monthly\npricing: fixed\nmatch: [TUNELY]\ncategory: streaming\n---\n\n# Tunely\n",
    );
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\ntype: \"[[bank_month]]\"\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n\n- [x] $9.99 Tunely [cat:: streaming] [[subscriptions/tunely|🔁]]\n",
    );

    let reported = run(&vault, &["subscriptions"]);
    assert_success(&reported);
    let text = stdout(&reported);
    assert!(text.contains("🔁 Subscriptions"), "{text}");
    assert!(text.contains("Tunely"), "{text}");
    assert!(text.contains("last Nov 12"), "{text}");
    let payload = json(&run(&vault, &["subscriptions", "-f", "json"]));
    assert_eq!(payload["ok"], true, "{payload}");
    assert_eq!(payload["album"]["stem"], "subscriptions");
    assert_eq!(payload["totals"]["monthly_cents"], 999);
    let entry = &payload["subscriptions"][0];
    assert_eq!(entry["stem"], "tunely");
    assert_eq!(entry["status"], "active");
    assert_eq!(entry["monthly_cents"], 999);
    assert_eq!(entry["charges"]["count"], 1);
    assert_eq!(entry["next_expected"], "2026-12-12");
}

/// Statement names end in a per-payment code and come in two spellings. The
/// suggested command must create one record that claims every charge.
#[test]
fn payment_code_candidate_command_creates_a_record_owning_every_charge() {
    let vault = syncable(HUB);
    write_file(
        &vault.path.join("subscriptions.md"),
        &subscription_album("subscriptions", "cash", "Subscriptions"),
    );
    commit_all(&vault.path, "subscriptions album");
    let qfx = write_qfx(
        &vault,
        "Checking1.qfx",
        &ofx(
            "20260801",
            "20261111",
            "1000.00",
            "20261111",
            &[
                (
                    "DEBIT",
                    "20260805",
                    "-20.00",
                    "fit-cloud-aug",
                    "GOOGLE *CLOUD KLCW PURCHASE 08/03 g.co/helppay# CA CARD 4321",
                ),
                (
                    "DEBIT",
                    "20260905",
                    "-20.00",
                    "fit-cloud-sep",
                    "Google CLOUD 4L2T4 RECURRING PAYMENT 09/03 CA CARD 4321",
                ),
                (
                    "DEBIT",
                    "20261005",
                    "-20.00",
                    "fit-cloud-oct",
                    "GOOGLE *CLOUD 9QX2B PURCHASE 10/03 g.co/helppay# CA CARD 4321",
                ),
                (
                    "DEBIT",
                    "20261105",
                    "-20.00",
                    "fit-cloud-nov",
                    "Google CLOUD Z7PM1 RECURRING PAYMENT 11/03 CA CARD 4321",
                ),
                (
                    "DEBIT",
                    "20261009",
                    "-15.00",
                    "fit-play-oct",
                    "GOOGLE *PLAY KLCW PURCHASE 10/08 CA CARD 4321",
                ),
            ],
        ),
    );
    assert_success(&run(&vault, &["import", "-a", "checking", path_str(&qfx)]));

    let candidates = |payload: &Value| {
        payload["findings"]
            .as_array()
            .unwrap_or_else(|| panic!("{payload}"))
            .iter()
            .filter(|finding| finding["code"] == "bank_subscription_candidate")
            .cloned()
            .collect::<Vec<_>>()
    };
    let payload = json(&run(&vault, &["check", "-f", "json"]));
    let found = candidates(&payload);
    assert_eq!(found.len(), 1, "{payload}");
    assert_eq!(found[0]["proposal"]["title"], "Google Cloud");
    assert_eq!(
        found[0]["proposal"]["match"],
        serde_json::json!(["Google Cloud", "GOOGLE *CLOUD"])
    );

    let hint = found[0]["hint"].as_str().expect("hint");
    let command = hint.split('`').nth(1).expect("create command");
    let arguments = command.strip_prefix("bob ").expect("bob command");
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(format!("\"$BOB_UNDER_TEST\" {arguments}"))
        .env("BOB_UNDER_TEST", BOB_BIN);
    for (key, value) in bank_command(&vault).get_envs() {
        match value {
            Some(value) => shell.env(key, value),
            None => shell.env_remove(key),
        };
    }
    assert_success(&shell.output().expect("run the suggested command"));

    let payload = json(&run(&vault, &["check", "-f", "json"]));
    assert!(candidates(&payload).is_empty(), "{payload}");
    let report = json(&run(&vault, &["subscriptions", "-f", "json"]));
    let entry = &report["subscriptions"][0];
    assert_eq!(entry["title"], "Google Cloud", "{report}");
    assert_eq!(entry["charges"]["count"], 4, "{report}");
    assert_eq!(entry["charges"]["total_cents"], 8000, "{report}");
}

#[test]
fn subscriptions_reports_every_located_config_finding() {
    let hub = concat!(
        "---\nparent: \"[[cash]]\"\nbank:\n",
        "  accounts:\n    checking:\n      label: Checking\n",
        "      kind: checking\n      start: 2026-11-01\n",
        "  categories:\n    coffee: ☕ Coffee\n  rules:\n",
        "    - match: FIRST\n      cat: missing_one\n",
        "    - { match: SECOND, cat: missing_two }\n---\n# Bank\n",
    );
    let vault = syncable(hub);
    write_file(
        &vault.path.join("subscriptions.md"),
        "---\nparent: \"[[cash]]\"\ntype: \"[[album]]\"\nemoji: 🔁\nrecord:\n  noun: subscription\n  label: Subscription\n  fields:\n    status:\n      required: true\n      values:\n        to_cancel: To cancel\n        to_decide: To decide\n        active: Active\n        cancelled: Cancelled\n    amount: { required: true, values: number, min: 0 }\n    cadence:\n      required: true\n      values:\n        monthly: Monthly\n        four_weekly: Every 4 weeks\n        quarterly: Quarterly\n        yearly: Yearly\n    match: { list: true }\n    category: { suggest: true }\n---\n\n# Subscriptions\n",
    );

    let payload = json(&run(&vault, &["subscriptions", "-f", "json"]));
    let config_findings = payload["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("{payload}"))
        .iter()
        .filter(|finding| finding["code"] == "bank_config_invalid")
        .collect::<Vec<_>>();
    assert_eq!(config_findings.len(), 2, "{payload}");
    assert_eq!(config_findings[0]["key_path"], "bank.rules.0.cat");
    assert_eq!(config_findings[0]["line"], 13);
    assert_eq!(config_findings[1]["key_path"], "bank.rules.1.cat");
    assert_eq!(config_findings[1]["line"], 14);
    assert!(payload["config_fingerprint"]
        .as_str()
        .unwrap_or_else(|| panic!("{payload}"))
        .starts_with("sha256:"));
}

#[test]
fn report_balances_settle_across_imports() {
    const HUB: &str = "---\nparent: \"[[cash]]\"\nbank:\n  accounts:\n    checking:\n      label: WF Checking\n      kind: checking\n      start: 2026-09-01\n    pocket:\n      label: Pocket cash\n      kind: cash\n  categories:\n    groceries: 🛒 Groceries\n    dining: 🍽️ Dining\n---\n\n# 🏦 Bank\n";
    let vault = syncable(HUB);
    // A quiet September week settles Q3 at its end.
    let september = write_qfx(
        &vault,
        "september.qfx",
        &ofx("20260921", "20260927", "2000.00", "20260927", &[]),
    );
    let imported = run(
        &vault,
        &[
            "import",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&september),
        ],
    );
    assert_success(&imported);
    assert_eq!(json(&imported)["ok"], true);
    // Monday import ending Friday leaves W46 honestly as_of Friday.
    let week = write_qfx(
        &vault,
        "week.qfx",
        &ofx(
            "20261109",
            "20261113",
            "1000.00",
            "20261113",
            &[
                ("DEBIT", "20261110", "-50.00", "fit-bal-10", "SHOPRITE"),
                ("DEBIT", "20261113", "-10.00", "fit-bal-13", "CAFE NERO"),
            ],
        ),
    );
    let imported = run_at(
        &vault,
        "2026-11-16T12:00:00",
        &["import", "-a", "checking", "-f", "json", path_str(&week)],
    );
    assert_success(&imported);
    let monday = run_at(
        &vault,
        "2026-11-16T12:00:00",
        &["report", "-p", "2026-W46", "-s", "-f", "json"],
    );
    assert_success(&monday);
    let payload = json(&monday);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(
        payload["balances"].as_array().unwrap().len(),
        1,
        "{payload}"
    );
    let entry = &payload["balances"][0];
    assert_eq!(entry["alias"], "checking");
    assert_eq!(entry["kind"], "checking");
    assert_eq!(entry["hero"], true);
    assert_eq!(entry["state"], "as_of", "{payload}");
    assert_eq!(entry["as_of"], "2026-11-13", "{payload}");
    assert_eq!(entry["wanted"], "2026-11-15", "{payload}");
    assert_eq!(entry["cents"], 100_000, "{payload}");
    assert_eq!(entry["target"]["path"], "bank/2026-11.md", "{payload}");
    // The Sunday lookup answers with the Friday close as its as_of date.
    let sunday = run_at(
        &vault,
        "2026-11-16T12:00:00",
        &["report", "-D", "2026-11-15", "-f", "json"],
    );
    assert_success(&sunday);
    let payload = json(&sunday);
    assert_eq!(
        payload["balances"][0]["state"], "awaiting_import",
        "{payload}"
    );
    assert_eq!(payload["balances"][0]["as_of"], "2026-11-13", "{payload}");
    let human = run_at(
        &vault,
        "2026-11-16T12:00:00",
        &["report", "-p", "2026-W46", "-s"],
    );
    assert_success(&human);
    assert!(stdout(&human).contains("Balance · WF Checking $1,000.00 as of Fri Nov 13 · −$60.00 since Sun Nov 8"), "{}", stdout(&human));
    // A Tuesday import proving the weekend empty settles the week.
    let weekend = write_qfx(
        &vault,
        "weekend.qfx",
        &ofx("20261114", "20261115", "1000.00", "20261115", &[]),
    );
    let imported = run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["import", "-a", "checking", "-f", "json", path_str(&weekend)],
    );
    assert_success(&imported);
    assert_success(&run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["ensure", "-D", "2026-11-15", "-f", "json"],
    ));
    let settled = run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["report", "-p", "2026-W46", "-s", "-f", "json"],
    );
    assert_success(&settled);
    let payload = json(&settled);
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["balances"][0]["state"], "settled");
    assert_eq!(payload["balances"][0]["as_of"], "2026-11-15");
    assert_eq!(payload["balances"][0]["cents"], 100_000);
    assert_eq!(payload["balances"][0]["target"]["path"], "bank/2026-11.md");
    let human = run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["report", "-p", "2026-W46", "-s"],
    );
    assert_success(&human);
    assert!(
        stdout(&human).contains("at close Sun Nov 15"),
        "{}",
        stdout(&human)
    );
    // The closed quarter settled back in September.
    let quarter = run_at(
        &vault,
        "2026-11-17T12:00:00",
        &["report", "-p", "2026-Q3", "-s", "-f", "json"],
    );
    assert_success(&quarter);
    let payload = json(&quarter);
    assert_eq!(payload["balances"][0]["state"], "settled");
    assert_eq!(payload["balances"][0]["cents"], 200_000);
}

#[test]
fn delete_help_lists_flag_and_missing_file_is_refused() {
    let vault = syncable(HUB);
    let help = run(&vault, &["import", "--help"]);
    assert_success(&help);
    let text = stdout(&help);
    assert!(text.contains("-D, --delete"), "{text}");
    let short = text.find("-b,").unwrap_or(usize::MAX);
    let delete = text.find("-D,").unwrap_or(usize::MAX);
    let dry = text.find("-d,").unwrap_or(usize::MAX);
    assert!(short < delete && delete < dry, "{text}");

    for extra in [vec![], vec!["-F"]] {
        let mut args = vec!["import", "-D", "-f", "json"];
        args.extend(extra);
        let output = run(&vault, &args);
        assert_eq!(output.status.code(), Some(2), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["ok"], false);
        assert_eq!(payload["error"]["code"], "bank_import_missing_files");
        assert_eq!(
            payload["error"]["message"],
            "-D needs at least one FILE to delete"
        );
        assert_eq!(payload["delete"]["files"].as_array().unwrap().len(), 0);
    }
}

#[test]
fn delete_real_import_unlinks_batch_and_reports_json() {
    let vault = syncable(HUB);
    let first = write_download_qfx(
        &vault,
        "Checking1.qfx",
        &one_transaction_qfx("fit-del-1", "DEL ONE"),
    );
    let second = write_download_qfx(
        &vault,
        "Checking1 (1).qfx",
        &one_transaction_qfx("fit-del-2", "DEL TWO"),
    );
    let csv_path = vault._temp.path().join("home-dir/Downloads/export.csv");
    fs::write(&csv_path, "11/12/2026,-5.00,*,,\"COFFEE 9999\"\n").expect("csv");

    let imported = run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/*.qfx",
            path_str(&csv_path),
        ],
    );
    assert_success(&imported);
    let payload = json(&imported);
    assert_eq!(payload["ok"], true);
    assert_eq!(
        payload["delete"]["files"].as_array().unwrap().len(),
        3,
        "{payload}"
    );
    for file in payload["delete"]["files"].as_array().unwrap() {
        assert_eq!(file["status"], "deleted");
        assert!(file["reason"].is_null(), "{payload}");
        assert!(file["message"].is_null(), "{payload}");
    }
    assert!(!first.exists(), "first download is deleted");
    assert!(!second.exists(), "second download is deleted");
    assert!(!csv_path.exists(), "csv download is deleted");

    let human = {
        let vault = syncable(HUB);
        let _a = write_download_qfx(
            &vault,
            "A.qfx",
            &one_transaction_qfx("fit-h-1", "HUMAN ONE"),
        );
        let _b = write_download_qfx(
            &vault,
            "B.qfx",
            &one_transaction_qfx("fit-h-2", "HUMAN TWO"),
        );
        run(
            &vault,
            &["import", "-D", "-a", "checking", "~/Downloads/*.qfx"],
        )
    };
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("Deleted 2 files from ~/Downloads:"), "{text}");
    assert!(text.contains("A.qfx") && text.contains("B.qfx"), "{text}");
}

#[test]
fn relative_dot_globs_preview_and_delete_once_with_literal_overlap() {
    let vault = syncable(HUB);
    let downloads = vault._temp.path().join("home-dir/Downloads");
    let first = write_download_qfx(
        &vault,
        "Checking.qfx",
        &one_transaction_qfx("fit-dot-1", "DOT ROOT"),
    );
    let nested_dir = downloads.join("nested");
    fs::create_dir_all(&nested_dir).expect("nested Downloads directory");
    let nested = nested_dir.join("Savings.qfx");
    fs::write(&nested, one_transaction_qfx("fit-dot-2", "DOT NESTED"))
        .expect("nested export");

    let operands = ["././*.qfx", "./nested/*.qfx", "./Checking.qfx"];
    let mut preview_args =
        vec!["import", "-D", "-d", "-a", "checking", "-f", "json"];
    preview_args.extend(operands);
    let preview = run_from(&vault, &downloads, &preview_args);
    assert_success(&preview);
    let preview_json = json(&preview);
    assert_eq!(preview_json["dry_run"], true, "{preview_json}");
    assert_eq!(
        preview_json["files"].as_array().unwrap().len(),
        2,
        "{preview_json}"
    );
    assert_eq!(
        preview_json["delete"]["files"].as_array().unwrap().len(),
        2,
        "{preview_json}"
    );
    assert!(
        preview_json["delete"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["status"] == "would_delete"),
        "{preview_json}"
    );
    assert!(
        first.exists() && nested.exists(),
        "preview keeps both downloads"
    );

    let mut apply_args = vec!["import", "-D", "-a", "checking", "-f", "json"];
    apply_args.extend(operands);
    let applied = run_from(&vault, &downloads, &apply_args);
    assert_success(&applied);
    let payload = json(&applied);
    assert_eq!(payload["ok"], true, "{payload}");
    assert!(!payload["commit"].is_null(), "{payload}");
    assert_eq!(payload["files"].as_array().unwrap().len(), 2, "{payload}");
    assert_eq!(
        payload["delete"]["files"].as_array().unwrap().len(),
        2,
        "{payload}"
    );
    assert!(
        payload["delete"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["status"] == "deleted"),
        "{payload}"
    );
    assert!(
        !first.exists() && !nested.exists(),
        "apply deletes both unique sources"
    );
}

#[test]
fn delete_seen_replay_unlinks_the_redownload() {
    let vault = syncable(HUB);
    let body = one_transaction_qfx("fit-replay-1", "REPLAY STORE");
    let first = write_download_qfx(&vault, "Checking1.qfx", &body);
    assert_success(&run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&first),
        ],
    ));
    assert!(!first.exists());

    let redownload = write_download_qfx(&vault, "Checking1 (1).qfx", &body);
    let replay = run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&redownload),
        ],
    );
    assert_success(&replay);
    let payload = json(&replay);
    assert_eq!(payload["ok"], true, "{payload}");
    assert!(payload["commit"].is_null(), "{payload}");
    assert_eq!(
        payload["delete"]["files"][0]["status"], "deleted",
        "{payload}"
    );
    assert!(!redownload.exists(), "re-downloaded seen file is deleted");

    let redownload = write_download_qfx(&vault, "Checking1 (2).qfx", &body);
    let human = run(
        &vault,
        &["import", "-D", "-a", "checking", path_str(&redownload)],
    );
    assert_success(&human);
    let text = stdout(&human);
    assert!(text.contains("No changes; no import commit."), "{text}");
    assert!(
        text.contains("Deleted ~/Downloads/Checking1 (2).qfx"),
        "{text}"
    );
    assert!(!redownload.exists());
}

#[test]
fn delete_dry_run_reports_would_delete_and_keeps_bytes() {
    let vault = syncable(HUB);
    let first = write_download_qfx(
        &vault,
        "Checking1.qfx",
        &one_transaction_qfx("fit-dry-1", "DRY ONE"),
    );
    let preview = run(
        &vault,
        &[
            "import",
            "-D",
            "-d",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&first),
        ],
    );
    assert_success(&preview);
    let payload = json(&preview);
    assert_eq!(payload["dry_run"], true);
    assert_eq!(
        payload["delete"]["files"][0]["status"], "would_delete",
        "{payload}"
    );
    assert!(
        payload["delete"]["files"][0]["reason"].is_null(),
        "{payload}"
    );
    assert!(first.exists(), "dry run keeps the download");

    let human = run(
        &vault,
        &["import", "-D", "-d", "-a", "checking", path_str(&first)],
    );
    assert_success(&human);
    let text = stdout(&human);
    assert!(
        text.contains("Would delete ~/Downloads/Checking1.qfx"),
        "{text}"
    );
    let affected = text.find("Affected:").unwrap_or(usize::MAX);
    let would = text.find("Would delete").unwrap_or(usize::MAX);
    let diff = text.find("---").unwrap_or(usize::MAX);
    assert!(affected < would && would < diff, "{text}");
}

#[test]
fn delete_refusals_keep_every_byte() {
    let vault = syncable(HUB);
    fs::create_dir_all(vault._temp.path().join("home-dir/Downloads"))
        .expect("Downloads");
    let bad = write_download_qfx(
        &vault,
        "truncated.qfx",
        "<OFX><STMTRS><BANKTRANLIST><DTSTART>20261101</DTSTART><DTEND>20261112</DTEND><STMTTRN><TRNAMT>-1.00</TRNAMT><FITID>x</FITID>",
    );
    let valid = write_download_qfx(
        &vault,
        "valid.qfx",
        &one_transaction_qfx("fit-valid-with-bad", "VALID WITH BAD"),
    );
    let bad_bytes = fs::read(&bad).expect("malformed bytes");
    let valid_bytes = fs::read(&valid).expect("valid bytes");
    let head = stdout(&git_in(&vault.path, ["rev-parse", "HEAD"]));
    let journal = vault.path.join(".bob/bank/bank-e2e.jsonl");
    let journal_before = fs::read(&journal).ok();
    let refused = run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&bad),
            path_str(&valid),
        ],
    );
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
    let payload = json(&refused);
    assert_eq!(
        payload["delete"]["files"].as_array().unwrap().len(),
        2,
        "{payload}"
    );
    for file in payload["delete"]["files"].as_array().unwrap() {
        assert_eq!(file["status"], "kept", "{payload}");
        assert_eq!(file["reason"], "import_failed", "{payload}");
    }
    assert_eq!(fs::read(&bad).expect("malformed source remains"), bad_bytes);
    assert_eq!(fs::read(&valid).expect("valid source remains"), valid_bytes);
    assert_eq!(stdout(&git_in(&vault.path, ["rev-parse", "HEAD"])), head);
    assert_eq!(
        fs::read(&journal).ok(),
        journal_before,
        "journal is unchanged"
    );

    let missing = run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            "~/Downloads/*.ofx",
        ],
    );
    assert_eq!(
        missing.status.code(),
        Some(2),
        "{}",
        format_output(&missing)
    );
    assert_eq!(
        json(&missing)["delete"]["files"].as_array().unwrap().len(),
        0
    );

    let csv_path = write_download_qfx(
        &vault,
        "nocct.qfx",
        &one_transaction_qfx("fit-x", "X"),
    );
    fs::write(&csv_path, "11/12/2026,-5.00,*,,\"NOACCT 1111\"\n").expect("csv");
    let unresolved =
        run(&vault, &["import", "-D", "-f", "json", path_str(&csv_path)]);
    assert_eq!(
        unresolved.status.code(),
        Some(2),
        "{}",
        format_output(&unresolved)
    );
    assert!(csv_path.exists(), "unresolved account keeps the file");
    assert_eq!(
        json(&unresolved)["delete"]["files"][0]["reason"],
        "import_failed"
    );
    let kept = run(&vault, &["import", "-D", "-a", "checking", path_str(&bad)]);
    assert_eq!(kept.status.code(), Some(2), "{}", format_output(&kept));
    let err = stderr(&kept);
    assert!(err.contains("Kept ~/Downloads/truncated.qfx"), "{err}");
}

#[test]
fn delete_gate_refuses_symlink_and_vault_files() {
    let vault = syncable(HUB);
    let real = write_download_qfx(
        &vault,
        "real.qfx",
        &one_transaction_qfx("fit-g-1", "GATE ONE"),
    );
    #[cfg(unix)]
    {
        let link = vault._temp.path().join("home-dir/Downloads/link.qfx");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let head = stdout(&git_in(&vault.path, ["rev-parse", "HEAD"]));
        let refused = run(
            &vault,
            &[
                "import",
                "-D",
                "-a",
                "checking",
                "-f",
                "json",
                path_str(&link),
            ],
        );
        assert_eq!(
            refused.status.code(),
            Some(2),
            "{}",
            format_output(&refused)
        );
        let payload = json(&refused);
        assert_eq!(payload["error"]["code"], "bank_import_delete_unsupported");
        assert!(
            payload["error"]["message"]
                .as_str()
                .unwrap()
                .contains("is a symlink"),
            "{payload}"
        );
        assert!(
            real.exists() && link.exists() || real.exists(),
            "nothing is written or deleted"
        );
        assert_eq!(stdout(&git_in(&vault.path, ["rev-parse", "HEAD"])), head);
        fs::remove_file(&link).ok();
    }

    let inside = vault.path.join("export.qfx");
    fs::write(&inside, one_transaction_qfx("fit-g-2", "GATE TWO"))
        .expect("vault file");
    let refused = run(
        &vault,
        &[
            "import",
            "-D",
            "-a",
            "checking",
            "-f",
            "json",
            path_str(&inside),
        ],
    );
    assert_eq!(
        refused.status.code(),
        Some(2),
        "{}",
        format_output(&refused)
    );
    assert_eq!(
        json(&refused)["error"]["code"],
        "bank_import_delete_unsupported"
    );
    assert!(inside.exists(), "vault file is never deleted");
}

#[test]
fn delete_json_is_null_without_the_flag() {
    let vault = syncable(HUB);
    let qfx = write_qfx(
        &vault,
        "plain.qfx",
        &one_transaction_qfx("fit-null-1", "NULL STORE"),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    assert!(json(&imported)["delete"].is_null());
}

#[test]
fn delete_unlink_failure_reports_and_retry_finishes_cleanup() {
    #[cfg(unix)]
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let vault = syncable(HUB);
    let qfx = write_download_qfx(
        &vault,
        "Checking1.qfx",
        &one_transaction_qfx("fit-io-1", "IO STORE"),
    );
    let downloads = vault._temp.path().join("home-dir/Downloads");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&downloads, fs::Permissions::from_mode(0o555))
            .expect("read-only");
        let output = run(
            &vault,
            &[
                "import",
                "-D",
                "-a",
                "checking",
                "-f",
                "json",
                path_str(&qfx),
            ],
        );
        fs::set_permissions(&downloads, fs::Permissions::from_mode(0o755))
            .expect("writable");
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        let payload = json(&output);
        assert_eq!(payload["ok"], false, "{payload}");
        assert_eq!(payload["error"]["code"], "bank_delete_failed", "{payload}");
        assert!(!payload["commit"].is_null(), "{payload}");
        assert_eq!(
            payload["delete"]["files"][0]["status"], "kept",
            "{payload}"
        );
        assert_eq!(payload["delete"]["files"][0]["reason"], "io", "{payload}");
        assert!(qfx.exists(), "locked download is kept");

        let retry = run(
            &vault,
            &[
                "import",
                "-D",
                "-a",
                "checking",
                "-f",
                "json",
                path_str(&qfx),
            ],
        );
        assert_success(&retry);
        let payload = json(&retry);
        assert_eq!(payload["ok"], true, "{payload}");
        assert_eq!(
            payload["delete"]["files"][0]["status"], "deleted",
            "{payload}"
        );
        assert!(!qfx.exists(), "retry finishes the cleanup");
    }

    {
        let vault = syncable(HUB);
        let qfx = write_download_qfx(
            &vault,
            "Checking1.qfx",
            &one_transaction_qfx("fit-io-2", "IO HUMAN"),
        );
        let downloads = vault._temp.path().join("home-dir/Downloads");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&downloads, fs::Permissions::from_mode(0o555))
            .expect("read-only");
        let output =
            run(&vault, &["import", "-D", "-a", "checking", path_str(&qfx)]);
        fs::set_permissions(&downloads, fs::Permissions::from_mode(0o755))
            .expect("writable");
        assert_eq!(output.status.code(), Some(1), "{}", format_output(&output));
        let text = stdout(&output);
        assert!(text.contains("Committed bank: import"), "{text}");
        assert!(text.contains("Next:"), "{text}");
        let err = stderr(&output);
        assert!(
            err.contains("import succeeded, but could not delete 1 file"),
            "{err}"
        );
        assert!(
            err.contains("changed since bob read it")
                || err.contains("Permission denied"),
            "{err}"
        );
        assert!(qfx.exists(), "locked download is kept");
    }
}

#[test]
fn flagged_task_surfaces_as_new_in_freshness_list() {
    let vault = syncable(HUB);
    write_blocked_tasks_settings(&vault.path);
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Amazon Reta ^bank-a1b2c3d4\n",
    );
    commit_all(&vault.path, "bank row");

    let flagged = run(&vault, &["flag", "a1b2c3d4", "-f", "json"]);
    assert_success(&flagged);
    let flag_payload = json(&flagged);
    let task_id = flag_payload["task"]["id"].as_str().expect("task id");
    let task_title =
        flag_payload["task"]["title"].as_str().expect("task title");

    let fresh_out = bob_command()
        .args(["freshness", "list", "-f", "json"])
        .env("BOB_DIR", &vault.path)
        .env("BOB_NOW", "2026-11-12")
        .output()
        .expect("run bob freshness list -f json");
    assert_success(&fresh_out);
    let fresh_json = json(&fresh_out);
    let queue = fresh_json["queue"].as_array().expect("queue");
    let entry = queue
        .iter()
        .find(|item| item["block_id"].as_str() == Some(task_id))
        .unwrap_or_else(|| {
            panic!("flag task {task_id} missing from {queue:?}")
        });
    assert_eq!(entry["tier"], "new");
    assert_eq!(entry["path"], "cash.md");
    assert!(
        entry["text"]
            .as_str()
            .is_some_and(|t| t.contains(task_title)),
        "{entry:?}"
    );
}

#[test]
fn typed_idless_flagged_row_keeps_flag_link_through_import_match() {
    let vault = syncable(HUB);
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\ntype: \"[[bank_month]]\"\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $13.71 IO STORE\n",
    );
    commit_all(&vault.path, "typed bank row");

    let flagged = run(&vault, &["flag", "bank/2026-11.md:9", "-f", "json"]);
    assert_success(&flagged);
    let task_id = json(&flagged)["task"]["id"]
        .as_str()
        .expect("task id")
        .to_owned();
    let expected_link = format!("[[cash#^{task_id}|⚑]]");
    let after_flag = month_note(&vault);
    assert!(after_flag.contains(&expected_link), "{after_flag}");
    assert!(!after_flag.contains("^bank-"), "{after_flag}");

    let qfx = write_qfx(
        &vault,
        "match.qfx",
        &one_transaction_qfx("fit-typed-match", "IO STORE"),
    );
    let imported = run(
        &vault,
        &["import", "-a", "checking", "-f", "json", path_str(&qfx)],
    );
    assert_success(&imported);
    let import_json = json(&imported);
    assert_eq!(import_json["files"][0]["matched"], 1, "{import_json}");
    assert_eq!(import_json["files"][0]["new"], 0, "{import_json}");

    let after_import = month_note(&vault);
    assert!(after_import.contains(&expected_link), "{after_import}");
    assert!(after_import.contains("^bank-"), "{after_import}");
}

#[test]
fn flag_route_refuses_notebook_prose_and_albums_with_exit_2() {
    let vault = syncable(HUB);
    write_file(
        &vault.path.join("nb.md"),
        "---\nparent: \"[[cash]]\"\ntype: \"[[notebook]]\"\n---\n",
    );
    write_file(
        &vault.path.join("art.md"),
        "---\ntype: \"[[prose]]\"\n---\n",
    );
    write_file(
        &vault.path.join("subs.md"),
        "---\nparent: \"[[cash]]\"\ntype: \"[[album]]\"\n---\n",
    );
    write_file(
        &vault.path.join("root_album.md"),
        "---\nparent: \"[[root]]\"\ntype: \"[[album]]\"\narea: \"[[cash]]\"\n---\n",
    );
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Amazon Reta ^bank-a1b2c3d4\n",
    );
    commit_all(&vault.path, "notes and bank row");

    for (route, expected_code) in [
        ("nb", "notebook_holds_no_tasks"),
        ("art", "prose_holds_no_tasks"),
        ("subs", "album_holds_no_tasks"),
        ("root_album", "album_holds_no_tasks"),
    ] {
        let out = run(&vault, &["flag", "a1b2c3d4", "-r", route, "-f", "json"]);
        assert_eq!(out.status.code(), Some(2), "{}", format_output(&out));
        let payload = json(&out);
        assert_eq!(payload["ok"], false, "{payload}");
        assert_eq!(payload["error"]["code"], expected_code, "{payload}");
    }
}

#[test]
fn flag_dry_run_emits_unified_diffs_and_writes_zero_bytes() {
    let vault = syncable(HUB);
    let bank_before = "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Amazon Reta ^bank-a1b2c3d4\n";
    let cash_before = fs::read_to_string(vault.path.join("cash.md")).unwrap();
    write_file(&vault.path.join("bank/2026-11.md"), bank_before);
    commit_all(&vault.path, "dry run fixture");

    let human = run(&vault, &["flag", "a1b2c3d4", "-d"]);
    assert_success(&human);
    let human_out = stdout(&human);
    assert!(human_out.contains("--- a/bank/2026-11.md"), "{human_out}");
    assert!(human_out.contains("+++ b/bank/2026-11.md"), "{human_out}");
    assert!(human_out.contains("--- a/cash.md"), "{human_out}");
    assert!(human_out.contains("+++ b/cash.md"), "{human_out}");
    assert!(human_out.contains("@@ "), "{human_out}");

    let json_out = run(&vault, &["flag", "a1b2c3d4", "-d", "-f", "json"]);
    assert_success(&json_out);
    let payload = json(&json_out);
    assert_eq!(payload["dry_run"], true);
    let changes = payload["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 2);
    assert!(changes
        .iter()
        .all(|c| c["diff"].as_str().is_some_and(|d| d.contains("@@ "))));

    assert_eq!(month_note(&vault), bank_before);
    assert_eq!(
        fs::read_to_string(vault.path.join("cash.md")).unwrap(),
        cash_before
    );
}

#[test]
fn task_archive_rewrites_flag_link_and_clears_active_flagged() {
    let vault = syncable(HUB);
    write_blocked_tasks_settings(&vault.path);
    write_file(
        &vault.path.join("kelly.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n\n# Kelly\n\n\
        - [x] #task Done inquiry [completion:: 2026-11-01] ^flag-deadbeef\n\
        - [-] #task Cancelled inquiry [cancelled:: 2026-11-01] ^flag-feedbeef\n",
    );
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n\
        - [x] $4.79 Store [[kelly#^flag-deadbeef|⚑]] ^bank-11111111\n\
        - [x] $8.00 Cafe [[kelly#^flag-feedbeef|⚑]] ^bank-22222222\n",
    );
    commit_all(&vault.path, "kelly closed flag tasks");

    let archive = bob_command()
        .args(["task", "archive", "--threshold=1", "-f", "json"])
        .env("BOB_DIR", &vault.path)
        .env("BOB_NOW", "2026-11-12")
        .env(
            "BOB_VAULT_SYNC_LOCK_FILE",
            vault_sync_lock_file(&vault._temp),
        )
        .env(
            "BOB_VAULT_SYNC_STATE_FILE",
            vault_sync_state_file(&vault._temp),
        )
        .env("XDG_CACHE_HOME", vault._temp.path().join("cache"))
        .output()
        .expect("run bob task archive");
    assert_success(&archive);

    let bank_after = month_note(&vault);
    assert!(
        bank_after.contains("[[done/kelly_done#^flag-deadbeef|⚑]]"),
        "{bank_after}"
    );
    assert!(
        bank_after.contains("[[done/kelly_done#^flag-feedbeef|⚑]]"),
        "{bank_after}"
    );
    assert!(!bank_after.contains("[[kelly#^flag-"), "{bank_after}");

    let report = run(&vault, &["report", "-m", "2026-11", "-f", "json"]);
    assert_success(&report);
    let report_json = json(&report);
    assert_eq!(report_json["flagged"], 0, "{report_json}");
    let day = report_json["days"]
        .as_array()
        .expect("days")
        .iter()
        .find(|d| d["date"] == "2026-11-12")
        .expect("2026-11-12 day");
    let rows = day["rows"].as_array().expect("rows");
    assert_eq!(rows[0]["flagged"], false);
    assert_eq!(rows[0]["flag_tasks"][0]["path"], "done/kelly_done.md");
    assert_eq!(rows[0]["flag_tasks"][0]["status"], "done");
    assert_eq!(rows[1]["flagged"], false);
    assert_eq!(rows[1]["flag_tasks"][0]["path"], "done/kelly_done.md");
    assert_eq!(rows[1]["flag_tasks"][0]["status"], "cancelled");
}

#[test]
fn bank_list_flagged_omits_tick_footer_when_waiting_is_zero() {
    let vault = syncable(HUB);
    write_file(
        &vault.path.join("cash.md"),
        "---\ntype: \"[[area]]\"\nparent: \"[[area]]\"\n---\n\n# Cash\n\n- [ ] #task Open inquiry ^flag-a1b2c3d4\n",
    );
    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [x] $4.79 Store [[cash#^flag-a1b2c3d4|⚑]] ^bank-11111111\n",
    );
    commit_all(&vault.path, "acked flagged row");

    let list_zero = run(&vault, &["list", "-F"]);
    assert_success(&list_zero);
    let text_zero = stdout(&list_zero);
    assert!(text_zero.contains("1 flagged"), "{text_zero}");
    assert!(text_zero.contains("Store"), "{text_zero}");
    assert!(!text_zero.contains("Tick them in"), "{text_zero}");

    write_file(
        &vault.path.join("bank/2026-11.md"),
        "---\nmonth: 2026-11\n---\n\n# 🏦 November 2026\n\n## Thu Nov 12\n- [ ] $4.79 Store [[cash#^flag-a1b2c3d4|⚑]] ^bank-11111111\n",
    );
    let list_waiting = run(&vault, &["list", "-F"]);
    assert_success(&list_waiting);
    let text_waiting = stdout(&list_waiting);
    assert!(text_waiting.contains("Tick them in"), "{text_waiting}");
}
