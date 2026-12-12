//! Offline scaffolding. Keep authoring files outside the installable distribution.
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use bay_plugins::manifest::valid_id;
use serde_json::json;

macro_rules! sdk {
    ($name:literal) => {
        include_str!(concat!("../../../../packages/plugin-sdk/", $name))
    };
}

pub fn create(folder: &Path, id: Option<&str>) -> Result<String, String> {
    let name = if folder.exists() {
        folder.canonicalize().map_err(|e| e.to_string())?
    } else {
        folder.to_owned()
    };
    let id = id
        .or_else(|| name.file_name()?.to_str())
        .filter(|id| valid_id(id))
        .ok_or("Use --id with 2–40 lowercase letters, digits or hyphens, starting with a letter and ending with a letter or digit")?;
    if folder.exists()
        && (folder.is_symlink()
            || fs::read_dir(folder)
                .map_err(|e| e.to_string())?
                .next()
                .is_some())
    {
        return Err("Choose a new or empty project directory".into());
    }
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(folder)?;
        fs::create_dir(folder.join("sdk"))?;
        fs::create_dir(folder.join(".vscode"))?;
        let manifest = json!({
            "manifestVersion": 2,
            "apiVersion": 1,
            "id": id,
            "name": id,
            "version": "1.0.0",
            "capabilities": [{"kind": "cli.command", "scope": {"type": "named", "name": "hello"}}],
            "contributes": {"commands": [{"id": "hello", "title": "Say hello"}]}
        });
        let manifest = serde_json::to_string_pretty(&manifest)? + "\n";
        for (path, text) in [
            ("manifest.json", manifest.as_str()),
            ("main.ts", sdk!("starter/main.ts")),
            ("tsconfig.json", sdk!("starter/tsconfig.json")),
            ("README.md", sdk!("starter/README.md")),
            (".gitignore", "dist/\n"),
            (
                ".vscode/settings.json",
                r#"{"json.schemas":[{"fileMatch":["/manifest.json"],"url":"./sdk/manifest.schema.json"}]}"#,
            ),
            ("sdk/index.d.ts", sdk!("index.d.ts")),
            ("sdk/runtime.d.ts", sdk!("runtime.d.ts")),
            ("sdk/manifest.schema.json", sdk!("manifest.schema.json")),
            ("sdk/host-methods.json", sdk!("host-methods.json")),
        ] {
            File::create_new(folder.join(path))?.write_all(text.as_bytes())?;
        }
        Ok(())
    };
    write().map_err(|e| e.to_string())?;
    crate::plugin_build::build(folder, None)?;
    Ok(id.to_owned())
}
