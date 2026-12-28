//! Userscript bundling: TypeScript or JavaScript, its relative imports inlined into one IIFE, types stripped.
//!
//! The TypeScript CLI used Bun's bundler with a plugin that keeps every import inside the script's own folder.
//! This keeps the same rule, and does the bundling itself: each module becomes a function in a small registry, its
//! imports become `__bay_require` calls, and its exports are live getters on `module.exports`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    BindingIdentifier, BindingPattern, Declaration, ExportDefaultDeclarationKind, ModuleDeclaration,
};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_sourcemap::{ConcatSourceMapBuilder, SourceMap, SourceMapBuilder};
use oxc_span::GetSpan;

use crate::transform::{SyntaxError, source_type_for, strip_types};

impl From<SyntaxError> for BundleError {
    fn from(error: SyntaxError) -> Self {
        Self(error.0)
    }
}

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
    module_root: Option<PathBuf>,
    shallow: bool,
    entry: Option<(u64, u64)>,
    seen: HashMap<PathBuf, ()>,
    modules: Vec<Module>,
    sourcemap: bool,
}

struct Module {
    parameters: String,
    key: String,
    body: String,
    map: Option<SourceMap<'static>>,
}

struct TransformedModule {
    parameters: String,
    body: String,
    map: Option<SourceMap<'static>>,
    imports: Vec<(String, PathBuf)>,
}

pub struct Bundle {
    pub js: String,
    pub sourcemap: Option<serde_json::Value>,
}

/// Bundles `entry` into one script, or says why it can't.
pub fn bundle(entry: &Path, options: &BundleOptions) -> Result<String, BundleError> {
    Ok(bundle_with_map(entry, options, false)?.js)
}

/// Keeps original module positions through import rewriting, TypeScript stripping and the bundle wrapper.
pub fn bundle_with_map(
    entry: &Path,
    options: &BundleOptions,
    sourcemap: bool,
) -> Result<Bundle, BundleError> {
    bundle_impl(entry, options, sourcemap, false)
}

/// Distributable bundles use portable module IDs so paths do not expose the author's home folder.
pub fn bundle_plugin(entry: &Path, options: &BundleOptions) -> Result<Bundle, BundleError> {
    bundle_impl(entry, options, true, true)
}

fn bundle_impl(
    entry: &Path,
    options: &BundleOptions,
    sourcemap: bool,
    portable: bool,
) -> Result<Bundle, BundleError> {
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
    let shallow = tree.is_some() && (tree == identity(&home) || entry_dir.parent().is_none());

    let mut bundler = Bundler {
        forbidden,
        tree,
        module_root: portable.then(|| entry_dir.clone()),
        entry_dir,
        shallow,
        entry: identity(&entry),
        seen: HashMap::new(),
        modules: Vec::new(),
        sourcemap,
    };

    check_file(&entry, &bundler.forbidden, "a script")?;
    bundler.load(&entry)?;

    bundler.emit(&entry)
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
        let transformed =
            transform_module(&source, path, self.sourcemap, self.module_root.as_deref())?;

        for (_specifier, dep) in transformed.imports {
            self.check_input(&dep)?;
            self.load(&dep)?;
        }

        let key = module_key(path, self.module_root.as_deref())?;
        self.modules.push(Module {
            key,
            parameters: transformed.parameters,
            body: transformed.body,
            map: transformed.map,
        });

        Ok(())
    }

    fn emit(&self, entry: &Path) -> Result<Bundle, BundleError> {
        let mut out = String::from("(function() {\nvar __bay_modules = {\n");
        let mut line = 2;
        let mut maps = ConcatSourceMapBuilder::default();

        for (index, module) in self.modules.iter().enumerate() {
            if index > 0 {
                out.push_str(",\n");
                line += 1;
            }

            out.push_str(&module.key);
            out.push_str(": function(");
            out.push_str(&module.parameters);
            out.push_str(") { \"use strict\";\n");
            line += 1;
            if let Some(map) = &module.map {
                maps.add_sourcemap(map, line);
            }
            out.push_str(&module.body);
            line += module.body.bytes().filter(|byte| *byte == b'\n').count() as u32 + 1;
            out.push_str("\n}");
        }

        out.push_str(
            "\n};\nvar __bay_cache = {};\nfunction __bay_require(id) {\n\
             var cached = __bay_cache[id];\n\
             if (cached) return cached.exports;\n\
             var module = { exports: {} };\n\
             __bay_cache[id] = module;\n\
             __bay_modules[id](module.exports, __bay_require);\n\
             return module.exports;\n}\n",
        );

        let key = module_key(entry, self.module_root.as_deref())?;

        out.push_str(&format!("__bay_require({key});\n}})();\n"));
        let sourcemap = self
            .sourcemap
            .then(|| {
                serde_json::from_str(&maps.into_sourcemap().to_json_string())
                    .map_err(|error| BundleError(format!("could not encode source map: {error}")))
            })
            .transpose()?;
        Ok(Bundle { js: out, sourcemap })
    }
}

