//! Adapts GPUI's import jobs to BayImport's positional contract. The transport is
//! injected so the same lifetime and cancellation checks run in shared tests.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use serde_json::{Value, json};

type Done = Box<dyn FnOnce(Value)>;
type NativeDone = Box<dyn FnOnce(Result<Value, String>)>;
type Transport = dyn Fn(&'static str, Value, NativeDone);

#[derive(Default)]
struct Job {
    ended: Cell<bool>,
    tokens: RefCell<HashSet<String>>,
    cleanup_error: RefCell<Option<Value>>,
}

struct Request {
    job: Option<Rc<Job>>,
    method: &'static str,
    args: Value,
    done: Done,
}

/// Main-thread job ownership. Native calls are serialized, while cancellation
/// bypasses the queue to interrupt an in-flight reader or staged write.
pub struct Backend {
    transport: Rc<Transport>,
    jobs: RefCell<HashMap<String, Rc<Job>>>,
    queue: RefCell<VecDeque<Request>>,
    running: Cell<bool>,
    in_flight: RefCell<Option<(Rc<Job>, String)>>,
    next_read: Cell<u64>,
}

fn error(code: &str, message: &str) -> Value {
    json!({"error": message, "code": code})
}

fn cancelled() -> Value {
    error("cancelled", "Import ended")
}

fn decode(method: &str, result: Result<Value, String>) -> Value {
    let reply = match result {
        Ok(Value::String(path)) if method == "chooseImportFile" => Value::String(path),
        Ok(Value::String(json)) => serde_json::from_str(&json)
            .unwrap_or_else(|_| error("invalid_result", "Invalid native import reply")),
        Ok(value) => value,
        Err(message) => error("native_failure", &message),
    };
    let valid = reply.get("error").is_some()
        || match method {
            "listBrowsers" | "listExtensions" => reply.is_array(),
            "importData" | "writeImported" | "writeExtension" => reply.is_object(),
            "isBrowserUnlocked" => reply.is_boolean(),
            "chooseImportFile" => reply.is_string() || reply.is_null(),
            _ => reply.is_null(),
        };
    if valid {
        reply
    } else {
        error("invalid_result", "Invalid native import reply")
    }
}

impl Backend {
    pub fn new(transport: impl Fn(&'static str, Value, NativeDone) + 'static) -> Rc<Self> {
        Rc::new(Self {
            transport: Rc::new(transport),
            jobs: RefCell::default(),
            queue: RefCell::default(),
            running: Cell::new(false),
            in_flight: RefCell::default(),
            next_read: Cell::new(0),
        })
    }

    /// Registers ownership before the first asynchronous operation.
    pub fn begin(&self, args: &Value) -> Value {
        let Some(id) = args["job"].as_str().filter(|id| !id.is_empty()) else {
            return Value::Bool(false);
        };
        let mut jobs = self.jobs.borrow_mut();
        if jobs.contains_key(id) {
            return Value::Bool(false);
        }
        jobs.insert(id.to_owned(), Rc::default());
        Value::Bool(true)
    }

    pub fn debug(&self) -> Value {
        let mut ids: Vec<_> = self.jobs.borrow().keys().cloned().collect();
        ids.sort();
        json!({"jobs": ids})
    }

    pub fn call(self: &Rc<Self>, verb: &str, args: &Value, done: impl FnOnce(Value) + 'static) {
        let done: Done = Box::new(done);
        if verb == "import.begin" {
            return done(self.begin(args));
        }
        if verb == "import.debug" {
            return done(self.debug());
        }
        if verb == "import.list" {
            return self.enqueue(None, "listBrowsers", json!([]), done);
        }
        if verb == "import.chooseFile" {
            return match args["kind"].as_str() {
                Some(kind @ ("bookmarksHTML" | "passwordsCSV")) => {
                    self.enqueue(None, "chooseImportFile", json!([kind]), done)
                }
                _ => done(error("unsupported", "This import file kind is unavailable")),
            };
        }
        let id = args["job"].as_str().unwrap_or_default();
        if verb == "import.forget" {
            return self.forget(id, done);
        }
        let Some(job) = self.jobs.borrow().get(id).cloned() else {
            return done(cancelled());
        };
        let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
        match verb {
            "import.read" => {
                let n = self.next_read.get() + 1;
                self.next_read.set(n);
                let read = format!("{id}/read-{n}");
                let mut options = json!({});
                if args["spaces"].is_array() {
                    options["spaceIds"] = args["spaces"].clone();
                }
                self.enqueue(
                    Some(job),
                    "importData",
                    json!([
                        read,
                        text("browser"),
                        text("profile"),
                        args["kinds"],
                        options
                    ]),
                    done,
                );
            }
            "import.unlock" => {
                let backend = self.clone();
                let browser = text("browser");
                let next_job = job.clone();
                self.enqueue(
                    Some(job),
                    "unlockBrowser",
                    json!([browser, args["password"]]),
                    Box::new(move |reply| {
                        if reply.get("error").is_some() {
                            return done(reply);
                        }
                        backend.enqueue(
                            Some(next_job),
                            "isBrowserUnlocked",
                            json!([browser]),
                            Box::new(move |reply| {
                                if reply.get("error").is_some() {
                                    done(reply);
                                } else {
                                    done(json!({"unlocked": reply == true}));
                                }
                            }),
                        );
                    }),
                );
            }
            "import.write" => {
                let token = text("token");
                if !job.tokens.borrow_mut().remove(&token) {
                    return done(error(
                        "notFound",
                        "The imported secrets expired. Run the import again",
                    ));
                }
                self.enqueue(
                    Some(job),
                    "writeImported",
                    json!([token, text("profile"), args["kinds"]]),
                    done,
                );
            }
            "import.extensions" => self.enqueue(
                Some(job),
                "listExtensions",
                json!([text("browser"), text("profile")]),
                done,
            ),
            "import.extension" => self.enqueue(
                Some(job),
                "writeExtension",
                json!([text("browser"), text("source"), text("id"), text("profile")]),
                done,
            ),
            _ => done(error(
                "unsupported",
                "This import operation is unavailable on this desktop",
            )),
        }
    }

    fn enqueue(
        self: &Rc<Self>,
        job: Option<Rc<Job>>,
        method: &'static str,
        args: Value,
        done: Done,
    ) {
        self.queue.borrow_mut().push_back(Request {
            job,
            method,
            args,
            done,
        });
        self.pump();
    }

    fn pump(self: &Rc<Self>) {
        if self.running.replace(true) {
            return;
        }
        let request = self.queue.borrow_mut().pop_front();
        let Some(Request {
            job,
            method,
            args,
            done,
        }) = request
        else {
            self.running.set(false);
            return;
        };
        if job.as_ref().is_some_and(|job| job.ended.get()) {
            if method == "writeImported"
                && let Some(job) = job
            {
                self.discard_next(job, args[0].clone());
            }
            self.running.set(false);
            done(cancelled());
            return self.pump();
        }
        // An older job's cleanup must not erase a newer job's unlocked keys.
        if method == "forgetUnlockedKeys" && !self.jobs.borrow().is_empty() {
            self.running.set(false);
            done(Value::Bool(true));
            return self.pump();
        }
        if matches!(method, "importData" | "writeImported")
            && let Some(job) = &job
        {
            *self.in_flight.borrow_mut() =
                Some((job.clone(), args[0].as_str().unwrap_or_default().to_owned()));
        }
        let backend = self.clone();
        let original_token = (method == "writeImported").then(|| args[0].clone());
        (self.transport)(
            method,
            args,
            Box::new(move |answer| {
                if matches!(method, "importData" | "writeImported") {
                    backend.in_flight.borrow_mut().take();
                }
                let mut reply = decode(method, answer);
                // Host validation can reject a destination before the native
                // writer consumes the token. Keep its ownership for retry or
                // disposal. An already consumed token still fails natively.
                if reply.get("error").is_some()
                    && reply.get("token").is_none()
                    && let Some(token) = original_token
                {
                    reply["token"] = token;
                }
                if let Some(job) = job {
                    let token = reply["vaultToken"]
                        .as_str()
                        .or_else(|| reply["token"].as_str())
                        .map(str::to_owned);
                    if job.ended.get() {
                        if let Some(token) = token {
                            backend.discard_next(job.clone(), json!(token));
                        }
                        reply = cancelled();
                    } else if let Some(token) = token {
                        job.tokens.borrow_mut().insert(token);
                    }
                }
                backend.running.set(false);
                done(reply);
                backend.pump();
            }),
        );
    }

    // Cleanup precedes the queued end acknowledgement and any newer work.
    fn discard_next(&self, job: Rc<Job>, token: Value) {
        self.queue.borrow_mut().push_front(Request {
            job: None,
            method: "discardImported",
            args: json!([token]),
            done: Box::new(move |reply| {
                if reply.get("error").is_some() {
                    job.cleanup_error.replace(Some(reply));
                }
            }),
        });
    }

    fn forget(self: &Rc<Self>, id: &str, done: Done) {
        let job = self.jobs.borrow_mut().remove(id);
        if job.is_none() {
            return done(Value::Bool(true));
        }
        if let Some(job) = &job {
            job.ended.set(true);
            let operation = self
                .in_flight
                .borrow()
                .as_ref()
                .and_then(|(owner, id)| Rc::ptr_eq(owner, job).then(|| id.clone()));
            if let Some(operation) = operation {
                (self.transport)("cancelImport", json!([operation]), Box::new(|_| {}));
            }
            for token in job.tokens.borrow_mut().drain() {
                self.discard_next(job.clone(), json!(token));
            }
        }
        self.enqueue(
            None,
            "forgetUnlockedKeys",
            json!([]),
            Box::new(move |reply| {
                done(if reply.get("error").is_some() {
                    reply
                } else if let Some(error) = job.and_then(|job| job.cleanup_error.take()) {
                    error
                } else {
                    Value::Bool(true)
                });
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Pending = Rc<RefCell<VecDeque<(&'static str, Value, NativeDone)>>>;
    struct Fixture {
        backend: Rc<Backend>,
        pending: Pending,
        answers: Rc<RefCell<Vec<Value>>>,
    }

    impl Fixture {
        fn new() -> Self {
            let pending = Pending::default();
            let sent = pending.clone();
            Self {
                backend: Backend::new(move |method, args, done| {
                    sent.borrow_mut().push_back((method, args, done))
                }),
                pending,
                answers: Rc::default(),
            }
        }
        fn call(&self, verb: &str, args: Value) {
            let answers = self.answers.clone();
            self.backend
                .call(verb, &args, move |value| answers.borrow_mut().push(value));
        }
        fn begin(&self, id: &str) {
            assert_eq!(self.backend.begin(&json!({"job": id})), true);
        }
        fn reply(&self, method: &str, answer: Result<Value, String>) -> Value {
            let (sent, args, done) = self
                .pending
                .borrow_mut()
                .pop_front()
                .expect("pending native call");
            assert_eq!(sent, method);
            done(answer);
            args
        }
        fn result(&self) -> Value {
            self.answers.borrow_mut().remove(0)
        }
    }

    #[test]
    fn reads_keep_native_source_identity_and_options() {
        let f = Fixture::new();
        f.call("import.list", json!({}));
        f.reply(
            "listBrowsers",
            Ok(json!(
                r#"[{"id":"chrome:flatpak:app","profiles":[{"id":"Profile 2","isDefault":true}]}]"#
            )),
        );
        assert_eq!(f.result()[0]["profiles"][0]["isDefault"], true);
        f.begin("a");
        f.call("import.read", json!({"job":"a", "browser":"chrome:flatpak:app", "profile":"Profile 2", "kinds":["tabs"], "spaces":["s"]}));
        let args = f.reply("importData", Ok(json!("{\"tabs\":[]}")));
        assert_eq!(
            args,
            json!(["a/read-1", "chrome:flatpak:app", "Profile 2", ["tabs"], {"spaceIds":["s"]}])
        );
        assert_eq!(f.result(), json!({"tabs":[]}));
    }

    #[test]
    fn unlock_reports_errors_and_checks_native_state() {
        let f = Fixture::new();
        f.begin("a");
        f.call(
            "import.unlock",
            json!({"job":"a", "browser":"firefox", "password":"wrong"}),
        );
        assert_eq!(
            f.reply("unlockBrowser", Err("Keyring locked".into())),
            json!(["firefox", "wrong"])
        );
        assert_eq!(f.result()["error"], "Keyring locked");
        assert!(f.pending.borrow().is_empty());
        f.call("import.unlock", json!({"job":"a", "browser":"firefox"}));
        assert_eq!(
            f.reply("unlockBrowser", Ok(Value::Null)),
            json!(["firefox", null])
        );
        assert!(f.answers.borrow().is_empty());
        f.reply("isBrowserUnlocked", Ok(json!(true)));
        assert_eq!(f.result(), json!({"unlocked":true}));
    }

    #[test]
    fn tokens_are_owned_single_use_and_successors_survive_failed_writes() {
        let f = Fixture::new();
        f.begin("a");
        f.begin("b");
        f.call("import.read", json!({"job":"a", "kinds":["cookies"]}));
        f.reply("importData", Ok(json!(r#"{"vaultToken":"first"}"#)));
        f.result();
        f.call(
            "import.write",
            json!({"job":"b", "token":"first", "kinds":["cookies"]}),
        );
        assert_eq!(f.result()["code"], "notFound");
        f.call(
            "import.write",
            json!({"job":"a", "token":"first", "profile":"p", "kinds":["cookies"]}),
        );
        assert_eq!(
            f.reply(
                "writeImported",
                Ok(json!(
                    r#"{"cookiesFailed":1,"error":"refused","token":"second"}"#
                ))
            ),
            json!(["first", "p", ["cookies"]])
        );
        assert_eq!(f.result()["error"], "refused");
        f.call("import.write", json!({"job":"a", "token":"first"}));
        assert_eq!(f.result()["code"], "notFound");
        f.call(
            "import.write",
            json!({"job":"a", "token":"second", "profile":"q", "kinds":["cookies"]}),
        );
        f.reply(
            "writeImported",
            Ok(json!(r#"{"cookies":2,"token":"third"}"#)),
        );
        assert_eq!(f.result()["cookies"], 2);
        f.call("import.forget", json!({"job":"a"}));
        assert_eq!(
            f.reply("discardImported", Ok(Value::Null)),
            json!(["third"])
        );
        assert_eq!(f.result(), true);
        assert!(f.pending.borrow().is_empty());
        assert_eq!(f.backend.debug(), json!({"jobs":["b"]}));
    }

    #[test]
    fn cancellation_interrupts_read_and_disposes_late_token_once() {
        let f = Fixture::new();
        f.begin("a");
        f.call("import.read", json!({"job":"a", "kinds":[]}));
        f.call("import.extension", json!({"job":"a"}));
        f.call("import.forget", json!({"job":"a"}));
        assert_eq!(f.pending.borrow()[1].0, "cancelImport");
        f.reply("importData", Ok(json!(r#"{"vaultToken":"late"}"#)));
        assert_eq!(f.result()["code"], "cancelled");
        assert!(f.answers.borrow().is_empty());
        assert_eq!(
            f.reply("cancelImport", Ok(Value::Null)),
            json!(["a/read-1"])
        );
        assert_eq!(f.reply("discardImported", Ok(Value::Null)), json!(["late"]));
        assert_eq!(f.result()["code"], "cancelled");
        f.reply("forgetUnlockedKeys", Ok(Value::Null));
        assert_eq!(f.result(), true);
        assert!(f.answers.borrow().is_empty());
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn destination_rejection_preserves_the_owned_snapshot_for_another_space() {
        let f = Fixture::new();
        f.begin("a");
        f.call("import.read", json!({"job":"a", "kinds":["cookies"]}));
        f.reply("importData", Ok(json!(r#"{"vaultToken":"staged"}"#)));
        f.result();
        f.call(
            "import.write",
            json!({"job":"a", "token":"staged", "profile":"unavailable", "kinds":["cookies"]}),
        );
        f.reply(
            "writeImported",
            Err("Destination is unavailable".to_owned()),
        );
        let rejected = f.result();
        assert_eq!(rejected["error"], "Destination is unavailable");
        assert_eq!(rejected["token"], "staged");
        f.call(
            "import.write",
            json!({"job":"a", "token":rejected["token"], "profile":"next", "kinds":["cookies"]}),
        );
        assert_eq!(
            f.reply(
                "writeImported",
                Ok(json!(r#"{"cookies":1,"token":"successor"}"#))
            ),
            json!(["staged", "next", ["cookies"]])
        );
        assert_eq!(f.result()["cookies"], 1);
        f.call("import.forget", json!({"job":"a"}));
        assert_eq!(
            f.reply("discardImported", Ok(Value::Null)),
            json!(["successor"])
        );
        f.reply("forgetUnlockedKeys", Ok(Value::Null));
        assert_eq!(f.result(), true);
    }

    #[test]
    fn cancellation_of_an_active_write_uses_its_owned_native_token() {
        let f = Fixture::new();
        f.begin("a");
        f.call("import.read", json!({"job":"a", "kinds":["cookies"]}));
        f.reply("importData", Ok(json!(r#"{"vaultToken":"writing"}"#)));
        f.result();
        f.call(
            "import.write",
            json!({"job":"a", "token":"writing", "kinds":["cookies"]}),
        );
        f.call("import.forget", json!({"job":"a"}));
        assert_eq!(f.pending.borrow()[1].0, "cancelImport");
        f.reply("writeImported", Err("The import was cancelled".to_owned()));
        assert_eq!(f.result()["code"], "cancelled");
        assert_eq!(f.reply("cancelImport", Ok(Value::Null)), json!(["writing"]));
        assert_eq!(
            f.reply("discardImported", Ok(Value::Null)),
            json!(["writing"])
        );
        f.reply("forgetUnlockedKeys", Ok(Value::Null));
        assert_eq!(f.result(), true);
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn cancelling_a_queued_write_discards_its_reserved_token_before_reply() {
        let f = Fixture::new();
        f.begin("a");
        f.begin("b");
        f.call("import.read", json!({"job":"a", "kinds":["cookies"]}));
        f.reply("importData", Ok(json!(r#"{"vaultToken":"reserved"}"#)));
        f.result();
        f.call("import.extensions", json!({"job":"b"}));
        f.call(
            "import.write",
            json!({"job":"a", "token":"reserved", "kinds":["cookies"]}),
        );
        f.call("import.forget", json!({"job":"a"}));
        f.reply("listExtensions", Ok(json!("[]")));
        assert_eq!(f.result(), json!([]));
        assert_eq!(f.result()["code"], "cancelled");
        assert!(f.answers.borrow().is_empty());
        assert_eq!(
            f.reply("discardImported", Ok(Value::Null)),
            json!(["reserved"])
        );
        assert_eq!(f.result(), true);
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn failed_token_disposal_does_not_acknowledge_cleanup() {
        let f = Fixture::new();
        f.begin("a");
        f.begin("b");
        f.call("import.read", json!({"job":"a", "kinds":["cookies"]}));
        f.reply("importData", Ok(json!(r#"{"vaultToken":"staged"}"#)));
        f.result();
        f.call("import.forget", json!({"job":"a"}));
        f.reply("discardImported", Err("host stopped".to_owned()));
        assert_eq!(f.result()["error"], "host stopped");
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn cancelled_unlock_does_not_check_state_and_cleanup_precedes_next_job() {
        let f = Fixture::new();
        f.begin("a");
        assert_eq!(f.backend.begin(&json!({"job":"a"})), false);
        assert_eq!(f.backend.begin(&json!({})), false);
        f.call("import.unlock", json!({"job":"a", "browser":"chrome"}));
        f.call("import.forget", json!({"job":"a"}));
        f.reply("unlockBrowser", Ok(Value::Null));
        assert_eq!(f.result()["code"], "cancelled");
        f.begin("b");
        f.call("import.unlock", json!({"job":"b", "browser":"brave"}));
        f.reply("forgetUnlockedKeys", Ok(Value::Null));
        assert_eq!(f.result(), true);
        f.reply("unlockBrowser", Ok(Value::Null));
        f.reply("isBrowserUnlocked", Ok(json!(false)));
        assert_eq!(f.result(), json!({"unlocked":false}));
    }

    #[test]
    fn forgetting_an_unknown_or_already_ended_job_never_clears_other_native_clients() {
        let f = Fixture::new();
        f.call("import.forget", json!({"job":""}));
        assert_eq!(f.result(), true);
        assert!(f.pending.borrow().is_empty());
        f.begin("a");
        f.call("import.forget", json!({"job":"a"}));
        f.reply("forgetUnlockedKeys", Ok(Value::Null));
        assert_eq!(f.result(), true);
        f.call("import.forget", json!({"job":"a"}));
        assert_eq!(f.result(), true);
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn picker_paths_are_readable_native_paths_and_cancel_is_not_an_error() {
        let f = Fixture::new();
        let path =
            std::env::temp_dir().join(format!("bay-import-picker-{}-é.csv", std::process::id()));
        std::fs::write(
            &path,
            "name,url,username,password\nfixture,https://example.test,u,p\n",
        )
        .unwrap();
        f.call("import.chooseFile", json!({"kind":"passwordsCSV"}));
        assert_eq!(
            f.reply("chooseImportFile", Ok(json!(path.to_str().unwrap()))),
            json!(["passwordsCSV"])
        );
        let picked = f.result();
        assert!(
            std::fs::read_to_string(picked.as_str().unwrap())
                .unwrap()
                .starts_with("name,url")
        );
        std::fs::remove_file(path).unwrap();
        f.call("import.chooseFile", json!({"kind":"bookmarksHTML"}));
        f.reply("chooseImportFile", Ok(Value::Null));
        assert_eq!(f.result(), Value::Null);
        f.call("import.chooseFile", json!({"kind":"passwordsCSV"}));
        f.reply("chooseImportFile", Err("Picker is busy".to_owned()));
        assert_eq!(f.result()["error"], "Picker is busy");
        f.call("import.chooseFile", json!({"kind":"safariExport"}));
        assert_eq!(f.result()["code"], "unsupported");
        assert!(f.pending.borrow().is_empty());
    }

    #[test]
    fn a_missing_native_backend_never_becomes_a_successful_empty_read_or_write() {
        let f = Fixture::new();
        f.begin("a");
        f.call("import.read", json!({"job":"a", "kinds":[]}));
        f.reply("importData", Ok(Value::Null));
        assert_eq!(f.result()["code"], "invalid_result");
        f.call("import.extension", json!({"job":"a"}));
        f.reply("writeExtension", Ok(json!("null")));
        assert_eq!(f.result()["code"], "invalid_result");
    }

    #[test]
    fn extensions_preserve_both_profiles_and_fail_explicitly() {
        let f = Fixture::new();
        f.begin("a");
        f.call(
            "import.extensions",
            json!({"job":"a","browser":"chrome:snap","profile":"Profile 2"}),
        );
        assert_eq!(
            f.reply("listExtensions", Ok(json!("[]"))),
            json!(["chrome:snap", "Profile 2"])
        );
        assert_eq!(f.result(), json!([]));
        f.call("import.extension", json!({"job":"a","browser":"chrome:snap","source":"Profile 2","id":"ext","profile":"dest"}));
        assert_eq!(
            f.reply("writeExtension", Err("Source extension disappeared".into())),
            json!(["chrome:snap", "Profile 2", "ext", "dest"])
        );
        assert_eq!(f.result()["error"], "Source extension disappeared");
        f.call("import.read", json!({"job":"missing"}));
        assert_eq!(f.result()["code"], "cancelled");
        f.call("import.list", json!({}));
        f.reply("listBrowsers", Ok(json!("not json")));
        assert_eq!(f.result()["code"], "invalid_result");
    }
}
