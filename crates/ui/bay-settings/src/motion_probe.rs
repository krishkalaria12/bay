//! Bounded samples of the fixture's rendered animation values.

use std::{cell::RefCell, collections::VecDeque};

use serde_json::{Value, json};

struct Trace {
    id: String,
    samples: VecDeque<Value>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub fn start(id: String) {
    TRACE.set(Some(Trace {
        id,
        samples: VecDeque::new(),
    }));
}

pub fn record(id: &str, value: f32, generation: u64, reduced: bool) {
    TRACE.with_borrow_mut(|trace| {
        let Some(trace) = trace.as_mut().filter(|trace| trace.id == id) else { return };
        if trace.samples.len() == 300 { trace.samples.pop_front(); }
        trace.samples.push_back(json!({"at":bay_widgets::clock::now(),"value":value,"generation":generation,"reduced":reduced}));
    });
}

pub fn describe() -> Value {
    TRACE.with_borrow(|trace| {
        trace.as_ref().map_or(
            Value::Null,
            |trace| json!({"id":trace.id,"samples":trace.samples}),
        )
    })
}
