//! Userscript bundling: TypeScript or JavaScript, its relative imports inlined into one IIFE, types stripped.
//!
//! The TypeScript CLI used Bun's bundler with a plugin that keeps every import inside the script's own folder.
//! This keeps the same rule, and does the bundling itself: each module becomes a function in a small registry, its
//! imports become `__bay_require` calls, and its exports are assigned to `module.exports`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, Declaration, ExportDefaultDeclarationKind, ModuleDeclaration};
use oxc_codegen::Codegen;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;
use oxc_transformer::{TransformOptions, Transformer};

use crate::transform::source_type_for;

/// The source extensions a script or its imports may use.
pub const SOURCE_EXTENSIONS: [&str; 9] = [
    ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".css",
];

/// What the bundler refuses or cannot do, as the person should see it.
#[derive(Debug, Clone)]
pub struct BundleError(pub String);

#[derive(Debug, Clone, Default)]
pub struct BundleOptions {
    /// Data folders a script may not reach into.
    pub data_dirs: Vec<PathBuf>,
    /// Bay's installed data folder, always refused.
    pub installed_data_dir: Option<PathBuf>,
}

struct Bundler {
    forbidden: HashSet<(u64, u64)>,
    tree: Option<(u64, u64)>,
    entry_dir: PathBuf,
    shallow: bool,
    entry: Option<(u64, u64)>,
    seen: HashMap<PathBuf, ()>,
    modules: Vec<(String, String)>,
}

/// Bundles `entry` into one script, or says why it can't.
pub fn bundle(entry: &Path, options: &BundleOptions) -> Result<String, BundleError> {
    let entry = std::fs::canonicalize(entry)
        .map_err(|error| BundleError(format!("{}: {error}", entry.display())))?;
    let mut roots = options.data_dirs.clone();

    if let Some(installed) = &options.installed_data_dir {
        roots.push(installed.clone());
    }

    if let Some(root) = std::env::var_os("BAY_DATA_DIR").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(crate::util::expand_home(
            &root.to_string_lossy(),
        )));
    }

    let forbidden = roots.iter().filter_map(|root| identity(root)).collect();
    let entry_dir = entry.parent().unwrap_or(Path::new("/")).to_path_buf();
    let tree = identity(&entry_dir);
    let home = crate::util::home_dir();
    let shallow = tree.is_some() && (tree == identity(&home) || tree == identity(Path::new("/")));

    let mut bundler = Bundler {
        forbidden,
        tree,
        entry_dir,
        shallow,
        entry: identity(&entry),
        seen: HashMap::new(),
        modules: Vec::new(),
    };

    check_file(&entry, &bundler.forbidden, "a script")?;
    bundler.load(&entry)?;

    Ok(bundler.emit(&entry))
}

impl Bundler {
    /// An import stays in the script's folder, out of Bay's data, and is a plain source file.
    fn check_input(&self, path: &Path) -> Result<(), BundleError> {
        let real = std::fs::canonicalize(path).map_err(|error| {
            BundleError(format!("refusing to bundle {}: {error}", path.display()))
        })?;
        let chain = check_file(&real, &self.forbidden, "imports")?;

        if identity(&real) == self.entry && self.entry.is_some() {
            return Ok(());
        }

        if self.shallow {
            return Err(BundleError(format!(
                "refusing to bundle {}: a script in {} may only import files in a folder of its own; move it into one",
                real.display(),
                self.entry_dir.display()
            )));
        }

        if !self
            .tree
            .is_some_and(|tree| chain.iter().skip(1).any(|id| *id == tree))
        {
            return Err(BundleError(format!(
                "refusing to bundle {}: imports must stay inside {} (symlinks resolved)",
                real.display(),
                self.entry_dir.display()
            )));
        }

        Ok(())
    }

