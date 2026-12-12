//! Exercise the actual child wire and the desktop's portable browser actions together.
use bay_plugins::capabilities::CapabilityKind;
use bay_runtime::{
    plugin_browser::{self, Mutation},
    plugin_install::{self, ReviewDecision},
    plugin_policy,
    plugin_process::{HostEvent, PluginHost},
};
use bay_state::{
    Browser,
    store::{CreateWindow, resolve_typed},
};
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn approved_organizer_restores_layout_observes_events_and_stops() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Plugins");
    let approvals = tmp.path().join("PluginApprovals");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/plugins/organizer");
    let manifest = plugin_install::prepare(&root, &approvals, &source)
        .unwrap()
        .activate(&root, &approvals, ReviewDecision::Approved)
        .unwrap();
    let package = plugin_install::executable(&root, &approvals, &manifest).unwrap();
    let entry = plugin_install::portable_entry(&root, &approvals, &package).unwrap();
    let mut b = Browser::new(resolve_typed);
    b.create_window(CreateWindow {
        url: Some("https://example.org".into()),
        ..Default::default()
    });
    let scope = plugin_browser::scope(&b).unwrap();
    plugin_browser::mutate(&mut b,json!({"windowId":scope.0,"profileId":scope.1,"action":"open","url":"https://example.com","background":true})).unwrap();
    let (host, events) =
        PluginHost::spawn(Path::new(env!("CARGO_BIN_EXE_bay")), 7, &entry).unwrap();
    let receive = |b: &mut Browser, expected: u64| {
        loop {
            match events.recv_blocking().unwrap() {
                HostEvent::Call {
                    turn,
                    method,
                    args,
                    reply,
                } => {
                    assert!(host.is_current(&turn));
                    assert_eq!(turn.id, expected);
                    assert!(plugin_install::still_approved(&approvals, &package));
                    let result = match method.as_str() {
                        "hooks.register" => {
                            assert!(plugin_policy::named(
                                &manifest,
                                CapabilityKind::HooksRegister,
                                args["name"].as_str().unwrap()
                            ));
                            Value::Null
                        }
                        "events.subscribe" => {
                            assert_eq!(args["name"], "browser.changed");
                            Value::Null
                        }
                        "browser.snapshot" => {
                            assert!(plugin_policy::browser(
                                &manifest,
                                CapabilityKind::BrowserRead,
                                &scope
                            ));
                            plugin_browser::snapshot(b).unwrap()
                        }
                        "browser.mutate" => {
                            assert!(turn.user_activation);
                            assert!(plugin_policy::browser(
                                &manifest,
                                CapabilityKind::BrowserMutate,
                                &scope
                            ));
                            let Mutation::Applied(id) = plugin_browser::mutate(b, args).unwrap()
                            else {
                                panic!("unexpected close")
                            };
                            json!({"id":id})
                        }
                        _ => panic!("unexpected {method}"),
                    };
                    reply.respond(Ok(result));
                }
                HostEvent::Done {
                    turn,
                    error,
                    logs,
                    result,
                    ..
                } => {
                    assert_eq!(turn.id, expected);
                    assert_eq!(error, None);
                    break (result, logs);
                }
                HostEvent::Failed { error, .. } => panic!("{error}"),
            }
        }
    };
    receive(&mut b, 0);
    let command = |b: &mut Browser, id: &str| {
        let n = host
            .send(json!({"kind":"command","id":id,"args":{}}), true)
            .unwrap();
        receive(b, n).0
    };
    let first = command(&mut b, "restore");
    let ids = command(&mut b, "save");
    assert_eq!(ids.as_array().unwrap().len(), 2);
    b.separate_split(first["id"].as_str().unwrap());
    assert!(b.splits.is_empty());
    command(&mut b, "restore");
    let snapshot = plugin_browser::snapshot(&b).unwrap();
    assert_eq!(snapshot["splits"][0]["tabIds"], ids);
    let n = host
        .send(
            json!({"kind":"event","event":{"name":"browser.changed","cursor":"epoch:2"}}),
            false,
        )
        .unwrap();
    assert_eq!(receive(&mut b, n).1, ["Layout changed epoch:2"]);
    host.stop();
    assert!(
        host.send(json!({"kind":"command","id":"restore"}), true)
            .is_err()
    );
    assert!(events.recv_blocking().is_err());
}
