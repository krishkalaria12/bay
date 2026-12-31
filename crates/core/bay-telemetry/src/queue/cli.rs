//! The CLI keeps its own short-lived queue. Only validated events cross the
//! file boundary, never a prebuilt request, endpoint or resource attributes.
use super::{BATCH, Client, QueuedEvent, envelope};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io, path::Path};

pub const MAX_RECORDS: usize = BATCH;

pub fn filename(isolated: bool) -> &'static str {
    if isolated {
        "cli-telemetry-test.jsonl"
    } else {
        "cli-telemetry.jsonl"
    }
}

pub fn clear(dir: &Path) -> io::Result<()> {
    let remove = |isolated| match fs::remove_file(dir.join(filename(isolated))) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    };
    remove(false).and(remove(true))
}

/// A fresh CLI client records exactly one event.
pub fn line(client: &Client) -> Option<Vec<u8>> {
    let event = client.queue.first()?;
    if client.consent()?.epoch == 0
        || !matches!(event.event.as_str(), "cli_command" | "computer_action")
    {
        return None;
    }
    let mut bytes = serde_json::to_vec(event).ok()?;
    bytes.push(b'\n');
    Some(bytes)
}

pub fn batches(client: &Client, bytes: &[u8], now: f64, resource: &Value) -> Vec<Value> {
    if client.consent().is_none() {
        return vec![];
    }
    let mut seen = HashSet::new();
    let mut commands = Vec::new();
    let mut actions = Vec::new();
    for line in bytes.split_inclusive(|&b| b == b'\n').take(BATCH) {
        if !line.ends_with(b"\n") {
            break;
        }
        let Ok(event) = serde_json::from_slice::<QueuedEvent>(line) else {
            continue;
        };
        let group = match event.event.as_str() {
            "cli_command" => &mut commands,
            "computer_action" => &mut actions,
            _ => continue,
        };
        if event.properties.get("batch_size").is_none()
            && event.valid(&client.saved)
            && event.watch_report == client.saved.watch_report
            && (0.0..604_800_000.).contains(&(now - event.timestamp as f64))
            && seen.insert(event.uuid.clone())
        {
            group.push(event);
        }
    }
    // A collector that only accepts cli_command must not reject commands
    // because a computer action was also recorded.
    let count = commands.len();
    if let Some(first) = commands.first_mut() {
        first.properties["batch_size"] = json!(count);
    }
    [commands, actions]
        .into_iter()
        .filter(|events| !events.is_empty())
        .map(|events| envelope(resource, events.iter().map(QueuedEvent::wire).collect()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids;

    const NOW: f64 = 1_800_000_000_000.;

    fn client() -> Client {
        let mut c = Client::read(None, None);
        c.start_session(ids::uuid(NOW, [1; 16]), NOW);
        c.set_sharing(true, ids::uuid(NOW, [2; 16]), NOW);
        c
    }

    #[test]
    fn replay_checks_the_current_choice_identity_epoch_and_age() {
        let mut c = client();
        c.record(
            "cli_command",
            json!({"command":"tabs"}),
            ids::uuid(NOW, [3; 16]),
            NOW,
        );
        let bytes = line(&c).unwrap();
        let rejected = |c: &Client, at| assert!(batches(c, &bytes, at, &json!({})).is_empty());
        rejected(&c, NOW + 604_800_000.);
        c.saved.epoch += 1;
        rejected(&c, NOW);
        c.saved.epoch -= 1;
        c.saved.install_id = Some(ids::uuid(NOW, [4; 16]));
        rejected(&c, NOW);
        c.set_sharing(false, String::new(), NOW);
        rejected(&c, NOW);
        assert!(line(&c).is_none());
    }

    #[test]
    fn only_complete_unique_valid_cli_records_enter_their_own_batches() {
        let mut c = client();
        c.record(
            "cli_command",
            json!({"command":"tabs"}),
            ids::uuid(NOW, [3; 16]),
            NOW,
        );
        let good = line(&c).unwrap();
        let mut action = client();
        action.record(
            "computer_action",
            json!({"tool":"click"}),
            ids::uuid(NOW, [4; 16]),
            NOW,
        );
        let mut invalid = json!(c.queue[0]);
        invalid["uuid"] = json!(ids::uuid(NOW, [5; 16]));
        invalid["properties"]["command"] = json!("https://private.example");
        let mut bytes = format!("bad\n{invalid}\n").into_bytes();
        bytes.extend(&good);
        bytes.extend(&good);
        bytes.extend(line(&action).unwrap());
        let mut torn = client();
        torn.record(
            "cli_command",
            json!({"command":"scripts"}),
            ids::uuid(NOW, [6; 16]),
            NOW,
        );
        bytes.extend(line(&torn).unwrap());
        bytes.pop();
        let result = batches(&c, &bytes, NOW, &json!({}));
        assert_eq!(result.len(), 2);
        c.queue[0].properties["batch_size"] = json!(1);
        c.flush(NOW);
        action.flush(NOW);
        assert_eq!(result[0], c.prepare(NOW, &json!({})).unwrap().body);
        assert_eq!(result[1], action.prepare(NOW, &json!({})).unwrap().body);
    }
}