fn module_key(path: &Path, root: Option<&Path>) -> Result<String, BundleError> {
    let Some(root) = root else {
        return Ok(json_text(&path.to_string_lossy()));
    };
    let relative = path
        .strip_prefix(root)
        .map_err(|_| BundleError(format!("imports must stay inside {}", root.display())))?;
    Ok(json_text(&format!(
        "./{}",
        relative
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    )))
}

/// The module's body with TypeScript stripped and imports/exports connected through live bindings.
fn transform_module(
    source: &str,
    path: &Path,
    sourcemap: bool,
    module_root: Option<&Path>,
) -> Result<TransformedModule, BundleError> {
    if source_type_for(&path.to_string_lossy()).is_jsx() {
        // Lower JSX before replacing identifier references: JSX tag names cannot contain expressions.
        // This also makes generated JSX-runtime imports participate in normal dependency resolution.
        let (lowered, input_map) = if module_root.is_some() {
            crate::transform::strip_plugin_jsx(source, path, sourcemap)?
        } else {
            strip_types(source, path, sourcemap)?
        };
        let mut transformed = transform_module_body(&lowered, path, sourcemap, module_root)?;
        transformed.map = transformed
            .map
            .zip(input_map)
            .map(|(output, input)| output.compose(input));
        return Ok(transformed);
    }
    transform_module_body(source, path, sourcemap, module_root)
}

