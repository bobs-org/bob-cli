//! Check request discovery in isolated processes, where cache write
//! admission cannot be held by another test's completion or vault lock.
use std::{fs, path::Path};

use serde_json::{json, Value};

mod support;

use support::vault_cache::{assert_same_output, Harness};

#[test]
fn fenced_request_facts_are_rebuilt_and_match_warm_and_uncached_scans() {
    let harness = Harness::new();
    let note = harness.write(
        "work.md",
        concat!(
            "- [ ] #task Owner ^owner\n",
            "  ```sase\n  - ```\n",
            "  - [ ] #task Trap #agent [id:: fake__id] ^next\n",
            "- [?] #task Next #agent_plan [dependsOn:: fake__id] ^next\n",
            "  ~~~text\n  - [ ] Fake req\n  ~~~\n",
            "  - [ ] Real req\n",
        ),
    );
    harness.age_file(&note);
    let scan = |bypass| {
        let output = harness.run(
            Path::new(env!("CARGO_BIN_EXE_bob")),
            &["agents", "requests", "-f", "json"],
            bypass,
        );
        assert!(output.status.success(), "{output:?}");
        output
    };
    let cold = scan(false);
    let data: Value = serde_json::from_slice(&cold.stdout).unwrap();
    assert_eq!(data["count"], 1);
    assert_eq!(data["requests"][0]["locator"], "work.md#^next");
    assert_eq!(data["requests"][0]["blocked_reason"], "unknown");
    let cache = harness.cache_file("agent_requests");
    let current = harness.read_envelope(&cache);
    assert_eq!(current["namespace_schema"], 4);
    assert_eq!(
        current["files"]["work.md"]["facts"][0],
        json!({"tagged": true, "ids": []}),
    );
    assert_same_output(&cold, &scan(false));
    assert_same_output(&cold, &scan(true));

    // A valid negative sentinel proves a warm scan uses the cached facts.
    // Changing just the schema or just the input must invalidate it.
    let mut stale = current.clone();
    stale["files"]["work.md"]["facts"][0]["tagged"] = json!(false);
    fs::write(&cache, serde_json::to_vec(&stale).unwrap()).unwrap();
    let warm: Value = serde_json::from_slice(&scan(false).stdout).unwrap();
    assert_eq!(warm["count"], 0);
    assert_same_output(&cold, &scan(true));
    assert_eq!(harness.read_envelope(&cache), stale);
    for (field, value) in [
        ("namespace_schema", json!(1)),
        ("input_sha256", json!("0".repeat(64))),
    ] {
        let mut previous = stale.clone();
        previous[field] = value;
        fs::write(&cache, serde_json::to_vec(&previous).unwrap()).unwrap();
        assert_same_output(&cold, &scan(false));
        assert_eq!(harness.read_envelope(&cache), current);
    }
}
