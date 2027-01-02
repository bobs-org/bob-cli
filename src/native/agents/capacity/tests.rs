//! Unit tests for `bob agents capacity`: Contract A/B projection, URL
//! validation, cache & lock sharing, backward clock, and text rendering.

mod pick;

use std::{
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Duration as TimeDelta, Utc};
use fs2::FileExt;
use serde_json::Value;

use crate::native::{
    config::AgentMachine, env::TestEnvGuard, pomodoro_homes::Hue,
    style::Styler, test_stub::write_executable_stub,
};

use super::{
    cache::{
        acquire_fetch_lock_with_timeout, cache_path, fmt_fetched_at, is_fresh,
        load_doc, write_doc, CachedMachine, CapacityCacheDoc, FetchLock,
        CACHE_VERSION,
    },
    fetch::{
        capacity_endpoint, fetch_all, split_curl_output, FetchOutcome,
        ENV_CURL_OVERRIDE,
    },
    model::{
        compute_fill, format_units, parse_contract_a, project_machine,
        CapacityWarning, FailureReason, GatewayReading, GatewayState,
        GoodReading, MachineStatus, Tone,
    },
    render::render_text,
};

fn collect_capacity_in(
    dir: &std::path::Path,
    machines: &[AgentMachine],
    refresh: bool,
    clock: impl Fn() -> DateTime<Utc>,
    fetcher: impl Fn(&[AgentMachine]) -> Vec<FetchOutcome>,
) -> super::model::CapacityReport<'static> {
    let snapshot =
        super::collect_capacity_in(dir, machines, refresh, clock, fetcher);
    super::project_report(&snapshot, machines, false, None)
}

fn machine(
    name: &str,
    label: &str,
    color: Hue,
    url: Option<&str>,
) -> AgentMachine {
    AgentMachine {
        name: name.to_owned(),
        hosts: Vec::new(),
        label: label.to_owned(),
        color,
        key: None,
        gateway_url: url.map(str::to_owned),
        capacity_pacing: true,
        sleeps: false,
    }
}

fn ts(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .expect("valid test timestamp")
        .with_timezone(&Utc)
}

fn ok_reading(
    age_seconds: f64,
    used: f64,
    limit: f64,
    free: f64,
    room: u64,
    queued: u64,
) -> GatewayReading {
    GatewayReading {
        state: GatewayState::Ok,
        age_seconds,
        used: Some(used),
        limit: Some(limit),
        free: Some(free),
        room: Some(room),
        queued: Some(queued),
        warnings: Vec::new(),
    }
}

#[test]
fn gateway_url_validation_accepts_https_and_loopback_http_only() {
    assert_eq!(
        capacity_endpoint("https://athena.example.ts.net:8443"),
        Some("https://athena.example.ts.net:8443/api/v1/capacity".to_owned())
    );
    assert_eq!(
        capacity_endpoint("https://athena.example/gateway/"),
        Some("https://athena.example/gateway/api/v1/capacity".to_owned())
    );
    assert_eq!(
        capacity_endpoint("http://127.0.0.1:8787"),
        Some("http://127.0.0.1:8787/api/v1/capacity".to_owned())
    );
    assert_eq!(
        capacity_endpoint("http://localhost:8787/"),
        Some("http://localhost:8787/api/v1/capacity".to_owned())
    );
    assert_eq!(
        capacity_endpoint("http://[::1]:8787/gw"),
        Some("http://[::1]:8787/gw/api/v1/capacity".to_owned())
    );

    for bad in [
        "",
        "http://athena.example:8443",
        "http://10.0.0.5:8443",
        "http://100.64.0.1:8443",
        "ftp://athena.example",
        "file:///etc/passwd",
        "https://user:pass@athena.example",
        "https://athena.example?x=1",
        "https://athena.example#frag",
        "not a url",
    ] {
        assert_eq!(capacity_endpoint(bad), None, "must reject {bad:?}");
    }
}