fn transform_module_body(
    source: &str,
    path: &Path,
    sourcemap: bool,
    module_root: Option<&Path>,
) -> Result<TransformedModule, BundleError> {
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
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let unique = |base: &str| {
        let mut name = base.to_string();
        while semantic
            .scoping()
            .symbol_names()
            .any(|symbol| symbol == name)
            || semantic
                .scoping()
                .root_unresolved_references()
                .contains_key(name.as_str())
        {
            name.push('_');
        }
        name
    };
    let require = unique("__bay_require");
    let output = unique("__bay_exports");
    let default_export = unique("__bay_default");
    let mut imported_bindings = HashMap::new();
    let mut references = Vec::new();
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
                if specifiers.is_empty()
                    && import
                        .specifiers
                        .as_ref()
                        .is_some_and(|list| !list.is_empty())
                {
                    edits.push((start, end, String::new()));
                    continue;
                }
                let requested = import.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested, resolved.clone()));
                let key = module_key(&resolved, module_root)?;

                for specifier in &specifiers {
                    let (local, expression) = match specifier {
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportSpecifier(specifier) => (
                            &specifier.local,
                            format!("{require}({key})[{}]", json_name(&specifier.imported)),
                        ),
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportDefaultSpecifier(
                            specifier,
                        ) => (&specifier.local, format!("{require}({key})[\"default\"]")),
                        oxc_ast::ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(
                            specifier,
                        ) => (&specifier.local, format!("{require}({key})")),
                    };
                    references.extend(import_reference_edits(local, &expression, &semantic)?);
                    imported_bindings.insert(local.name.to_string(), expression);
                }

                edits.push((start, end, format!("{require}({key});")));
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
                    if named.export_kind.is_type() || specifier.export_kind.is_type() {
                        continue;
                    }

                    exports.push((name_text(&specifier.exported), name_text(&specifier.local)));
                }

                edits.push((start, end, String::new()));
            }
            ModuleDeclaration::ExportFromDeclaration(from) => {
                if from.export_kind.is_type()
                    || (!from.specifiers.is_empty()
                        && from
                            .specifiers
                            .iter()
                            .all(|specifier| specifier.export_kind.is_type()))
                {
                    edits.push((start, end, String::new()));
                    continue;
                }
                let requested = from.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested, resolved.clone()));
                let key = module_key(&resolved, module_root)?;

                for specifier in &from.specifiers {
                    if specifier.export_kind.is_type() {
                        continue;
                    }

                    exports.push((
                        name_text(&specifier.exported),
                        format!(
                            "{require}({key})[{}]",
                            json_text(&name_text(&specifier.local))
                        ),
                    ));
                }

                edits.push((start, end, format!("{require}({key});")));
            }
            ModuleDeclaration::ExportAllDeclaration(all) => {
                if all.export_kind.is_type() {
                    edits.push((start, end, String::new()));
                    continue;
                }
                let requested = all.source.value.as_str().unwrap_or_default().to_owned();
                let resolved = resolve_specifier(&requested, dir)?;
                imports.push((requested, resolved.clone()));
                let key = module_key(&resolved, module_root)?;

                let code = match &all.exported {
                    Some(exported) => {
                        exports.push((name_text(exported), format!("{require}({key})")));
                        format!("{require}({key});")
                    }
                    None => format!(
                        "for (const __bay_key of Object.keys({require}({key}))) if (__bay_key !== \"default\" && !Object.prototype.hasOwnProperty.call({output}, __bay_key)) Object.defineProperty({output}, __bay_key, {{ enumerable: true, get: () => {require}({key})[__bay_key] }});"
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
                        edits.push((start, prefix.min(end), format!("const {default_export} = ")));
                        exports.push(("default".to_owned(), default_export.clone()));
                    }
                }
            }
            ModuleDeclaration::TSExportAssignment(assignment) => {
                // Keep the expression in place so reference edits inside it still apply.
                edits.push((
                    start,
                    assignment.expression.span().start as usize,
                    format!("{output}[\"default\"] = "),
                ));
            }
            _ => {}
        }
    }

    references.retain(|(start, end, _)| {
        !edits
            .iter()
            .any(|(edited_start, edited_end, _)| *edited_start <= *start && *end <= *edited_end)
    });
    edits.extend(references);
    edits.sort_by_key(|(start, _, _)| *start);
    let (edited, spans) = apply_edits(source, &edits);
    let (code, generated_map) = strip_types(&edited, path, sourcemap)?;
    let map = generated_map.map(|map| original_map(&map, &edited, &spans, source, path));
    let mut body = String::new();

    for (exported, local) in exports {
        let expression = imported_bindings
            .get(&local)
            .map(String::as_str)
            .unwrap_or(&local);
        body.push_str(&format!(
            "Object.defineProperty({output}, {}, {{ enumerable: true, get: () => {expression} }});",
            json_text(&exported)
        ));
    }
    for (_, dependency) in &imports {
        body.push_str(&format!(
            "{require}({});",
            module_key(dependency, module_root)?
        ));
    }
    body.push('\n');
    body.push_str(&code);

    Ok(TransformedModule {
        parameters: format!("{output}, {require}"),
        body,
        map,
        imports,
    })
}

fn import_reference_edits(
    local: &BindingIdentifier<'_>,
    expression: &str,
    semantic: &oxc_semantic::Semantic<'_>,
) -> Result<Vec<(usize, usize, String)>, BundleError> {
    let Some(symbol) = local.symbol_id.get() else {
        return Err(BundleError(format!(
            "could not resolve imported binding {}",
            local.name
        )));
    };
    let mut edits = Vec::new();
    for reference in semantic.scoping().get_resolved_references(symbol) {
        if !reference.is_value() {
            continue;
        }
        if reference.is_write() {
            return Err(BundleError(format!(
                "cannot assign to imported binding {}",
                local.name
            )));
        }
        let AstKind::IdentifierReference(identifier) = semantic.nodes().kind(reference.node_id())
        else {
            continue;
        };
        // The comma expression keeps an imported function call's `this` unbound.
        let value = format!("(0, {expression})");
        let replacement = match semantic.nodes().parent_kind(reference.node_id()) {
            AstKind::ObjectProperty(property) if property.shorthand => {
                format!("{}: {value}", identifier.name)
            }
            _ => value,
        };
        edits.push((
            identifier.span.start as usize,
            identifier.span.end as usize,
            replacement,
        ));
    }
    Ok(edits)
}

