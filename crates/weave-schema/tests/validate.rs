use weave_schema::{Scenario, Severity, validate};

const EXAMPLE: &str = include_str!("../../../examples/example-com.scenario.json");

#[test]
fn example_is_valid_and_round_trips() {
    let s = Scenario::from_json(EXAMPLE).unwrap();
    assert!(validate(&s).is_empty(), "{:?}", validate(&s));
    let again = Scenario::from_json(&s.to_json()).unwrap();
    assert_eq!(s, again);
}

fn errors(json: &str) -> Vec<String> {
    let s = Scenario::from_json(json).unwrap();
    validate(&s)
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| i.message)
        .collect()
}

#[test]
fn reports_broken_edges_unknown_types_and_missing_params() {
    let json = r#"{
      "formatVersion": 1, "name": "bad", "start": "a",
      "steps": [
        { "id": "a", "type": "browser.navigate", "params": {}, "next": "zz" },
        { "id": "a", "type": "nope.step" }
      ]
    }"#;
    let errs = errors(json);
    assert!(
        errs.iter().any(|e| e.contains("unknown step 'zz'")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|e| e.contains("duplicate step id")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|e| e.contains("unknown step type")),
        "{errs:?}"
    );
    assert!(
        errs.iter()
            .any(|e| e.contains("missing required param 'url'")),
        "{errs:?}"
    );
}

#[test]
fn rejects_unknown_fields_and_future_versions() {
    let unknown = r#"{"formatVersion":1,"name":"x","start":"a","steps":[],"bogus":1}"#;
    assert!(Scenario::from_json(unknown).is_err());
    let future = r#"{"formatVersion":99,"name":"x","start":"a","steps":[]}"#;
    assert!(Scenario::from_json(future).is_err());
}

#[test]
fn flags_unreachable_steps() {
    let json = r#"{
      "formatVersion": 1, "name": "x", "start": "a",
      "steps": [
        { "id": "a", "type": "flow.end" },
        { "id": "b", "type": "flow.end" }
      ]
    }"#;
    let s = Scenario::from_json(json).unwrap();
    let issues = validate(&s);
    assert!(
        issues
            .iter()
            .any(|i| i.step.as_deref() == Some("b") && i.severity == Severity::Warning)
    );
}

#[test]
fn schema_generates() {
    assert!(weave_schema::scenario_json_schema().contains("formatVersion"));
    assert!(weave_schema::profile_json_schema().contains("fingerprint"));
}

#[test]
fn published_profile_schema_matches_runtime() {
    let parse = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    assert_eq!(
        parse(include_str!("../../../schema/profile.schema.json")),
        parse(&weave_schema::profile_json_schema())
    );
}
