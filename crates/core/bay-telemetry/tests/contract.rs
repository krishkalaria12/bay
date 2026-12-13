//! Both ends of the wire run the same malicious and obsolete inputs.
use bay_telemetry::sanitize::clean_properties;
use serde_json::{Value, json};

#[test]
fn shared_property_contract() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("hostile.json")).unwrap();
    for case in cases {
        let event = case["event"].as_str().unwrap();
        let filtered = clean_properties(event, &case["input"]).unwrap_or_else(|| json!({}));
        assert_eq!(filtered, case["expected"], "{event}");
    }
}