#[test]
fn contract_a_parser_validates_schema_and_fields() {
    let valid = br#"{
        "schema_version": 1,
        "age_seconds": 6.0,
        "state": "tight",
        "used": 4.25,
        "limit": 5,
        "free": 0.75,
        "room": 0,
        "queued": 0,
        "summary": "0.75 unit free",
        "warnings": [{"code": "low_disk", "message": "disk low"}]
    }"#;
    let parsed = parse_contract_a(valid).expect("valid contract A");
    assert_eq!(parsed.state, GatewayState::Tight);
    assert_eq!(parsed.used, Some(4.25));
    assert_eq!(parsed.limit, Some(5.0));
    assert_eq!(parsed.free, Some(0.75));
    assert_eq!(parsed.room, Some(0));
    assert_eq!(parsed.queued, Some(0));
    assert_eq!(
        parsed.warnings,
        vec![CapacityWarning {
            code: "low_disk".to_owned(),
            message: "disk low".to_owned(),
        }]
    );

    let blocked = br#"{
        "schema_version": 1,
        "age_seconds": 2.0,
        "state": "blocked",
        "used": null,
        "limit": null,
        "free": null,
        "room": null,
        "queued": 1,
        "warnings": []
    }"#;
    let parsed_blocked = parse_contract_a(blocked).expect("valid blocked");
    assert_eq!(parsed_blocked.state, GatewayState::Blocked);
    assert_eq!(parsed_blocked.room, None);
    assert_eq!(parsed_blocked.free, None);
    assert_eq!(parsed_blocked.queued, Some(1));

    // Reject wrong schema version, unknown state, missing required numeric counts.
    for invalid in [
        br#"{"schema_version":2,"age_seconds":1,"state":"ok","used":0,"limit":2,"free":2,"room":2,"queued":0}"#.as_slice(),
        br#"{"schema_version":1,"age_seconds":1,"state":"bogus","used":0,"limit":2,"free":2,"room":2,"queued":0}"#.as_slice(),
        br#"{"schema_version":1,"age_seconds":1,"state":"ok","used":0,"limit":2,"free":2,"room":null,"queued":0}"#.as_slice(),
        br#"not json"#.as_slice(),
    ] {
        assert_eq!(parse_contract_a(invalid), None);
    }
}