struct EditSpan {
    generated: usize,
    original: usize,
    copied: bool,
}

fn apply_edits(source: &str, edits: &[(usize, usize, String)]) -> (String, Vec<EditSpan>) {
    let mut edited = String::new();
    let mut spans = Vec::new();
    let mut previous = 0;
    for (start, end, replacement) in edits {
        if previous < *start {
            spans.push(EditSpan {
                generated: edited.len(),
                original: previous,
                copied: true,
            });
            edited.push_str(&source[previous..*start]);
        }
        if !replacement.is_empty() {
            spans.push(EditSpan {
                generated: edited.len(),
                original: *start,
                copied: false,
            });
            edited.push_str(replacement);
        }
        previous = *end;
    }
    if previous < source.len() {
        spans.push(EditSpan {
            generated: edited.len(),
            original: previous,
            copied: true,
        });
        edited.push_str(&source[previous..]);
    }
    spans.push(EditSpan {
        generated: edited.len(),
        original: source.len(),
        copied: false,
    });
    (edited, spans)
}

struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        let mut characters = text.char_indices().peekable();
        while let Some((offset, character)) = characters.next() {
            if character == '\r' && characters.peek().is_some_and(|(_, next)| *next == '\n') {
                characters.next();
                starts.push(offset + 2);
            } else if matches!(character, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
                starts.push(offset + character.len_utf8());
            }
        }
        Self { text, starts }
    }

    fn offset(&self, line: u32, column: u32) -> Option<usize> {
        let start = *self.starts.get(line as usize)?;
        let end = self
            .starts
            .get(line as usize + 1)
            .copied()
            .unwrap_or(self.text.len());
        let mut utf16_column = 0;
        for (offset, character) in self.text[start..end].char_indices() {
            if utf16_column >= column {
                return Some(start + offset);
            }
            utf16_column += character.len_utf16() as u32;
        }
        Some(end)
    }

    fn position(&self, offset: usize) -> (u32, u32) {
        let line = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        (
            line as u32,
            self.text[self.starts[line]..offset].encode_utf16().count() as u32,
        )
    }
}

fn original_map(
    generated: &SourceMap<'_>,
    edited: &str,
    spans: &[EditSpan],
    source: &str,
    path: &Path,
) -> SourceMap<'static> {
    let input = Lines::new(edited);
    let original = Lines::new(source);
    let mut builder = SourceMapBuilder::default();
    let filename = path.to_string_lossy();
    let id = builder.set_source_and_content(&filename, source);
    for token in generated.get_tokens() {
        let destination_line = token.get_dst_line() + 1;
        let destination_column = token.get_dst_col();
        let Some(offset) = token
            .get_source_id()
            .and_then(|_| input.offset(token.get_src_line(), token.get_src_col()))
        else {
            builder.add_token(destination_line, destination_column, 0, 0, None, None);
            continue;
        };
        let index = spans
            .partition_point(|span| span.generated <= offset)
            .saturating_sub(1);
        let span = &spans[index];
        let original_offset = span.original
            + if span.copied {
                offset - span.generated
            } else {
                0
            };
        let (line, column) = original.position(original_offset);
        let name = token
            .get_name_id()
            .and_then(|id| generated.get_name(id))
            .map(|name| builder.add_name(name));
        builder.add_token(
            destination_line,
            destination_column,
            line,
            column,
            Some(id),
            name,
        );
    }
    builder.into_sourcemap().into_owned()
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
                return std::fs::canonicalize(&candidate)
                    .map_err(|error| BundleError(format!("{}: {error}", candidate.display())));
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

    #[cfg(windows)]
    {
        let information = windows_file_information(path)?;
        Some((
            u64::from(information.dwVolumeSerialNumber),
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow),
        ))
    }

    #[cfg(not(any(unix, windows)))]
    None
}

