//! Data boundary between the authenticated terminal connection and the plugin host.
//! No request carries a shell command, a tab, or a user-activation bit.
use bay_plugins::{
    capabilities::CapabilityKind,
    manifest::{Manifest, valid_id, valid_item_id},
};
use serde_json::{Value, json};
use std::path::Path;

pub enum Request<'a> {
    List,
    Distribution {
        op: &'a str,
        args: &'a Value,
    },
    Run {
        id: &'a str,
        command: &'a str,
        input: &'a Value,
    },
}

pub fn parse(request: &Value) -> Result<Request<'_>, String> {
    const BAD: &str = "Invalid plugin CLI request";
    let op = request["op"].as_str().ok_or(BAD)?;
    let args = &request["args"];
    let fields = args.as_object().ok_or(BAD)?;
    if request.as_object().is_none_or(|o| o.len() != 2) || request.to_string().len() > 64 * 1024 {
        return Err(BAD.into());
    }
    let id = args["id"].as_str().filter(|s| valid_id(s));
    let path = args["path"].as_str().is_some_and(|s| {
        s.len() <= 4096 && !s.chars().any(char::is_control) && Path::new(s).is_absolute()
    });
    let url = args["url"].as_str().is_some_and(|s| {
        s.len() <= 4096
            && !s.contains(['\\', '#'])
            && !s.chars().any(char::is_whitespace)
            && s.starts_with("https://")
            && url::Url::parse(s).is_ok_and(|u| {
                u.host_str().is_some() && u.username().is_empty() && u.password().is_none()
            })
    });
    let valid = match op {
        "list" if fields.is_empty() => return Ok(Request::List),
        "catalog" => fields.is_empty(),
        "dev" => fields.len() == 1 && path,
        "remove" => fields.len() == 1 && id.is_some(),
        "install" | "update" if fields.len() == 1 => path || id.is_some(),
        "install" => fields.len() == 2 && id.is_some() && path,
        "update" => fields.len() == 2 && id.is_some() && (url || path),
        "run"
            if fields
                .keys()
                .all(|key| matches!(key.as_str(), "id" | "command" | "input")) =>
        {
            let command = args["command"]
                .as_str()
                .filter(|s| valid_item_id(s))
                .ok_or(BAD)?;
            return Ok(Request::Run {
                id: id.ok_or(BAD)?,
                command,
                input: &args["input"],
            });
        }
        _ => false,
    };
    if !valid {
        return Err(BAD.into());
    }
    Ok(Request::Distribution { op, args })
}

/// Only a declared command with its own grant can be called without a page.
pub fn exports(manifest: &Manifest) -> impl Iterator<Item = &str> {
    manifest.contributes.commands.iter().filter_map(|cmd| {
        (manifest.manifest_version == 2
            && !cmd.page
            && crate::plugin_policy::named(manifest, CapabilityKind::CliCommand, &cmd.id))
        .then_some(cmd.id.as_str())
    })
}

/// Approval sources and watcher errors can include private local paths.
/// Only expose the source class and whether the watcher needs attention.
pub fn source_status(
    source: Option<&str>,
    watcher: Option<&str>,
) -> (&'static str, Option<&'static str>) {
    match source {
        Some(s) if s.starts_with(crate::plugin_install::DEVELOPMENT) => {
            let status = match watcher {
                Some("Watching development folder") => "watching",
                Some(_) => "needs attention",
                None => "inactive",
            };
            ("dev", Some(status))
        }
        Some(s) if s.starts_with("release:") => ("catalog", None),
        Some(s) if crate::mods::is_bundled(s) => ("bundled", None),
        _ => ("local", None),
    }
}