#[test]
fn state_table_projection_matches_contract_b_examples() {
    let now = ts("2026-12-28T20:40:06Z");
    let athena = machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    );
    let apollo = machine(
        "apollo",
        "rendezvous server",
        Hue::Orange,
        Some("https://apollo.example"),
    );
    let mac =
        machine("mac", "MacBook", Hue::Green, Some("https://mac.example"));

    // 1. Room for one or more (matches plan's Contract B example).
    let good_room =
        GoodReading::from_gateway(ok_reading(6.0, 6.25, 8.0, 1.75, 1, 2), now)
            .expect("good");
    let row = project_machine(&athena, Some(&good_room), None, now);
    let json: Value = serde_json::to_value(&row).expect("json");
    assert_eq!(json["name"], "athena");
    assert_eq!(json["label"], "home server");
    assert_eq!(json["hue"], "blue");
    assert_eq!(json["status"], "live");
    assert_eq!(json["tone"], "room");
    assert_eq!(json["glance"], "1");
    assert_eq!(json["fill"], 0.22);
    assert_eq!(json["headline"], "1 free");
    assert_eq!(json["detail"], "6.25 of 8 in use · 2 queued");
    assert_eq!(json["note"], Value::Null);
    assert_eq!(json["free_percent"], 22);
    assert_eq!(json["used"], 6.25);
    assert_eq!(json["limit"], 8);
    assert_eq!(json["free"], 1.75);
    assert_eq!(json["room"], 1);
    assert_eq!(json["queued"], 2);
    assert_eq!(json["as_of"], "2026-12-28T20:40:00Z");
    assert_eq!(json["stale_at"], "2026-12-28T20:43:00Z");
    assert_eq!(json["stale"]["tone"], "unknown");
    assert_eq!(json["stale"]["glance"], "–");
    assert_eq!(json["stale"]["fill"], Value::Null);
    assert_eq!(json["stale"]["headline"], "no answer");
    assert_eq!(json["stale"]["detail"], "Last seen 6.25 of 8 in use");

    // 2. Tight (less than one unit free).
    let good_tight = GoodReading::from_gateway(
        GatewayReading {
            state: GatewayState::Tight,
            age_seconds: 1.0,
            used: Some(4.25),
            limit: Some(5.0),
            free: Some(0.75),
            room: Some(0),
            queued: Some(0),
            warnings: Vec::new(),
        },
        now,
    )
    .expect("good");
    let row = project_machine(&apollo, Some(&good_tight), None, now);
    assert_eq!(row.status, MachineStatus::Live);
    assert_eq!(row.tone, Tone::None);
    assert_eq!(row.glance, "0");
    assert_eq!(row.fill, Some(0.15));
    assert_eq!(row.headline, "0 free");
    assert_eq!(row.detail.as_deref(), Some("4.25 of 5 in use"));
    assert_eq!(
        row.note.as_deref(),
        Some("0.75 unit free, so a default agent would queue")
    );

    // 3. Full (0 free).
    let good_full = GoodReading::from_gateway(
        GatewayReading {
            state: GatewayState::Full,
            age_seconds: 1.0,
            used: Some(5.0),
            limit: Some(5.0),
            free: Some(0.0),
            room: Some(0),
            queued: Some(1),
            warnings: Vec::new(),
        },
        now,
    )
    .expect("good");
    let row = project_machine(&apollo, Some(&good_full), None, now);
    assert_eq!(row.tone, Tone::None);
    assert_eq!(row.glance, "0");
    assert_eq!(row.fill, Some(0.0));
    assert_eq!(row.headline, "0 free");
    assert_eq!(row.detail.as_deref(), Some("5 of 5 in use · 1 queued"));
    assert_eq!(row.note, None);

    // 4. Over the limit.
    let good_over = GoodReading::from_gateway(
        GatewayReading {
            state: GatewayState::Over,
            age_seconds: 1.0,
            used: Some(6.5),
            limit: Some(5.0),
            free: Some(-1.5),
            room: Some(0),
            queued: Some(0),
            warnings: Vec::new(),
        },
        now,
    )
    .expect("good");
    let row = project_machine(&apollo, Some(&good_over), None, now);
    assert_eq!(row.tone, Tone::None);
    assert_eq!(row.glance, "0");
    assert_eq!(row.fill, Some(0.0));
    assert_eq!(row.headline, "0 free");
    assert_eq!(row.detail.as_deref(), Some("6.5 of 5 in use"));
    assert_eq!(row.note.as_deref(), Some("Over by 1.5"));

    // 5. Blocked (invalid accounting).
    let good_blocked = GoodReading::from_gateway(
        GatewayReading {
            state: GatewayState::Blocked,
            age_seconds: 2.0,
            used: None,
            limit: None,
            free: None,
            room: None,
            queued: Some(0),
            warnings: Vec::new(),
        },
        now,
    )
    .expect("good");
    let row = project_machine(&mac, Some(&good_blocked), None, now);
    assert_eq!(row.status, MachineStatus::Live);
    assert_eq!(row.tone, Tone::Blocked);
    assert_eq!(row.glance, "!");
    assert_eq!(row.fill, None);
    assert_eq!(row.headline, "blocked");
    assert_eq!(row.detail, None);
    assert_eq!(row.note.as_deref(), Some("New agents are blocked"));
    assert_eq!(row.stale.detail.as_deref(), Some("Last seen blocked"));

    // 6. Unknown notes for each error kind.
    for (reason, expected_note) in [
        (FailureReason::Http404, Some("Update SASE on athena")),
        (
            FailureReason::Http503,
            Some("SASE's scheduler on athena is not reporting"),
        ),
        (
            FailureReason::Http401,
            Some("athena does not accept this login"),
        ),
        (
            FailureReason::NoGatewayUrl,
            Some("No gateway_url for athena in agents.machines"),
        ),
        (FailureReason::Unreachable, None),
    ] {
        let row = project_machine(&athena, None, Some(reason), now);
        assert_eq!(row.status, MachineStatus::Unavailable);
        assert_eq!(row.tone, Tone::Unknown);
        assert_eq!(row.glance, "–");
        assert_eq!(row.fill, None);
        assert_eq!(row.headline, "no answer");
        assert_eq!(row.detail, None);
        assert_eq!(row.note.as_deref(), expected_note);
    }
}