#[cfg(windows)]
fn windows_file_information(
    path: &Path,
) -> Option<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::mem::MaybeUninit;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut information = MaybeUninit::uninit();
    // The file owns a valid handle; the API initializes every field when it succeeds.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), information.as_mut_ptr()) } == 0 {
        return None;
    }
    Some(unsafe { information.assume_init() })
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

    #[cfg(windows)]
    {
        let information = windows_file_information(path).ok_or_else(|| {
            BundleError(format!(
                "refusing to bundle {}: could not inspect file identity",
                path.display()
            ))
        })?;
        if information.nNumberOfLinks > 1 {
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

    fn execute(script: &str) -> String {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            ctx.eval::<(), _>(script).unwrap();
            ctx.globals().get("result").unwrap()
        })
    }

    #[test]
    fn module_bindings_and_types_survive_wrapping_and_export_assignment() {
        for ext in ["mts", "cts", "ts"] {
            let root = tempfile::tempdir().unwrap();
            let entry = root.path().join("entry.ts");
            std::fs::write(
                root.path().join(format!("dep.{ext}")),
                "export const exports: number=1, module=2, __bay_exports=3, __bay_require=4;",
            )
            .unwrap();
            let middle = format!(
                "import {{exports as x, module, __bay_exports, __bay_require}} from './dep.{ext}'; \
                 export = x+module+__bay_exports+__bay_require;"
            );
            std::fs::write(root.path().join("middle.ts"), middle).unwrap();
            std::fs::write(
                &entry,
                "import result from './middle'; globalThis.result=String(result);",
            )
            .unwrap();
            assert_eq!(
                execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
                "10"
            );
        }
    }

    #[test]
    fn imported_jsx_tags_keep_live_bindings_in_jsx_and_tsx() {
        for extension in ["jsx", "tsx"] {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("components.ts"), "export let Widget = () => 'first'; export function change() { Widget = () => 'second'; } export const box = { Widget: () => 'namespace' }; export function render(component) { return component(); }").unwrap();
            let entry = root.path().join(format!("entry.{extension}"));
            let source = "/** @jsx render */\n/** @jsxRuntime classic */\nimport { Widget, change, render } from './components'; import * as NS from './components'; const first = <Widget />; change(); globalThis.result = [first, <Widget></Widget>, <NS.box.Widget />].join(',');";
            std::fs::write(&entry, source).unwrap();
            let built = bundle_with_map(&entry, &BundleOptions::default(), true).unwrap();
            assert_eq!(execute(&built.js), "first,second,namespace");
            assert!(
                built.sourcemap.unwrap()["sourcesContent"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|content| content == source)
            );
        }
    }

    #[test]
    fn generated_relative_jsx_runtime_imports_are_bundled() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("render")).unwrap();
        std::fs::write(
            root.path().join("render/jsx-runtime.ts"),
            "export function jsx(component, props) { return component(props); }",
        )
        .unwrap();
        std::fs::write(
            root.path().join("components.ts"),
            "export function Widget() { return 'rendered'; }",
        )
        .unwrap();
        let entry = root.path().join("entry.tsx");
        std::fs::write(&entry, "/** @jsxImportSource ./render */\nimport { Widget } from './components'; globalThis.result = <Widget />;").unwrap();
        assert_eq!(
            execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
            "rendered"
        );
    }

    #[test]
    fn imported_bindings_and_namespace_exports_stay_live_after_mutation() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("state.ts"),
            "export let count = 0; export function inc() { count++; } export { count as default };",
        )
        .unwrap();
        std::fs::write(
            root.path().join("reexport.ts"),
            "export { count as renamed, inc } from './state'; export * from './state';",
        )
        .unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(&entry, "import current, { count, inc } from './state'; import * as state from './state'; import { renamed } from './reexport'; inc(); const first = { count }; state.inc(); globalThis.result = [first.count, count, state.count, current, renamed].join(',');").unwrap();
        assert_eq!(
            execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
            "1,2,2,2,2"
        );
    }

    #[test]
    fn rewriting_import_references_preserves_shadowing_shorthand_and_unbound_calls() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("helper.ts"),
            "export let value = 'live'; export function receiver() { return this === undefined; }",
        )
        .unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(&entry, "import { value, receiver } from './helper'; function shadow(value: string) { return { value }.value; } const copied = { value }; globalThis.result = [copied.value, shadow('local'), receiver(), receiver?.(), receiver``].join(',');").unwrap();
        assert_eq!(
            execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
            "live,local,true,true,true"
        );
    }

    #[test]
    fn imported_bindings_reexported_locally_stay_live() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("state.ts"),
            "export let count = 0; export function inc() { count++; }",
        )
        .unwrap();
        std::fs::write(
            root.path().join("reexport.ts"),
            "import { count, inc } from './state'; export { count, inc };",
        )
        .unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(
            &entry,
            "import { count, inc } from './reexport'; inc(); globalThis.result = String(count);",
        )
        .unwrap();
        assert_eq!(
            execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
            "1"
        );
    }

    #[test]
    fn imports_evaluate_dependencies_before_the_importers_body() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("state.ts"), "globalThis.events = ['dependency']; export let count = 0; export function inc() { count++; }").unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(&entry, "globalThis.events.push('entry'); state.inc(); import * as state from './state'; globalThis.result = globalThis.events.join(',') + ':' + state.count;").unwrap();
        assert_eq!(
            execute(&bundle(&entry, &BundleOptions::default()).unwrap()),
            "dependency,entry:1"
        );
    }

    #[test]
    fn type_only_specifiers_do_not_resolve_modules_or_execute_side_effects() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("types.ts"),
            "globalThis.typeSideEffect = 'executed'; export type T = string;",
        )
        .unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(&entry, "import { type Missing } from './does-not-exist'; import { type T } from './types'; export type { Absent } from './also-missing'; export { type MissingAgain } from './still-missing'; export type * from './missing-star'; globalThis.result = typeof globalThis.typeSideEffect;").unwrap();
        let js = bundle(&entry, &BundleOptions::default()).unwrap();
        assert!(!js.contains("executed"));
        assert_eq!(execute(&js), "undefined");
    }

    #[test]
    fn an_existing_data_directory_does_not_reject_unrelated_scripts() {
        let root = tempfile::tempdir().unwrap();
        let scripts = root.path().join("scripts");
        let data = root.path().join("data");
        std::fs::create_dir(&scripts).unwrap();
        std::fs::create_dir(&data).unwrap();
        let entry = scripts.join("entry.ts");
        std::fs::write(&entry, "globalThis.result = 'outside';").unwrap();
        let options = BundleOptions {
            installed_data_dir: Some(data.clone()),
            ..Default::default()
        };
        assert_eq!(execute(&bundle(&entry, &options).unwrap()), "outside");

        let inside = data.join("inside.ts");
        std::fs::write(&inside, "globalThis.result = 'inside';").unwrap();
        assert!(
            bundle(&inside, &options)
                .unwrap_err()
                .0
                .contains("Bay's data folder")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_file_identities_distinguish_files_and_directories() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.ts");
        let second = root.path().join("second.ts");
        std::fs::write(&first, "1").unwrap();
        std::fs::write(&second, "2").unwrap();
        let first_id = identity(&first).unwrap();
        assert_ne!(first_id, identity(&second).unwrap());
        assert_ne!(first_id, identity(root.path()).unwrap());
        assert_eq!(first_id, identity(&first.canonicalize().unwrap()).unwrap());
    }

    #[test]
    fn refuses_hard_linked_source_files() {
        let root = tempfile::tempdir().unwrap();
        let entry = root.path().join("entry.ts");
        std::fs::write(&entry, "1").unwrap();
        std::fs::hard_link(&entry, root.path().join("alias.ts")).unwrap();
        assert!(
            bundle(&entry, &BundleOptions::default())
                .unwrap_err()
                .0
                .contains("hard links")
        );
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

    #[cfg(unix)]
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