    fn load(&mut self, path: &Path) -> Result<(), BundleError> {
        if self.seen.contains_key(path) {
            return Ok(());
        }

        self.seen.insert(path.to_path_buf(), ());
        let source = std::fs::read_to_string(path)
            .map_err(|error| BundleError(format!("{}: {error}", path.display())))?;
        let (body, imports) = transform_module(&source, path)?;

        for (_specifier, dep) in imports {
            self.check_input(&dep)?;
            self.load(&dep)?;
        }

        let key = serde_json::to_string(&path.to_string_lossy()).unwrap_or_default();
        self.modules.push((key, body));

        Ok(())
    }

    fn emit(&self, entry: &Path) -> String {
        let mut out = String::from("(function() {\nvar __bay_modules = {\n");

        for (index, (key, body)) in self.modules.iter().enumerate() {
            if index > 0 {
                out.push_str(",\n");
            }

            out.push_str(key);
            out.push_str(": function(module, exports, __bay_require) {\n");
            out.push_str(body);
            out.push_str("\n}");
        }

        out.push_str(
            "\n};\nvar __bay_cache = {};\nfunction __bay_require(id) {\n\
             var cached = __bay_cache[id];\n\
             if (cached) return cached.exports;\n\
             var module = { exports: {} };\n\
             __bay_cache[id] = module;\n\
             __bay_modules[id](module, module.exports, __bay_require);\n\
             return module.exports;\n}\n",
        );

        let key = serde_json::to_string(&entry.to_string_lossy()).unwrap_or_default();

        out.push_str(&format!("__bay_require({key});\n}})();\n"));
        out
    }
}