#[test]
fn failed_fetch_inside_and_after_three_minutes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let machines = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let t0 = ts("2026-12-28T20:40:06Z");

    // Initial live reading (as_of = 20:40:00Z, stale_at = 20:43:00Z).
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || t0,
        |_| {
            vec![FetchOutcome::Reading(ok_reading(
                6.0, 6.25, 8.0, 1.75, 1, 2,
            ))]
        },
    );
    assert_eq!(report.machines[0].status, MachineStatus::Live);
    assert_eq!(report.machines[0].headline, "1 free");

    // Failed fetch 60 seconds later (inside 3 minutes): changes nothing!
    let t1 = t0 + TimeDelta::seconds(60);
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        true,
        || t1,
        |_| vec![FetchOutcome::Failed(FailureReason::Unreachable)],
    );
    assert_eq!(report.machines[0].status, MachineStatus::Live);
    assert_eq!(report.machines[0].tone, Tone::Room);
    assert_eq!(report.machines[0].glance, "1");
    assert_eq!(report.machines[0].headline, "1 free");
    assert_eq!(report.machines[0].note, None);

    // Failed fetch at exact stale_at (20:43:00Z): flips to stale/unknown.
    let t2 = ts("2026-12-28T20:43:00Z");
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        true,
        || t2,
        |_| vec![FetchOutcome::Failed(FailureReason::Http503)],
    );
    assert_eq!(report.machines[0].status, MachineStatus::Stale);
    assert_eq!(report.machines[0].tone, Tone::Unknown);
    assert_eq!(report.machines[0].glance, "–");
    assert_eq!(report.machines[0].fill, None);
    assert_eq!(report.machines[0].headline, "no answer");
    assert_eq!(
        report.machines[0].detail.as_deref(),
        Some("Last seen 6.25 of 8 in use")
    );
    assert_eq!(
        report.machines[0].note.as_deref(),
        Some("SASE's scheduler on athena is not reporting")
    );
    assert_eq!(report.machines[0].room, None);
    assert_eq!(report.machines[0].free, None);
}

#[test]
fn gateway_with_already_old_file_renders_stale_immediately() {
    let dir = tempfile::tempdir().expect("tempdir");
    let machines = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let now = ts("2026-12-28T20:40:06Z");

    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || now,
        |_| {
            vec![FetchOutcome::Reading(ok_reading(
                240.0, 2.0, 8.0, 6.0, 6, 0,
            ))]
        },
    );
    let row = &report.machines[0];
    assert_eq!(row.status, MachineStatus::Stale);
    assert_eq!(row.tone, Tone::Unknown);
    assert_eq!(row.glance, "–");
    assert_eq!(row.fill, None);
    assert_eq!(row.headline, "no answer");
    assert_eq!(row.detail.as_deref(), Some("Last seen 2 of 8 in use"));
    assert_eq!(row.as_of.as_deref(), Some("2026-12-28T20:36:06Z"));
    assert_eq!(row.stale_at.as_deref(), Some("2026-12-28T20:39:06Z"));
    assert_eq!(row.room, None);
}

#[test]
fn cache_freshness_refresh_config_drift_and_damage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let machines = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let t0 = ts("2026-12-28T20:40:00Z");
    let calls = AtomicUsize::new(0);

    // 1. Cold cache fetches once and writes private 0600 file.
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || t0,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Reading(ok_reading(0.0, 1.0, 8.0, 7.0, 7, 0))]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(report.machines[0].glance, "7");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(cache_path(dir.path()))
            .expect("stat capacity.json")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 2. 19 seconds later without -r: served from cache (no fetch).
    let t_fresh = t0 + TimeDelta::seconds(19);
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || t_fresh,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Reading(ok_reading(0.0, 2.0, 8.0, 6.0, 6, 0))]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(report.machines[0].glance, "7");

    // 3. With -r at 19s: ignores 20-second window and fetches.
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        true,
        || t_fresh,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Reading(ok_reading(0.0, 3.0, 8.0, 5.0, 5, 0))]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(report.machines[0].glance, "5");

    // 4. Changing URL drops old reading and fetches fresh.
    let changed_url = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena-new.example"),
    )];
    let report = collect_capacity_in(
        dir.path(),
        &changed_url,
        false,
        || t_fresh,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Failed(FailureReason::Unreachable)]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    // Old reading from the old URL was dropped, not kept as live fallback!
    assert_eq!(report.machines[0].status, MachineStatus::Unavailable);
    assert_eq!(report.machines[0].detail, None);

    // 5. Damaged cache file is ignored and replaced cleanly.
    fs::write(cache_path(dir.path()), "{corrupt json").expect("write corrupt");
    assert!(load_doc(dir.path()).is_none());
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || t_fresh,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Reading(ok_reading(0.0, 0.0, 8.0, 8.0, 8, 0))]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(report.machines[0].glance, "8");
    assert!(load_doc(dir.path()).is_some());
}

