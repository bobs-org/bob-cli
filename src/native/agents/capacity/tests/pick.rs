//! Automatic selection uses the same projected readings as the capacity table.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};

use super::{
    machine, ok_reading, ts, CapacityCacheDoc, FailureReason, FetchOutcome,
    GatewayReading, GatewayState, Hue,
};
use crate::native::{
    agents::capacity::{
        merge_fetch_results,
        pick::{pick_machine, PickReason, PickRefusal},
        project_report, CapacitySnapshot,
    },
    config::{agents::CapacityPacing, AgentsConfig, MachinesPin, WriterPin},
};

fn now() -> DateTime<Utc> {
    ts("2026-12-31T12:00:00Z")
}

fn config() -> AgentsConfig {
    let mut laptop = machine("hypnos", "Laptop", Hue::Green, None);
    laptop.capacity_pacing = false;
    AgentsConfig {
        capacity_pacing: CapacityPacing::On,
        writer: WriterPin::Host("Athena".into()),
        machines: MachinesPin::Configured(vec![
            machine("apollo", "Server", Hue::Orange, None),
            machine("athena", "Home", Hue::Blue, None),
            laptop,
        ]),
        ..AgentsConfig::default()
    }
}

fn readings(
    apollo: GatewayReading,
    athena: GatewayReading,
) -> CapacityCacheDoc {
    let laptop = ok_reading(0.0, 0.0, 4.0, 4.0, 4, 0);
    merge_fetch_results(
        None,
        config().machines.configured().unwrap(),
        [apollo, athena, laptop].map(FetchOutcome::Reading).into(),
        now(),
    )
}

#[test]
fn most_free_as_a_share_of_limit_among_allowed_machines_with_room() {
    let config = config();
    let mut doc = readings(
        ok_reading(0.0, 12.0, 20.0, 8.0, 8, 3),
        ok_reading(0.0, 25.0, 32.0, 7.0, 7, 7),
    );
    let none = HashMap::new();
    let pick = pick_machine(&config, &doc, now(), &none).unwrap();
    assert_eq!(pick.machine.name, "apollo");
    assert_eq!(pick.reason, PickReason::Room);
    assert_eq!(pick.summary(true), "auto · 40% free");
    assert_eq!(pick.summary(false), pick.summary(true));

    // A longer queue changes nothing while a default agent still fits.
    doc.machines[0].last_good.as_mut().unwrap().queued = Some(50);
    let promised = HashMap::from([("apollo".into(), 3)]);
    let pick = pick_machine(&config, &doc, now(), &promised).unwrap();
    assert_eq!(pick.machine.name, "apollo");
    assert_eq!(pick.summary(true), "auto · 25% free");
    let promised = HashMap::from([("apollo".into(), 4)]);
    let pick = pick_machine(&config, &doc, now(), &promised).unwrap();
    assert_eq!(pick.machine.name, "athena");
    assert_eq!(pick.summary(true), "auto · 22% free");
}

#[test]
fn a_whole_agent_must_fit_even_if_the_fraction_is_higher() {
    let config = config();
    let doc = readings(
        ok_reading(0.0, 3.0, 4.0, 1.0, 1, 0),
        ok_reading(0.0, 1.25, 2.0, 0.75, 0, 0),
    );
    let pick = pick_machine(&config, &doc, now(), &HashMap::new()).unwrap();
    assert_eq!(pick.machine.name, "apollo");
    assert_eq!(pick.reason, PickReason::Room);

    let promised = HashMap::from([("apollo".into(), 1)]);
    let pick = pick_machine(&config, &doc, now(), &promised).unwrap();
    assert_eq!(pick.reason, PickReason::Queue);
    assert_eq!(pick.machine.name, "athena");
}

#[test]
fn only_exact_ties_use_the_default_then_config_order() {
    let mut config = config();
    let doc = readings(
        ok_reading(0.0, 59.75, 100.0, 40.25, 40, 0),
        ok_reading(0.0, 6.0, 10.0, 4.0, 4, 0),
    );
    let none = HashMap::new();
    // Both gauges round to 40%.
    let pick = pick_machine(&config, &doc, now(), &none).unwrap();
    assert_eq!(pick.machine.name, "apollo");

    let doc = readings(
        ok_reading(0.0, 12.0, 20.0, 8.0, 8, 0),
        ok_reading(0.0, 6.0, 10.0, 4.0, 4, 0),
    );
    let pick = pick_machine(&config, &doc, now(), &none).unwrap();
    assert_eq!(pick.machine.name, "athena");
    config.writer = WriterPin::Unset;
    let pick = pick_machine(&config, &doc, now(), &none).unwrap();
    assert_eq!(pick.machine.name, "apollo");
}

#[test]
fn full_machines_compare_used_promised_and_queued_relative_to_limit() {
    let config = config();
    let doc = readings(
        ok_reading(0.0, 20.0, 20.0, 0.0, 0, 3),
        ok_reading(0.0, 5.0, 5.0, 0.0, 0, 1),
    );
    let pick = pick_machine(&config, &doc, now(), &HashMap::new()).unwrap();
    assert_eq!(pick.machine.name, "apollo");
    assert_eq!(pick.reason, PickReason::Queue);
    assert_eq!(pick.summary(false), "auto · all full, shortest line");

    // A promise makes it a tie. The default wins.
    let promised = HashMap::from([("apollo".into(), 1)]);
    let pick = pick_machine(&config, &doc, now(), &promised).unwrap();
    assert_eq!(pick.machine.name, "athena");
}

