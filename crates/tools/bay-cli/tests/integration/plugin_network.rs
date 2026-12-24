//! Windows and Linux start `bay` as the plugins' network helper. bay-plugin-network tests the transports.
use bay_plugins::manifest;
use bay_runtime::plugin_net::Network;
use serde_json::json;
use std::{io::Write, net::TcpListener, thread, time::Duration};

#[test]
fn bay_answers_as_the_network_helper() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap().to_string();
    let m = manifest::check(
        &json!({"id":"fixture","name":"Fixture","version":"1.0.0","manifestVersion":2,"apiVersion":1,
            "capabilities":[{"kind":"tcp","scope":{"type":"named","name":addr}}]})
        .to_string(),
    )
    .unwrap();
    let net = Network::with_helper(env!("CARGO_BIN_EXE_bay").into());
    let h = net
        .call(&m, "network.tcp", json!({"address":addr}))
        .unwrap();
    server.accept().unwrap().0.write_all(b"hi").unwrap();
    let event = loop {
        let event = net.call(&m, "network.read", h.clone()).unwrap();
        if event["pending"] != true {
            break event;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(event["data"], "aGk=");
}
