//! Synthetic input for the local Worker integration test. Never reads a real profile.
use bay_telemetry::{Client, crash, ids, keys};
use serde_json::json;

fn main() {
    let now: f64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let id = |n| ids::uuid(now, [n; 16]);
    let mut client = Client::read(None, None);
    client.start_session(id(1), now);
    client.set_sharing(true, id(2), now);
    let cases = [
        (
            "app_launched",
            json!({"previous_session":"none","link_only_startup":true}),
        ),
        (
            "usage_counts",
            json!({"tabs_opened":3,"url":"https://private.invalid"}),
        ),
        ("perf_summary", json!({"journey_switch_under_17":2})),
        (
            "$exception",
            crash::exception(
                "panic",
                &[json!({"image_uuid":id(9).to_uppercase(),"offset":123})],
            ),
        ),
        ("app_freeze", json!({"freeze_ms":600,"activity":"forced"})),
        (
            "app_session_ended",
            json!({"duration_minutes":7,"terminated":true}),
        ),
    ];
    for (index, (event, props)) in cases.into_iter().enumerate() {
        assert!(client.record(event, props, id(10 + index as u8), now));
    }
    let (choice, queue) = client.documents();
    let mut client = Client::read(Some(&choice), Some(&queue));
    client.flush(now);
    let resource = json!({"service.name":"bay-desktop","$environment":"test","$app_version":"1.7.0",
        "channel":"nightly","$os":"macOS","arch":"arm64","$geoip_disable":true});
    let delivery = client.prepare(now, &resource).unwrap();
    println!("{}", json!({"key":keys::DESKTOP,"body":delivery.body}));
}