#[test]
fn unusable_readings_lose_even_to_a_full_machine() {
    let config = config();
    let full = ok_reading(0.0, 8.0, 8.0, 0.0, 0, 1);
    let free = ok_reading(0.0, 0.0, 8.0, 8.0, 8, 0);
    let mut blocked = free.clone();
    blocked.state = GatewayState::Blocked;
    let mut failed = readings(full.clone(), free.clone());
    failed.machines[1].last_error = Some(FailureReason::Unreachable);
    let mut moved = readings(full.clone(), free);
    moved.machines[1].gateway_url = Some("https://old.example".into());
    for doc in [
        failed,
        moved,
        readings(full.clone(), blocked),
        readings(full.clone(), ok_reading(180.0, 0.0, 8.0, 8.0, 8, 0)),
        readings(full, ok_reading(0.0, 0.0, 0.0, 0.0, 0, 0)),
    ] {
        let pick = pick_machine(&config, &doc, now(), &HashMap::new()).unwrap();
        assert_eq!(pick.machine.name, "apollo", "{doc:?}");
        assert_eq!(pick.reason, PickReason::Queue);
    }
}

#[test]
fn unchecked_prefers_the_allowed_default_then_the_first_allowed_row() {
    let mut config = config();
    let free = ok_reading(0.0, 0.0, 8.0, 8.0, 8, 0);
    let doc = readings(free.clone(), free);
    let later = now() + Duration::seconds(180);
    let none = HashMap::new();
    let pick = pick_machine(&config, &doc, later, &none).unwrap();
    assert_eq!(pick.machine.name, "athena");
    assert_eq!(pick.reason, PickReason::Unchecked);
    assert_eq!(pick.summary(true), "auto · checks again when you save");
    assert_eq!(pick.summary(false), "auto · couldn't check capacity");

    for writer in [WriterPin::Host("hypnos".into()), WriterPin::Unset] {
        config.writer = writer;
        let pick = pick_machine(&config, &doc, later, &none).unwrap();
        assert_eq!(pick.machine.name, "apollo");
    }
}

#[test]
fn a_room_pick_reads_like_its_own_row() {
    let config = config();
    for (used, limit, free, percent) in [
        (7.0, 8.0, 1.0, 13),
        (0.3, 100.0, 99.7, 99),
        (13.0, 20.0, 7.0, 35),
    ] {
        let doc = readings(
            ok_reading(0.0, used, limit, free, free as u64, 0),
            ok_reading(0.0, 8.0, 8.0, 0.0, 0, 0),
        );
        let snapshot = CapacitySnapshot { doc, now: now() };
        let pick = pick_machine(&config, &snapshot.doc, now(), &HashMap::new())
            .unwrap();
        assert_eq!(pick.summary(false), format!("auto · {percent}% free"));
        let machines = config.machines.configured().unwrap();
        let report =
            project_report(&snapshot, machines, true, Some(pick.clone()));
        assert_eq!(report.machines[0].name, pick.machine.name);
        assert_eq!(report.machines[0].free_percent, Some(percent));
    }
}

#[test]
fn each_reason_has_its_own_note_and_deadline() {
    let config = config();
    let json = |doc: &CapacityCacheDoc, at| {
        let pick = pick_machine(&config, doc, at, &HashMap::new()).unwrap();
        serde_json::to_value(&pick).expect("json")
    };
    // The picked reading is 30 seconds old and the other one 90.
    let full = ok_reading(90.0, 8.0, 8.0, 0.0, 0, 9);
    let doc = readings(ok_reading(30.0, 12.0, 20.0, 8.0, 8, 0), full.clone());
    assert_eq!(
        json(&doc, now()),
        serde_json::json!({
            "machine": "apollo", "reason": "room",
            "summary": "auto · 40% free", "note": null,
            "stale_at": "2026-12-31T12:02:30Z",
        })
    );
    let doc = readings(ok_reading(30.0, 20.0, 20.0, 0.0, 0, 1), full);
    assert_eq!(
        json(&doc, now()),
        serde_json::json!({
            "machine": "apollo", "reason": "queue",
            "summary": "auto · all full, shortest line",
            "note": "all full, shortest line",
            "stale_at": "2026-12-31T12:02:30Z",
        })
    );
    // athena's number has a minute left, but the fallback does not rest on it.
    let free = ok_reading(120.0, 0.0, 8.0, 8.0, 8, 0);
    let mut doc = readings(free.clone(), free);
    for machine in &mut doc.machines {
        machine.last_error = Some(FailureReason::Unreachable);
    }
    let at = now() + Duration::milliseconds(700);
    assert_eq!(
        json(&doc, at),
        serde_json::json!({
            "machine": "athena", "reason": "unchecked",
            "summary": "auto · couldn't check capacity",
            "note": "couldn't check capacity",
            "stale_at": "2026-12-31T12:03:00Z",
        })
    );
}

#[test]
fn off_invalid_and_all_excluded_give_distinct_refusals() {
    let mut config = config();
    let doc = CapacityCacheDoc::default();
    let refusal = |settings: &AgentsConfig| {
        pick_machine(settings, &doc, now(), &HashMap::new())
            .unwrap_err()
            .to_string()
    };
    config.capacity_pacing = CapacityPacing::Off;
    assert_eq!(
        pick_machine(&config, &doc, now(), &HashMap::new()),
        Err(PickRefusal::Off)
    );
    assert!(refusal(&config).contains("agents.capacity_pacing"));
    config.capacity_pacing = CapacityPacing::Invalid("bad switch".into());
    assert_eq!(refusal(&config), "bad switch");
    config.capacity_pacing = CapacityPacing::On;
    if let MachinesPin::Configured(rows) = &mut config.machines {
        for row in rows {
            row.capacity_pacing = false;
        }
    }
    assert_eq!(
        pick_machine(&config, &doc, now(), &HashMap::new()),
        Err(PickRefusal::AllExcluded)
    );
    assert!(refusal(&config).contains("agents.machines"));
}