#[test]
fn clock_moving_backward_invalidates_freshness_and_never_trusts_future_reading()
{
    let dir = tempfile::tempdir().expect("tempdir");
    let machines = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let future = ts("2026-12-28T21:00:00Z");
    let earlier = ts("2026-12-28T20:55:00Z");

    // Write cache at 21:00:00Z.
    let _ = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || future,
        |_| vec![FetchOutcome::Reading(ok_reading(0.0, 1.0, 8.0, 7.0, 7, 0))],
    );

    // At 20:55:00Z (clock moved back), cache is NOT fresh.
    let doc = load_doc(dir.path()).expect("cached doc");
    assert!(!is_fresh(&doc, &machines, earlier));

    // If fetch fails when clock moved back, future reading MUST NOT look live!
    let calls = AtomicUsize::new(0);
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || earlier,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Failed(FailureReason::Unreachable)]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(report.machines[0].status, MachineStatus::Stale);
    assert_eq!(report.machines[0].tone, Tone::Unknown);
    assert_eq!(report.machines[0].glance, "–");
    assert_eq!(report.machines[0].headline, "no answer");

    // When fetch succeeds at the earlier clock, it replaces the future reading!
    let report = collect_capacity_in(
        dir.path(),
        &machines,
        true,
        || earlier,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            vec![FetchOutcome::Reading(ok_reading(5.0, 2.0, 8.0, 6.0, 6, 0))]
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(report.machines[0].status, MachineStatus::Live);
    assert_eq!(report.machines[0].tone, Tone::Room);
    assert_eq!(report.machines[0].glance, "6");
    assert_eq!(
        report.machines[0].as_of.as_deref(),
        Some("2026-12-28T20:54:55Z")
    );
}

#[test]
fn concurrent_callers_share_one_fetch_even_with_refresh() {
    let dir = tempfile::tempdir().expect("tempdir");
    let machines = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let now = ts("2026-12-28T20:40:00Z");

    // Seed an existing fresh cache so both -r callers actually want a refresh.
    write_doc(
        dir.path(),
        &CapacityCacheDoc {
            cache_version: CACHE_VERSION,
            generation: 1,
            fetched_at: Some(fmt_fetched_at(now)),
            machines: vec![CachedMachine {
                name: "athena".to_owned(),
                gateway_url: Some("https://athena.example".to_owned()),
                last_good: GoodReading::from_gateway(
                    ok_reading(0.0, 7.0, 8.0, 1.0, 1, 0),
                    now,
                ),
                last_error: None,
            }],
        },
    )
    .expect("seed cache");

    let fetch_count = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Barrier::new(2));
    let dir_path = dir.path().to_path_buf();

    let results = thread::scope(|scope| {
        let dir1 = dir_path.clone();
        let m1 = machines.clone();
        let fc1 = Arc::clone(&fetch_count);
        let b1 = Arc::clone(&entered);
        let h1 = scope.spawn(move || {
            collect_capacity_in(
                &dir1,
                &m1,
                true,
                || now,
                |_| {
                    fc1.fetch_add(1, Ordering::SeqCst);
                    b1.wait();
                    thread::sleep(Duration::from_millis(120));
                    vec![FetchOutcome::Reading(ok_reading(
                        0.0, 3.0, 8.0, 5.0, 5, 0,
                    ))]
                },
            )
        });

        let dir2 = dir_path.clone();
        let m2 = machines.clone();
        let fc2 = Arc::clone(&fetch_count);
        let b2 = Arc::clone(&entered);
        let h2 = scope.spawn(move || {
            // Wait until thread 1 holds the lock and is inside fetcher().
            b2.wait();
            collect_capacity_in(
                &dir2,
                &m2,
                true,
                || now,
                |_| {
                    fc2.fetch_add(1, Ordering::SeqCst);
                    vec![FetchOutcome::Reading(ok_reading(
                        0.0, 4.0, 8.0, 4.0, 4, 0,
                    ))]
                },
            )
        });

        (h1.join().expect("t1"), h2.join().expect("t2"))
    });

    assert_eq!(
        fetch_count.load(Ordering::SeqCst),
        1,
        "two concurrent -r callers must share one fetch"
    );
    assert_eq!(results.0.machines[0].glance, "5");
    assert_eq!(results.1.machines[0].glance, "5");
}