pub fn response(result: Result<Value, String>) -> Value {
    let reply = match result {
        Ok(value) => json!({"value":value}),
        Err(error) => json!({"error":error}),
    };
    if reply.to_string().len() > 512 * 1024 {
        return json!({"error":"Plugin reply exceeds 512 KiB"});
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_selected_operation_and_arguments() {
        let path = std::env::current_dir().unwrap().join("my plugin");
        for frame in [
            json!({"op":"list","args":{}}),
            json!({"op":"catalog","args":{}}),
            json!({"op":"install","args":{"id":"my-plugin"}}),
            json!({"op":"install","args":{"path":path}}),
            json!({"op":"update","args":{"path":path,"id":"my-plugin"}}),
            json!({"op":"install","args":{"path":path,"id":"my-plugin"}}),
            json!({"op":"update","args":{"url":"https://example.com/update","id":"my-plugin"}}),
            json!({"op":"remove","args":{"id":"my-plugin"}}),
            json!({"op":"dev","args":{"path":path}}),
        ] {
            assert!(parse(&frame).is_ok(), "{frame}");
        }
        for frame in [
            json!({"op":"list","args":{"private":true}}),
            json!({"op":"dev","args":{"path":"../unreviewed"}}),
            json!({"op":"update","args":{"id":"my-plugin","url":"http://example.com"}}),
            json!({"op":"update","args":{"id":"my-plugin","url":"https://user:secret@example.com"}}),
            json!({"op":"install","args":{"id":"my-plugin","url":"https://example.com"}}),
            json!({"op":"remove","args":{"id":"../other"}}),
            json!({"op":"run","args":{"id":"my-plugin","command":"demo:other"}}),
            json!({"op":"run","args":{"id":"my-plugin","command":"name","personal":true}}),
            json!({"op":"run","args":{"id":"my-plugin","command":"name","input":"x".repeat(65536)}}),
            json!({"op":"enable","args":{"id":"my-plugin"}}),
        ] {
            assert!(parse(&frame).is_err());
        }
    }

    #[test]
    fn list_hides_filesystem_paths_and_failed_watcher_details() {
        assert_eq!(
            source_status(
                Some("development:/path/to/private"),
                Some("Failed to read /path/to/private")
            ),
            ("dev", Some("needs attention"))
        );
        assert_eq!(
            source_status(
                Some("development:/tmp/watch"),
                Some("Watching development folder")
            ),
            ("dev", Some("watching"))
        );
        assert_eq!(
            source_status(Some("release:publisher:my-plugin"), None),
            ("catalog", None)
        );
        assert_eq!(
            source_status(Some("bundled:square-tabs"), None),
            ("bundled", None)
        );
        assert_eq!(source_status(Some("/tmp/plugin"), None), ("local", None));
    }

    #[test]
    fn cli_input_is_opaque_json_and_replies_are_bounded() {
        let input =
            json!({"source":"toolbar","tab":123,"text":"$HOME; '(literal)'","personal":true});
        let frame = json!({"op":"run","args":{"id":"my-plugin","command":"runMe","input":input}});
        let Request::Run {
            id,
            command,
            input: actual,
        } = parse(&frame).unwrap()
        else {
            panic!()
        };
        assert_eq!((id, command, actual), ("my-plugin", "runMe", &input));
        assert_eq!(response(Ok(Value::Null)), json!({"value":null}));
        assert!(response(Ok(json!("x".repeat(512 * 1024))))["error"].is_string());
    }

    #[test]
    fn cli_export_is_explicit_and_excludes_page_commands() {
        let mut manifest=bay_plugins::manifest::check(&json!({
            "manifestVersion":2, "apiVersion":1,"id":"my-plugin","name":"CLI example","version":"1.0.0",
            "capabilities":[{"kind":"cli.command","scope":{"type":"named","name":"query"}}],
            "contributes":{"commands":[{"id":"query","title":"Query"},{"id":"local","title":"Local"}]}
        }).to_string()).unwrap();
        assert_eq!(exports(&manifest).collect::<Vec<_>>(), ["query"]);
        manifest.contributes.commands[0].page = true;
        assert!(exports(&manifest).next().is_none());
        manifest.contributes.commands[0].page = false;
        manifest.manifest_version = 1;
        assert!(exports(&manifest).next().is_none());
    }
}