/// The module's body with TypeScript stripped, exports assigned, and imports resolved to `__bay_require` calls.
fn transform_module(
    source: &str,
    path: &Path,
) -> Result<(String, Vec<(String, PathBuf)>), BundleError> {
    let allocator = Allocator::default();
    let source_type = source_type_for(&path.to_string_lossy());
    let parsed = Parser::new(&allocator, source, source_type).parse();

    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(BundleError(format!(
            "build couldn't build {}:\n{diagnostic}",
            path.display()
        )));
    }

    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut imports: Vec<(String, PathBuf)> = Vec::new();
    let dir = path.parent().unwrap_or(Path::new("."));

    for statement in &parsed.program.body {
        let Some(module) = statement.as_module_declaration() else {
            continue;
        };
        let span = module.span();
        let start = span.start as usize;
        let end = span.end as usize;

        match module {
            ModuleDeclaration::ImportDeclaration(import) => {
                if import.import_kind.is_type() {
                    edits.push((start, end, String::new()));
                    continue;
                }

                let requested = import.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested.clone(), resolved.clone()));
                let key = serde_json::to_string(&resolved.to_string_lossy()).unwrap_or_default();
                let mut code = String::new();

                let specifiers: Vec<_> = import
                    .specifiers
                    .iter()
                    .flatten()
                    .filter(|specifier| match specifier {
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                            !specifier.import_kind.is_type()
                        }
                        _ => true,
                    })
                    .collect();

                let namespace = specifiers.iter().find_map(|specifier| match specifier {
                    oxc_ast::ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(
                        namespace,
                    ) => Some(namespace.local.name.to_string()),
                    _ => None,
                });

                if let Some(local) = namespace {
                    code.push_str(&format!("const {local} = __bay_require({key});"));
                } else if specifiers.iter().any(|specifier| {
                    !matches!(
                        specifier,
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(_)
                    )
                }) {
                    let mut fields = Vec::new();

                    for specifier in &specifiers {
                        match specifier {
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(
                                specifier,
                            ) => {
                                fields.push(format!(
                                    "{}: {}",
                                    json_name(&specifier.imported),
                                    specifier.local.name
                                ));
                            }
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportDefaultSpecifier(
                                specifier,
                            ) => {
                                fields.push(format!("\"default\": {}", specifier.local.name));
                            }
                            oxc_ast::ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(
                                _,
                            ) => {}
                        }
                    }

                    code.push_str(&format!(
                        "const {{ {} }} = __bay_require({key});",
                        fields.join(", ")
                    ));
                } else {
                    code.push_str(&format!("__bay_require({key});"));
                }

                edits.push((start, end, code));
            }
            ModuleDeclaration::ExportDeclaration(declaration) => {
                let Some(names) = exported_names(&declaration.declaration) else {
                    edits.push((start, end, String::new()));
                    continue;
                };

                let prefix = declaration.declaration.span().start as usize;
                edits.push((start, prefix.min(end), String::new()));

                for name in names {
                    exports.push((name.clone(), name));
                }
            }
            ModuleDeclaration::ExportNamedDeclaration(named) => {
                for specifier in &named.specifiers {
                    if specifier.export_kind.is_type() {
                        continue;
                    }

                    exports.push((name_text(&specifier.exported), name_text(&specifier.local)));
                }

                edits.push((start, end, String::new()));
            }
            ModuleDeclaration::ExportFromDeclaration(from) => {
                let requested = from.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested, resolved.clone()));
                let key = serde_json::to_string(&resolved.to_string_lossy()).unwrap_or_default();
                let mut code = String::new();

                for specifier in &from.specifiers {
                    if specifier.export_kind.is_type() {
                        continue;
                    }

                    code.push_str(&format!(
                        "__bay_exports[{}] = __bay_require({key})[{}];",
                        json_text(&name_text(&specifier.exported)),
                        json_text(&name_text(&specifier.local))
                    ));
                }

                edits.push((start, end, code));
            }
            ModuleDeclaration::ExportAllDeclaration(all) => {
                let requested = all.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested, resolved.clone()));
                let key = serde_json::to_string(&resolved.to_string_lossy()).unwrap_or_default();

                let code = match &all.exported {
                    Some(exported) => format!(
                        "__bay_exports[{}] = __bay_require({key});",
                        json_text(&name_text(exported))
                    ),
                    None => format!(
                        "for (const __bay_key in __bay_require({key})) if (__bay_key !== \"default\") __bay_exports[__bay_key] = __bay_require({key})[__bay_key];"
                    ),
                };

                edits.push((start, end, code));
            }
            ModuleDeclaration::ExportDefaultDeclaration(default) => {
                let prefix = default.declaration.span().start as usize;

                match &default.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function)
                        if function.id.is_some() =>
                    {
                        let name = function
                            .id
                            .as_ref()
                            .map(|id| id.name.to_string())
                            .unwrap_or_default();
                        edits.push((start, prefix.min(end), String::new()));
                        exports.push(("default".to_owned(), name));
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) if class.id.is_some() => {
                        let name = class
                            .id
                            .as_ref()
                            .map(|id| id.name.to_string())
                            .unwrap_or_default();
                        edits.push((start, prefix.min(end), String::new()));
                        exports.push(("default".to_owned(), name));
                    }
                    _ => {
                        edits.push((start, prefix.min(end), "const __bay_default = ".to_owned()));
                        exports.push(("default".to_owned(), "__bay_default".to_owned()));
                    }
                }
            }
            ModuleDeclaration::TSExportAssignment(assignment) => {
                edits.push((
                    start,
                    end,
                    format!(
                        "__bay_exports[\"default\"] = {};",
                        &source[assignment.expression.span().start as usize
                            ..assignment.expression.span().end as usize]
                    ),
                ));
            }
            _ => {}
        }
    }

    let mut edited = source.to_owned();

    for (start, end, replacement) in edits.into_iter().rev() {
        let start = start.min(edited.len());
        let end = end.min(edited.len());

        if start <= end {
            edited.replace_range(start..end, &replacement);
        }
    }

    let code = strip_types(&edited, path)?;
    let mut body = String::from("var __bay_exports = module.exports;\n");

    body.push_str(&code);

    for (exported, local) in exports {
        body.push_str(&format!(
            "\n__bay_exports[{}] = {local};",
            json_text(&exported)
        ));
    }

    Ok((body, imports))
}

