//! Compile author sources without executing them or copying unrelated project files.
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bay_cli::bundle::{BundleOptions, bundle_plugin};
use bay_plugins::capabilities::{CapabilityKind, Scope};
use bay_plugins::files;
use bay_plugins::manifest::{Manifest, valid_path};
use bay_script_engine::scratch::MAX_SOURCE;
use serde_json::Value;

pub fn build(folder: &Path, entry: Option<&Path>) -> Result<PathBuf, String> {
    compile(folder, entry).map_err(|error| error.to_string())
}

fn compile(folder: &Path, entry: Option<&Path>) -> io::Result<PathBuf> {
    let manifest = files::manifest_in(folder).map_err(|e| io::Error::other(e.0))?;
    if manifest.manifest_version != 2 {
        return Err(io::Error::other("build requires a v2 manifest"));
    }
    let main = manifest.script().map_err(|e| io::Error::other(e.0))?;
    let root = folder.canonicalize()?;
    let source = match entry {
        Some(path) if path.is_relative() => root.join(path),
        Some(_) => {
            return Err(io::Error::other(
                "--entry must be relative to the plugin folder",
            ));
        }
        None => ["main.ts", "main.tsx", "main.js"]
            .into_iter()
            .map(|name| root.join(name))
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::other("no main.ts, main.tsx or main.js; supply --entry"))?,
    }
    .canonicalize()?;
    if !source.starts_with(&root) || source.starts_with(root.join("dist")) {
        return Err(io::Error::other(
            "entry must be a source inside the plugin folder",
        ));
    }
    let options = BundleOptions {
        installed_data_dir: Some(bay_cli::endpoint::installed_data_dir()),
        data_dirs: vec![root.join("dist")],
    };
    let bundle = bundle_plugin(&source, &options).map_err(|e| io::Error::other(e.0))?;
    let mut map = bundle
        .sourcemap
        .ok_or_else(|| io::Error::other("missing source map"))?;
    // The shared userscript compiler records absolute source paths for local debugging.
    for name in map["sources"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("invalid source map"))?
    {
        let path = Path::new(
            name.as_str()
                .ok_or_else(|| io::Error::other("invalid source name"))?,
        );
        let relative = path
            .strip_prefix(&root)
            .map_err(|_| io::Error::other("source map outside plugin folder"))?;
        *name = Value::String(
            relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/"),
        );
    }
    let filename = main.rsplit('/').next().unwrap_or("main.js");
    map["file"] = Value::String(filename.into());
    const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'.')
        .remove(b'-')
        .remove(b'_');
    let reference = percent_encoding::utf8_percent_encode(filename, ENCODE);
    let script = format!("{}\n//# sourceMappingURL={reference}.map\n", bundle.js);
    if script.len() > MAX_SOURCE {
        return Err(io::Error::other("compiled entry exceeds 1 MiB"));
    }
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &script, oxc_span::SourceType::mjs()).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(io::Error::other(format!(
            "invalid generated JavaScript: {error}"
        )));
    }

    let work = tempfile::tempdir_in(&root)?;
    let stage = work.path().join("package");
    let js = stage.join(main);
    fs::create_dir_all(js.parent().unwrap_or(&stage))?;
    fs::copy(root.join("manifest.json"), stage.join("manifest.json"))?;
    fs::write(js, script)?;
    fs::write(stage.join(format!("{main}.map")), serde_json::to_vec(&map)?)?;
    copy_page_assets(&root, &stage, &manifest)?;
    let package = files::check_package(&stage).map_err(|e| io::Error::other(e.0))?;
    if package.manifest != manifest {
        return Err(io::Error::other("manifest changed during build"));
    }
    fs::write(stage.join(".bay-build"), package.digest)?;
    let destination = root.join("dist");
    let previous = work.path().join("previous");
    if destination.try_exists()? {
        verify_previous(&destination)?;
        fs::rename(&destination, &previous)?;
    }
    if let Err(error) = fs::rename(stage, &destination) {
        if previous.exists()
            && let Err(restore) = fs::rename(&previous, &destination)
        {
            let path = work.keep();
            return Err(io::Error::other(format!(
                "could not publish output: {error}; previous output retained in {}: {restore}",
                path.display()
            )));
        }
        return Err(error);
    }
    Ok(destination)
}

fn page_assets(manifest: &Manifest) -> BTreeSet<&str> {
    manifest
        .capabilities
        .iter()
        .flatten()
        .filter_map(|grant| match (&grant.kind, &grant.scope) {
            (
                CapabilityKind::PageScript
                | CapabilityKind::PageStyle
                | CapabilityKind::PageExtension,
                Scope::Named { name },
            ) => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// Copy only explicitly declared inputs. Every extension file needs its own grant.
/// create_new also refuses collisions with the generated manifest, entry and map.
fn copy_page_assets(root: &Path, stage: &Path, manifest: &Manifest) -> io::Result<()> {
    use io::Read;
    let mut remaining = files::MAX_TOTAL_BYTES;
    for name in page_assets(manifest) {
        let invalid = || io::Error::other(format!("invalid page asset: {name}"));
        if !valid_path(name)
            || name
                .split('/')
                .next()
                .is_some_and(|part| part.eq_ignore_ascii_case("dist"))
        {
            return Err(invalid());
        }
        let mut path = root.to_owned();
        for part in name.split('/') {
            path.push(part);
            if fs::symlink_metadata(&path)?.is_symlink() {
                return Err(invalid());
            }
        }
        if !path.is_file() || !path.canonicalize()?.starts_with(root) {
            return Err(invalid());
        }
        let target = stage.join(name);
        fs::create_dir_all(target.parent().unwrap_or(stage))?;
        let limit = remaining.min(files::MAX_FILE_BYTES);
        let mut source = fs::File::open(path)?.take(limit + 1);
        let copied = io::copy(&mut source, &mut fs::File::create_new(target)?)?;
        if copied > limit {
            return Err(io::Error::other("page assets exceed package size limits"));
        }
        remaining -= copied;
    }
    Ok(())
}

/// Rebuilds replace only intact generated output. Hidden files are omitted by the installer,
/// so check those separately before replacing the directory.
fn verify_previous(folder: &Path) -> io::Result<()> {
    let refuse =
        || io::Error::other("dist contains other files or edited output; move it before building");
    let package = files::check_package(folder).map_err(|_| refuse())?;
    let marker = folder.join(".bay-build");
    if !fs::symlink_metadata(&marker)
        .is_ok_and(|m| m.is_file() && m.len() == package.digest.len() as u64)
        || fs::read_to_string(marker)? != package.digest
    {
        return Err(refuse());
    }
    let mut outputs = page_assets(&package.manifest)
        .into_iter()
        .map(|name| folder.join(name))
        .collect::<Vec<_>>();
    let main = package.manifest.script().map_err(|_| refuse())?;
    outputs.push(folder.join(main));
    outputs.push(folder.join(format!("{main}.map")));
    let mut dirs = vec![folder.to_owned()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let path = item.path();
            if path == folder.join(".bay-build")
                || path == folder.join("manifest.json")
                || (item.file_type()?.is_file() && outputs.contains(&path))
            {
                continue;
            }
            if !item.file_type()?.is_dir()
                || !outputs.iter().any(|output| output.starts_with(&path))
            {
                return Err(refuse());
            }
            dirs.push(path);
        }
    }
    Ok(())
}