#[test]
fn lock_timeout_is_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let lock_file =
        crate::native::env::create_state_lock_file(dir.path(), "capacity.lock")
            .expect("create lock");
    lock_file.lock_exclusive().expect("hold lock");

    let started = Instant::now();
    let lock =
        acquire_fetch_lock_with_timeout(dir.path(), Duration::from_millis(60));
    let elapsed = started.elapsed();
    assert!(matches!(lock, FetchLock::TimedOut));
    assert!(elapsed >= Duration::from_millis(50));
    assert!(elapsed < Duration::from_secs(1));
}

#[test]
fn empty_and_single_machine_lists_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let now = ts("2026-12-28T20:40:00Z");
    let empty = collect_capacity_in(
        dir.path(),
        &[],
        false,
        || now,
        |_| panic!("must not fetch with no machines"),
    );
    assert!(empty.ok);
    assert_eq!(empty.schema_version, 1);
    assert!(empty.machines.is_empty());

    let single = vec![machine(
        "athena",
        "home server",
        Hue::Blue,
        Some("https://athena.example"),
    )];
    let report = collect_capacity_in(
        dir.path(),
        &single,
        false,
        || now,
        |_| vec![FetchOutcome::Reading(ok_reading(0.0, 0.0, 4.0, 4.0, 4, 0))],
    );
    assert_eq!(report.machines.len(), 1);
    assert_eq!(report.machines[0].name, "athena");
    assert_eq!(report.machines[0].glance, "4");
}

#[test]
fn split_curl_output_handles_body_and_empty_body() {
    let (body, code) = split_curl_output(b"{\"ok\":true}\n200\n").expect("200");
    assert_eq!(body, b"{\"ok\":true}");
    assert_eq!(code, 200);

    let (body, code) =
        split_curl_output(b"{\"ok\":true}\n\n200\n").expect("trailing nl");
    assert_eq!(body, b"{\"ok\":true}\n");
    assert_eq!(code, 200);

    let (body, code) = split_curl_output(b"\n401\n").expect("empty 401");
    assert!(body.is_empty());
    assert_eq!(code, 401);

    assert_eq!(split_curl_output(b"200\n"), None);
    assert_eq!(split_curl_output(b"body\n000\n"), None);
}

#[test]
fn fetch_all_runs_in_parallel_and_handles_http_codes_and_timeouts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stub = dir.path().join("fake-curl.sh");
    let script = r#"#!/bin/sh
url=""
for arg in "$@"; do
  url="$arg"
done
case "$url" in
  *"athena.example"*)
    printf '{"schema_version":1,"age_seconds":2,"state":"ok","used":2,"limit":8,"free":6,"room":6,"queued":0,"warnings":[]}\n200\n'
    ;;
  *"apollo.example"*)
    printf '{"error":"unauthorized"}\n401\n'
    ;;
  *"old.example"*)
    printf '{"error":"not_found"}\n404\n'
    ;;
  *"sched.example"*)
    printf '{"error":"capacity_unavailable"}\n503\n'
    ;;
  *"redirect.example"*)
    printf '\n302\n'
    ;;
  *"dead.example"*)
    sleep 10
    ;;
  *)
    exit 7
    ;;
