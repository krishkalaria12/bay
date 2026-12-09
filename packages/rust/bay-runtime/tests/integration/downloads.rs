//! What a download row says (components/downloads/DownloadRow.tsx).

use bay_runtime::downloads::{
    download_status, format_bytes, format_duration, matching, parse_download, progress,
};
use serde_json::json;

#[test]
fn sizes_and_times_read_as_the_app_writes_them() {
    assert_eq!(format_bytes(0.), "0 B");
    assert_eq!(format_bytes(999.), "999 B");
    assert_eq!(format_bytes(1500.), "1.5 KB");
    assert_eq!(format_bytes(15_300_000.), "15 MB");
    assert_eq!(format_bytes(-1.), "");
    assert_eq!(format_duration(0.2), "1 sec left");
    assert_eq!(format_duration(150.), "3 min left");
    assert_eq!(format_duration(7200.), "2 hr left");
}

#[test]
fn a_reported_download_reads_its_state() {
    let d = parse_download(
        &json!({"id": "7", "url": "https://x.example/a.zip", "filename": "a.zip", "path": "/tmp/a.zip", "state": "downloading",
                 "paused": false, "received": 500_000, "total": 2_000_000, "speed": 250_000, "mimeType": "application/zip"}),
        "",
    )
    .unwrap();
    assert_eq!(d.profile.as_deref(), Some(""));
    assert_eq!(
        download_status(&d, true),
        "500 KB of 2.0 MB, 250 KB/s \u{2014} 6 sec left"
    );
    assert!((progress(&d) - 0.25).abs() < 1e-9);
    let paused = bay_state::model::Download {
        paused: Some(true),
        ..d.clone()
    };
    assert_eq!(
        download_status(&paused, true),
        "500 KB of 2.0 MB \u{2014} Paused"
    );
    let done = bay_state::model::Download {
        state: "finished".into(),
        ..d.clone()
    };
    assert_eq!(download_status(&done, true), "2.0 MB");
    assert_eq!(download_status(&done, false), "Deleted");
    let failed = bay_state::model::Download {
        state: "failed".into(),
        ..d.clone()
    };
    assert_eq!(download_status(&failed, true), "Failed to Download");
    assert_eq!(matching(&[&d], "zip").len(), 1);
    assert!(matching(&[&d], "pdf").is_empty());
    assert!(parse_download(&json!({"id": ""}), "").is_none());
}

#[test]
fn the_panel_filters_by_kind_and_picks_the_return_action() {
    use bay_runtime::downloads::{Filter, Primary, kind_of, primary_of, shown_in};
    let make = |name: &str, mime: &str, state: &str| {
        parse_download(&json!({"id": name, "url": format!("https://x.example/{name}"), "filename": name, "path": format!("/tmp/{name}"),
                                "state": state, "mimeType": mime}), "").unwrap()
    };
    let photo = make("a.bin", "image/png", "finished");
    let zip = make("b.ZIP", "application/octet-stream", "finished");
    let running = make("c.mp3", "", "downloading");
    assert_eq!(kind_of(&photo), Some(Filter::Images));
    assert_eq!(kind_of(&zip), Some(Filter::Archives));
    assert_eq!(kind_of(&running), Some(Filter::Audio));
    let all = [&photo, &zip, &running];
    assert_eq!(shown_in(&all, "", Filter::All).len(), 3);
    assert_eq!(shown_in(&all, "", Filter::Archives)[0].id, "b.ZIP");
    assert!(shown_in(&all, "zzz", Filter::All).is_empty());
    assert_eq!(primary_of(None, false), Primary::Folder);
    assert_eq!(primary_of(Some(&running), true), Primary::Pause);
    assert_eq!(primary_of(Some(&zip), true), Primary::Open);
    assert_eq!(primary_of(Some(&zip), false), Primary::Remove);
}
