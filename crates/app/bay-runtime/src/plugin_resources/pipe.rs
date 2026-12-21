//! Shared bounded handle registry and line-delimited JSON child-process pipes.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::mpsc::Receiver;
use std::thread::{self, JoinHandle};

use serde::Serialize;

/// Bounded handle table supporting reserve-before-spawn and generation stop.
pub(crate) struct HandleRegistry<T> {
    pub stopped: bool,
    next: u64,
    pub slots: BTreeMap<u64, Option<T>>,
}

impl<T> Default for HandleRegistry<T> {
    fn default() -> Self {
        Self {
            stopped: false,
            next: 0,
            slots: BTreeMap::new(),
        }
    }
}

impl<T> HandleRegistry<T> {
    pub fn reserve(&mut self, limit: usize, err: &str) -> Result<u64, String> {
        if self.stopped || self.slots.len() >= limit {
            return Err(err.into());
        }
        if self.next >= (1 << 53) - 1 {
            return Err("Handle identifiers exhausted".into());
        }
        self.next += 1;
        let id = self.next;
        self.slots.insert(id, None);
        Ok(id)
    }

    pub fn get(&self, id: u64) -> Option<&T> {
        self.slots.get(&id).and_then(Option::as_ref)
    }

    pub fn remove(&mut self, id: u64) -> Option<T> {
        self.slots.remove(&id).flatten()
    }

    pub fn active_count(&self) -> usize {
        self.slots.values().flatten().count()
    }

    pub fn stop(&mut self) -> Vec<T> {
        self.stopped = true;
        std::mem::take(&mut self.slots)
            .into_values()
            .flatten()
            .collect()
    }
}

pub(crate) fn encode_line(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("plugin message too large".into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn spawn_writer<W: Write + Send + 'static>(
    name: &str,
    mut writer: W,
    inbox: Receiver<Vec<u8>>,
    flush: bool,
    mut on_err: impl FnMut(std::io::Error) + Send + 'static,
) -> Result<JoinHandle<()>, std::io::Error> {
    thread::Builder::new().name(name.into()).spawn(move || {
        for bytes in inbox {
            let res = if flush {
                writer.write_all(&bytes).and_then(|()| writer.flush())
            } else {
                writer.write_all(&bytes)
            };
            if let Err(e) = res {
                on_err(e);
                return;
            }
        }
    })
}

pub(crate) fn spawn_line_reader<R: Read + Send + 'static>(
    name: &str,
    reader: R,
    max_line: usize,
    mut on_line: impl FnMut(Vec<u8>) -> bool + Send + 'static,
    mut on_end: impl FnMut(Option<String>) + Send + 'static,
) -> Result<JoinHandle<()>, std::io::Error> {
    thread::Builder::new().name(name.into()).spawn(move || {
        let mut reader = BufReader::new(reader);
        loop {
            let mut line = Vec::new();
            let err = match (&mut reader)
                .take(max_line as u64 + 2)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => None,
                Ok(_) if line.pop() == Some(b'\n') && line.len() <= max_line => {
                    if !on_line(line) {
                        on_end(None);
                        return;
                    }
                    continue;
                }
                Ok(_) => Some("invalid or oversized plugin frame".into()),
                Err(e) => Some(e.to_string()),
            };
            on_end(err);
            return;
        }
    })
}