esac
"#;
    write_executable_stub(&stub, script);

    let _guard =
        TestEnvGuard::set(&[(ENV_CURL_OVERRIDE, Some(stub.as_os_str()))]);

    let machines = vec![
        machine("athena", "home", Hue::Blue, Some("https://athena.example")),
        machine(
            "apollo",
            "rendezvous",
            Hue::Orange,
            Some("https://apollo.example"),
        ),
        machine("old", "legacy", Hue::Yellow, Some("https://old.example")),
        machine("sched", "stopped", Hue::Aqua, Some("https://sched.example")),
        machine(
            "redir",
            "redir",
            Hue::Magenta,
            Some("https://redirect.example"),
        ),
        machine("dead", "hung", Hue::Red, Some("https://dead.example")),
        machine("nourl", "none", Hue::Green, None),
        machine("badurl", "bad", Hue::Violet, Some("http://athena.example")),
    ];

    let started = Instant::now();
    let outcomes = fetch_all(&machines);
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(2500),
        "parallel fetch with a dead machine must finish under 2.5s; took {elapsed:?}"
    );
    assert_eq!(outcomes.len(), 8);
    assert!(
        matches!(outcomes[0], FetchOutcome::Reading(ref r) if r.room == Some(6))
    );
    assert_eq!(outcomes[1], FetchOutcome::Failed(FailureReason::Http401));
    assert_eq!(outcomes[2], FetchOutcome::Failed(FailureReason::Http404));
    assert_eq!(outcomes[3], FetchOutcome::Failed(FailureReason::Http503));
    assert_eq!(
        outcomes[4],
        FetchOutcome::Failed(FailureReason::Unreachable)
    );
    assert_eq!(
        outcomes[5],
        FetchOutcome::Failed(FailureReason::Unreachable)
    );
    assert_eq!(
        outcomes[6],
        FetchOutcome::Failed(FailureReason::NoGatewayUrl)
    );
    assert_eq!(
        outcomes[7],
        FetchOutcome::Failed(FailureReason::InvalidGatewayUrl)
    );
}

#[test]
fn text_output_renders_clearly_with_and_without_color() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut machines = vec![
        machine(
            "athena",
            "home server",
            Hue::Blue,
            Some("https://athena.example"),
        ),
        machine(
            "apollo",
            "rendezvous",
            Hue::Orange,
            Some("https://apollo.example"),
        ),
        machine("mac", "MacBook", Hue::Green, Some("https://mac.example")),
    ];
    let now = ts("2026-12-28T20:40:06Z");
    let mut report = collect_capacity_in(
        dir.path(),
        &machines,
        false,
        || now,
        |_| {
            vec![
                FetchOutcome::Reading(ok_reading(6.0, 6.25, 8.0, 1.75, 1, 2)),
                FetchOutcome::Reading(GatewayReading {
                    state: GatewayState::Blocked,
                    age_seconds: 1.0,
                    used: None,
                    limit: None,
                    free: None,
                    room: None,
                    queued: Some(0),
                    warnings: Vec::new(),
                }),
                FetchOutcome::Failed(FailureReason::Http404),
            ]
        },
    );

    let plain = render_text(&report, &Styler::plain());
    assert!(
        !plain.contains('\u{1b}'),
        "plain text must contain no ANSI:\n{plain}"
    );
    assert!(
        plain.contains("athena")
            && plain.contains("1 free")
            && plain.contains("6.25 of 8 in use · 2 queued"),
        "{plain}"
    );
    assert!(
        plain.contains("apollo")
            && plain.contains("blocked")
            && plain.contains("New agents are blocked"),
        "{plain}"
    );
    assert!(
        plain.contains("mac")
            && plain.contains("no answer")
            && plain.contains("Update SASE on mac"),
        "{plain}"
    );

    let colored = render_text(&report, &Styler::colored());
    assert!(
        colored.contains("\u{1b}[38;5;33m"),
        "athena blue hue missing:\n{colored}"
    );
    assert!(
        colored.contains("\u{1b}[38;5;208m"),
        "apollo orange hue missing:\n{colored}"
    );
    assert!(
        colored.contains("\u{1b}[38;5;28m"),
        "mac green hue missing:\n{colored}"
    );
    machines[2].capacity_pacing = false;
    report.machines[2].note_auto(&machines[2], None);
    let paced = render_text(&report, &Styler::colored());
    assert!(
        paced.ends_with("\u{1b}[2m · not automatic\u{1b}[0m\n"),
        "{paced}"
    );
}