fn strip_types(source: &str, path: &Path) -> Result<String, BundleError> {
    let allocator = Allocator::default();
    let source_type = source_type_for(&path.to_string_lossy());
    let parsed = Parser::new(&allocator, source, source_type).parse();

    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(BundleError(format!(
            "build couldn't build {}:\n{diagnostic}",
            path.display()
        )));
    }

    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.into_scoping();
    let options = TransformOptions::default();
    let transformed =
        Transformer::new(&allocator, path, &options).build_with_scoping(scoping, &mut program);

    if let Some(diagnostic) = transformed.diagnostics.first() {
        return Err(BundleError(format!(
            "build couldn't build {}:\n{diagnostic}",
            path.display()
        )));
    }

    Ok(Codegen::new().build(&program).code)
}

/// The names an exported declaration binds, or `None` when it only declares types.
fn exported_names(declaration: &Declaration<'_>) -> Option<Vec<String>> {
    let mut names = Vec::new();

    match declaration {
        Declaration::VariableDeclaration(variable) => {
            if variable.declare {
                return None;
            }

            for declarator in &variable.declarations {
                binding_names(&declarator.id, &mut names);
            }
        }
        Declaration::FunctionDeclaration(function) => {
            names.push(function.id.as_ref()?.name.to_string());
        }
        Declaration::ClassDeclaration(class) => {
            names.push(class.id.as_ref()?.name.to_string());
        }
        Declaration::TSEnumDeclaration(enumeration) => {
            names.push(enumeration.id.name.to_string());
        }
        Declaration::TSNamespaceDeclaration(namespace) => {
            names.push(namespace.id.name.to_string());
        }
        Declaration::TSExternalModuleDeclaration(_)
        | Declaration::TSGlobalDeclaration(_)
        | Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSInterfaceDeclaration(_)
        | Declaration::TSImportEqualsDeclaration(_) => return None,
    }

    Some(names)
}

fn binding_names(pattern: &BindingPattern<'_>, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => {
            names.push(identifier.name.to_string());
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                binding_names(&property.value, names);
            }

            if let Some(rest) = &object.rest {
                binding_names(&rest.argument, names);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                binding_names(element, names);
            }

            if let Some(rest) = &array.rest {
                binding_names(&rest.argument, names);
            }
        }
        BindingPattern::AssignmentPattern(assignment) => {
            binding_names(&assignment.left, names);
        }
    }
}

fn name_text(name: &oxc_ast::ast::ModuleExportName<'_>) -> String {
    match name {
        oxc_ast::ast::ModuleExportName::IdentifierName(name) => name.name.to_string(),
        oxc_ast::ast::ModuleExportName::IdentifierReference(name) => name.name.to_string(),
        oxc_ast::ast::ModuleExportName::StringLiteral(name) => {
            name.value.as_str().unwrap_or_default().to_owned()
        }
    }
}

fn json_name(name: &oxc_ast::ast::ModuleExportName<'_>) -> String {
    json_text(&name_text(name))
}

