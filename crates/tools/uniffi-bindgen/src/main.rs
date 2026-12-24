use std::process::ExitCode;

use camino::Utf8PathBuf;
use uniffi_bindgen::bindings::{GenerateOptions, TargetLanguage, generate};

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("uniffi-bindgen: {error:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let Some(subcommand) = args.next() else {
        return Err("expected `generate` subcommand".into());
    };
    if subcommand != "generate" {
        return Err(format!("unsupported subcommand `{subcommand}`").into());
    }

    let mut source: Option<Utf8PathBuf> = None;
    let mut languages = Vec::new();
    let mut out_dir: Option<Utf8PathBuf> = None;
    let mut format = true;
    let mut config: Option<Utf8PathBuf> = None;
    let mut crate_filter: Option<String> = None;
    let mut metadata_no_deps = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--library" => {
                // UniFFI 0.32 auto-detects library mode; accept `--library <path>` or bare `--library`.
                if let Some(next) = args.next() {
                    source = Some(Utf8PathBuf::from(next));
                }
            }
            "--language" | "-l" => {
                let value = args.next().ok_or("missing value for --language")?;
                let language = match value.as_str() {
                    "swift" => TargetLanguage::Swift,
                    "kotlin" => TargetLanguage::Kotlin,
                    "python" => TargetLanguage::Python,
                    "ruby" => TargetLanguage::Ruby,
                    other => return Err(format!("unsupported language `{other}`").into()),
                };
                languages.push(language);
            }
            "--out-dir" | "-o" => {
                let value = args.next().ok_or("missing value for --out-dir")?;
                out_dir = Some(Utf8PathBuf::from(value));
            }
            "--no-format" => format = false,
            "--config" | "-c" => {
                let value = args.next().ok_or("missing value for --config")?;
                config = Some(Utf8PathBuf::from(value));
            }
            "--crate" => {
                crate_filter = Some(args.next().ok_or("missing value for --crate")?);
            }
            "--metadata-no-deps" => metadata_no_deps = true,
            other if !other.starts_with('-') && source.is_none() => {
                source = Some(Utf8PathBuf::from(other));
            }
            other => return Err(format!("unknown argument `{other}`").into()),
        }
    }

    let source = source.ok_or("missing library or UDL source path")?;
    let out_dir = out_dir.ok_or("missing --out-dir")?;
    if languages.is_empty() {
        return Err("missing --language".into());
    }

    generate(GenerateOptions {
        languages,
        source,
        out_dir,
        format,
        crate_filter,
        metadata_no_deps,
        config_override: config,
    })?;
    Ok(())
}
