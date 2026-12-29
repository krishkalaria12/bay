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
    store::{CreateWindow, NewTab, resolve_typed},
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
    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    b.create_window(CreateWindow {
        url: Some("https://example.org".into()),
        ..Default::default()
    });
    let scope = plugin_browser::scope(&b).unwrap();
    plugin_browser::mutate(&mut b,json!({"windowId":scope.0,"profileId":scope.1,"action":"open","url":"https://example.com","background":true})).unwrap();
    // Start subscribed above the snapshot limit, then exercise ordinary commands
    // with the same two original tabs after the extra tabs are gone.
    let mut large = b.clone();
    for i in 2..2000 {
        large
            .new_tab(
                &scope.0,
                NewTab {
                    url: Some(format!("https://example.org/{i}")),
                    index: Some(i),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    assert!(
        plugin_browser::snapshot(&large)
            .unwrap_err()
            .contains("message limit")
    );
    let baseline = std::cell::Cell::new(None);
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
                            assert!(plugin_policy::browser(
                                &manifest,
                                CapabilityKind::BrowserRead,
                                &scope
                            ));
                            assert_eq!(plugin_browser::scope(b).unwrap(), scope);
                            baseline.set(Some(plugin_browser::change_fingerprint(b).unwrap()));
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
    receive(&mut large, 0);
    let last = large
        .list_ids(&large.windows[&scope.0].space_id)
        .last()
        .unwrap()
        .clone();
    let mut journal = plugin_policy::Journal::new("epoch".into());
    let mut previous = baseline.get().unwrap();
    for i in 1..=2 {
        large.tabs[&last].title = format!("Updated {i}");
        let hash = plugin_browser::change_fingerprint(&large).unwrap();
        assert_ne!(hash, previous);
        previous = hash;
        assert!(plugin_install::still_approved(&approvals, &package));
        let n = host
            .send(json!({"kind":"event","event":journal.changed()}), false)
            .unwrap();
        assert_eq!(
            receive(&mut large, n).1,
            [format!("Layout changed epoch:{i}")]
        );
    }
    assert_eq!(
        journal.since(Some("epoch:1"))["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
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
    host.stop();
    assert!(
        host.send(json!({"kind":"command","id":"restore"}), true)
            .is_err()
    );
    assert!(events.recv_blocking().is_err());
}

#[test]
fn isolated_workers_accept_json_but_cannot_invoke_their_parents_apis() {
    let manifest = bay_plugins::manifest::check(
        &json!({
            "id":"worker-test","name":"Workers","version":"1","manifestVersion":2,"apiVersion":1,
            "capabilities":[{"kind":"workers","scope":{"type":"named","name":"compute"}}]
        })
        .to_string(),
    )
    .unwrap();
    let tasks = bay_runtime::plugin_tasks::Tasks::new(env!("CARGO_BIN_EXE_bay").into());
    let run = |source: &str| {
        tasks.call(
            &manifest,
            "workers.run",
            json!({"name":"compute","source":source,"input":[1,2,3]}),
        )
    };
    assert_eq!(
        run("async values => values.map(x => x * 2)").unwrap(),
        json!([2, 4, 6])
    );
    assert_eq!(
        run("() => bay.settings.get()").unwrap_err(),
        "Workers cannot call host APIs"
    );
    assert!(run("() => 'a'.repeat(65537)").is_err());
    assert!(run("() => { while(true){} }").is_err());
    assert_eq!(run("x=>x.length").unwrap(), 3);
    assert_eq!(tasks.counts(), (0, 0));
    tasks.stop();
    assert!(run("() => true").is_err());
}

#[test]
fn timer_dispatches_without_activation_and_the_worker_result_round_trips() {
    let exe = Path::new(env!("CARGO_BIN_EXE_bay"));
    let manifest = bay_plugins::manifest::check(
        &json!({
            "id":"timer-test","name":"Timers","version":"1","manifestVersion":2,"apiVersion":1,
            "capabilities":[
                {"kind":"timers","scope":{"type":"named","name":"refresh"}},
                {"kind":"workers","scope":{"type":"named","name":"compute"}}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let tasks = bay_runtime::plugin_tasks::Tasks::new(exe.to_owned());
    let (host, events) = PluginHost::spawn(
        exe,
        1,
        r#"
        bay.timers.on(async ({name, id}) => {
          const value = await bay.workers.run({name:'compute', source:'x => x * 2', input:21});
          console.log(name, id, value);
        });
        await bay.timers.set({name:'refresh',ms:10});
    "#,
    )
    .unwrap();
    let receive = |expected| loop {
        match events.recv_blocking().unwrap() {
            HostEvent::Call {
                turn,
                method,
                args,
                reply,
            } => {
                assert_eq!(turn.id, expected);
                assert!(!turn.user_activation);
                assert!(host.is_current(&turn));
                reply.respond(tasks.call(&manifest, &method, args));
            }
            HostEvent::Done {
                turn, error, logs, ..
            } => {
                assert_eq!(turn.id, expected);
                assert_eq!(error, None);
                break logs;
            }
            HostEvent::Failed { error, .. } => panic!("{error}"),
        }
    };
    assert!(receive(0).is_empty());
    let timer = tasks.events().recv_blocking().unwrap();
    let n = host
        .send(json!({"kind":"event","event":timer}), false)
        .unwrap();
    assert_eq!(receive(n), ["refresh 1 42"]);
    tasks.stop();
    host.stop();
}

#[test]
fn stopping_tasks_cancels_a_worker_without_waiting_for_its_result() {
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    let manifest = bay_plugins::manifest::check(
        &json!({
            "id":"worker-stop","name":"Stop","version":"1","manifestVersion":2,"apiVersion":1,
            "capabilities":[{"kind":"workers","scope":{"type":"named","name":"compute"}}]
        })
        .to_string(),
    )
    .unwrap();
    let tasks = Arc::new(bay_runtime::plugin_tasks::Tasks::new(
        env!("CARGO_BIN_EXE_bay").into(),
    ));
    let background = tasks.clone();
    let worker = thread::spawn(move || {
        background.call(
            &manifest,
            "workers.run",
            json!({"name":"compute","source":"() => { while (true) {} }"}),
        )
    });
    let until = Instant::now() + Duration::from_secs(2);
    while tasks.counts().1 == 0 && Instant::now() < until && !worker.is_finished() {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(tasks.counts().1, 1);
    tasks.stop();
    assert_eq!(worker.join().unwrap().unwrap_err(), "Plugin tasks stopped");
    assert_eq!(tasks.counts(), (0, 0));
}

#[cfg(unix)]
#[test]
fn approved_local_stream_runs_across_turns_and_cancels() {
    use bay_runtime::plugin_resources::Resources;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Plugins");
    let approvals = tmp.path().join("PluginApprovals");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/plugins/local-tool");
    let candidate = plugin_install::prepare(&root, &approvals, &source).unwrap();
    assert!(candidate.diff().added.contains("process.trust.v1"));
    let manifest = candidate
        .activate(&root, &approvals, ReviewDecision::Approved)
        .unwrap();
    let package = plugin_install::executable(&root, &approvals, &manifest).unwrap();
    let entry = plugin_install::portable_entry(&root, &approvals, &package).unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_bay"));
    let (host, events) = PluginHost::spawn(exe, 8, &entry).unwrap();
    let resources = Resources::new(
        manifest,
        "default",
        tmp.path().join("PluginData"),
        exe.into(),
    );
    let receive = || loop {
        match events.recv_blocking().unwrap() {
            HostEvent::Call {
                turn,
                method,
                args,
                reply,
            } => {
                assert!(host.is_current(&turn));
                assert!(plugin_install::still_approved(&approvals, &package));
                reply.respond(resources.call(&method, args, turn.user_activation));
            }
            HostEvent::Done { error, logs, .. } => {
                assert_eq!(error, None);
                break logs;
            }
            HostEvent::Failed { error, .. } => panic!("{error}"),
        }
    };
    let command = |id: &str| {
        host.send(json!({"kind":"command","id":id}), true).unwrap();
        receive()
    };
    let tick = || {
        let timer = resources.tasks.events();
        let start = std::time::Instant::now();
        let event = loop {
            if let Ok(event) = timer.try_recv() {
                break event;
            }
            assert!(start.elapsed().as_secs() < 3, "timer did not fire");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        host.send(json!({"kind":"event","event":event}), false)
            .unwrap();
        receive()
    };
    receive();
    command("start");
    assert_eq!(tick(), ["stdout SGVsbG8K"]);
    assert_eq!(command("cancel"), ["Cancelled"]);
    assert_eq!(resources.counts(), (0, 0, 0, 0));
    command("start");
    assert_eq!(tick(), ["stdout SGVsbG8K"]);
    command("finish");
    assert_eq!(tick(), ["stdout QnllCg=="]);
    assert_eq!(tick(), ["Exited 0"]);
    command("start");
    resources.stop();
    host.stop();
    assert_eq!(resources.counts(), (0, 0, 0, 0));
}