fn json_text(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

/// A relative import's file, with the extension a person would leave out filled in.
fn resolve_specifier(specifier: &str, from: &Path) -> Result<PathBuf, BundleError> {
    if specifier.starts_with('<') || specifier.starts_with("bun:") {
        return Err(BundleError(format!(
            "refusing to bundle {specifier}: only files in the script's folder can be imported"
        )));
    }

    if specifier.starts_with(['.', '/']) {
        let base = if Path::new(specifier).is_absolute() {
            PathBuf::from(specifier)
        } else {
            from.join(specifier)
        };
        let mut candidates = vec![base.clone()];

        for extension in SOURCE_EXTENSIONS {
            candidates.push(PathBuf::from(format!("{}{extension}", base.display())));
        }

        for extension in SOURCE_EXTENSIONS {
            candidates.push(base.join(format!("index{extension}")));
        }

        for candidate in candidates {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    Err(BundleError(format!(
        "build couldn't build {}: could not resolve \"{specifier}\"",
        from.display()
    )))
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let metadata = std::fs::metadata(path).ok()?;

        Some((metadata.dev(), metadata.ino()))
    }

    #[cfg(not(unix))]
    {
        let metadata = std::fs::metadata(path).ok()?;
        let _ = metadata;

        Some((0, 0))
    }
}

fn lineage(path: &Path) -> Result<Vec<(u64, u64)>, BundleError> {
    let mut current = std::fs::canonicalize(path)
        .map_err(|error| BundleError(format!("refusing to bundle {}: {error}", path.display())))?;
    let mut found = Vec::new();

    loop {
        if let Some(id) = identity(&current) {
            found.push(id);
        }

        let Some(parent) = current.parent() else {
            break;
        };

        if parent == current || parent.as_os_str().is_empty() {
            break;
        }

        // Walking above the volume root would only repeat it.
        if current.components().count() <= 1 {
            break;
        }

        current = parent.to_path_buf();
    }

    Ok(found)
}

fn check_file(
    path: &Path,
    forbidden: &HashSet<(u64, u64)>,
    label: &str,
) -> Result<Vec<(u64, u64)>, BundleError> {
    let chain = lineage(path)?;

    if chain.iter().any(|id| forbidden.contains(id)) {
        return Err(BundleError(format!(
            "refusing to bundle {}: it's in Bay's data folder",
            path.display()
        )));
    }

    let metadata = std::fs::metadata(path)
        .map_err(|error| BundleError(format!("refusing to bundle {}: {error}", path.display())))?;

    if !metadata.is_file() {
        return Err(BundleError(format!(
            "refusing to bundle {}: not a regular file",
            path.display()
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if metadata.nlink() > 1 {
            return Err(BundleError(format!(
                "refusing to bundle {}: it has other hard links",
                path.display()
            )));
        }
    }

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if !SOURCE_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(extension))
    {
        return Err(BundleError(format!(
            "refusing to bundle {}: {label} must be {} source",
            path.display(),
            SOURCE_EXTENSIONS.join(", ")
        )));
    }

    Ok(chain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("bay-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp dir is made");
        path
    }

    #[test]
    fn bundles_a_relative_import() {
        let root = tempdir("imports");
        let script = root.join("script");
        std::fs::create_dir_all(&script).unwrap();
        std::fs::write(
            script.join("helper.ts"),
            "export const message: string = 'hello';",
        )
        .unwrap();
        let entry = script.join("a.user.ts");
        std::fs::write(
            &entry,
            "import { message } from './helper.ts';\nconsole.log(message);\n",
        )
        .unwrap();

        let output = bundle(&entry, &BundleOptions::default()).expect("it bundles");

        assert!(output.contains("hello"));
        assert!(output.contains("__bay_exports"));
    }

    #[test]
    fn refuses_imports_outside_the_folder() {
        let root = tempdir("outside");
        let script = root.join("script");
        std::fs::create_dir_all(&script).unwrap();
        std::fs::write(root.join("secret.ts"), "export const secret = 'private';").unwrap();
        let entry = script.join("a.user.ts");
        std::fs::write(
            &entry,
            "import { secret } from '../secret.ts';\nconsole.log(secret);\n",
        )
        .unwrap();

        let error = bundle(&entry, &BundleOptions::default()).expect_err("it doesn't bundle");

        assert!(error.0.contains("imports must stay inside"));
    }

    #[test]
    fn refuses_symlinks_into_data() {
        let root = tempdir("data");
        let script = root.join("script");
        let data = root.join("data");
        std::fs::create_dir_all(&script).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("secret.ts"), "export const secret = 'private';").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(data.join("secret.ts"), script.join("helper.ts")).unwrap();

        let entry = script.join("a.user.ts");
        std::fs::write(
            &entry,
            "import { secret } from './helper.ts';\nconsole.log(secret);\n",
        )
        .unwrap();

        let options = BundleOptions {
            data_dirs: vec![data],
            installed_data_dir: None,
        };
        let error = bundle(&entry, &options).expect_err("it doesn't bundle");

        assert!(error.0.contains("Bay's data folder"));
    }
}