#[test]
fn free_percent_needs_a_live_unblocked_reading_with_a_limit() {
    let now = ts("2026-12-28T20:40:06Z");
    let athena = machine("athena", "home", Hue::Blue, None);
    let percent = |reading: GatewayReading| {
        let good = GoodReading::from_gateway(reading, now).expect("good");
        project_machine(&athena, Some(&good), None, now).free_percent
    };
    for (used, limit, free, room, expected) in [
        (21.0, 32.0, 11.0, 11, Some(34)),
        (4.25, 5.0, 0.75, 0, Some(15)),
        (5.0, 5.0, 0.0, 0, Some(0)),
        (6.5, 5.0, -1.5, 0, Some(0)),
        (0.0, 4.0, 4.0, 4, Some(100)),
        // Only an idle machine is 100% free and only a full one 0%.
        (0.3, 100.0, 99.7, 99, Some(99)),
        (99.9, 100.0, 0.1, 0, Some(1)),
        // Free room beyond the limit is still all of it.
        (0.0, 4.0, 6.0, 6, Some(100)),
        (0.0, 0.0, 0.0, 0, None),
    ] {
        assert_eq!(
            percent(ok_reading(1.0, used, limit, free, room, 0)),
            expected,
            "{free} free of {limit}"
        );
    }
    assert_eq!(
        percent(ok_reading(180.0, 1.0, 4.0, 3.0, 3, 0)),
        None,
        "stale"
    );
    let mut blocked = ok_reading(1.0, 1.0, 4.0, 3.0, 3, 0);
    blocked.state = GatewayState::Blocked;
    assert_eq!(percent(blocked), None);
    assert_eq!(project_machine(&athena, None, None, now).free_percent, None);
}

#[test]
fn auto_note_says_why_a_usable_looking_machine_is_skipped() {
    let now = ts("2026-12-28T20:40:06Z");
    let allowed = machine("athena", "home", Hue::Blue, None);
    let mut excluded = machine("hypnos", "laptop", Hue::Green, None);
    excluded.capacity_pacing = false;
    let failed = Some(FailureReason::Unreachable);
    let live = ok_reading(1.0, 1.0, 4.0, 3.0, 3, 0);
    let mut blocked = live.clone();
    blocked.state = GatewayState::Blocked;
    let stale = ok_reading(180.0, 1.0, 4.0, 3.0, 3, 0);
    let not_automatic = Some("not automatic");
    for (machine, reading, error, note, stale_note) in [
        (&allowed, Some(&live), None, None, None),
        (
            &allowed,
            Some(&live),
            failed,
            Some("last check failed"),
            None,
        ),
        (&allowed, Some(&blocked), failed, None, None),
        (&allowed, Some(&stale), failed, None, None),
        (&allowed, None, failed, None, None),
        (&excluded, Some(&live), None, not_automatic, not_automatic),
        (&excluded, Some(&live), failed, not_automatic, not_automatic),
        (&excluded, None, failed, not_automatic, not_automatic),
    ] {
        let good = reading.map(|reading| {
            GoodReading::from_gateway(reading.clone(), now).expect("good")
        });
        let mut row = project_machine(machine, good.as_ref(), error, now);
        assert_eq!(row.auto_note, None, "nothing without capacity pacing");
        row.note_auto(machine, error);
        assert_eq!(row.auto_note, note, "{reading:?} {error:?}");
        assert_eq!(row.stale.auto_note, stale_note, "{reading:?} {error:?}");
        let json = serde_json::to_value(&row).expect("json");
        assert_eq!(json.get("auto_note").is_some(), note.is_some());
        assert_eq!(
            json["stale"].get("auto_note").is_some(),
            stale_note.is_some()
        );
    }
}

#[test]
fn fill_and_unit_formatting_cover_edge_values() {
    assert_eq!(compute_fill(1.75, 8.0), 0.22);
    assert_eq!(compute_fill(0.75, 5.0), 0.15);
    assert_eq!(compute_fill(0.01, 100.0), 0.01);
    assert_eq!(compute_fill(0.0, 5.0), 0.0);
    assert_eq!(compute_fill(-1.5, 5.0), 0.0);
    assert_eq!(compute_fill(10.0, 5.0), 1.0);
    assert_eq!(compute_fill(1.0, 0.0), 0.0);

    assert_eq!(format_units(6.25), "6.25");
    assert_eq!(format_units(8.0), "8");
    assert_eq!(format_units(0.0), "0");
    assert_eq!(format_units(-0.0), "0");
    assert_eq!(format_units(1.5), "1.5");
    assert_eq!(format_units(0.75), "0.75");
    assert_eq!(format_units(2.9999999999), "3");
}
