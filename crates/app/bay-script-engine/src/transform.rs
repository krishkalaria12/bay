//! TypeScript to JavaScript for `bay exec`, and the last expression of the code turned into the run's value.
//!
//! The TypeScript CLI used Bun's transpiler. This uses Oxc: wrap the code in an async IIFE (so top-level `await` and
//! the trailing `return` are legal), make its final expression statement a `return`, then strip the types.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{ArrowFunctionBody, Expression, Program, Statement};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_sourcemap::SourceMap;
use oxc_span::{GetSpan, SourceType};
use oxc_transformer::{TransformOptions, Transformer};

/// The user's code could not be prepared: a syntax error, as a person should see it.
#[derive(Debug, Clone)]
pub struct SyntaxError(pub String);

/// Transpiles the code and turns its final expression statement into the IIFE's `return`.
pub fn prepare(source: &str, filename: &str) -> Result<String, SyntaxError> {
    let source_type = source_type_for(filename);
    let wrapped = wrap(source);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, source_type).parse();

    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(SyntaxError(format!("SyntaxError: {diagnostic}")));
    }

    let prepared = insert_last_expression_return(&wrapped, &parsed.program);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &prepared, source_type).parse();

    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(SyntaxError(format!("SyntaxError: {diagnostic}")));
    }

    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.into_scoping();
    let options = TransformOptions::default();
    let transformed = Transformer::new(&allocator, Path::new(filename), &options)
        .build_with_scoping(scoping, &mut program);

    if let Some(diagnostic) = transformed.diagnostics.first() {
        return Err(SyntaxError(format!("SyntaxError: {diagnostic}")));
    }

    let body = Codegen::new().build(&program).code;

    // The engine evaluates the prepared code inside `with (scope) { … }`, so the IIFE's promise has to be returned.
    Ok(format!("return {body}"))
}

fn wrap(source: &str) -> String {
    format!("(async () => {{\n{source}\n}})()")
}

fn insert_last_expression_return(wrapped: &str, program: &Program<'_>) -> String {
    let Some(body) = arrow_body(program) else {
        return wrapped.to_owned();
    };
    let Some(Statement::ExpressionStatement(statement)) = body.statements.last() else {
        return wrapped.to_owned();
    };

    let statement_span = statement.span;
    let expression_span = statement.expression.span();
    let expression = &wrapped[expression_span.start as usize..expression_span.end as usize];
    let mut out = String::with_capacity(wrapped.len() + expression.len() + 16);

    out.push_str(&wrapped[..statement_span.start as usize]);
    out.push_str("return (\n");
    out.push_str(expression);
    out.push_str("\n);");
    out.push_str(&wrapped[statement_span.end as usize..]);
    out
}

/// The async arrow function `wrap` put the code in.
fn arrow_body<'a>(program: &'a Program<'a>) -> Option<&'a oxc_ast::ast::FunctionBody<'a>> {
    let Statement::ExpressionStatement(statement) = program.body.first()? else {
        return None;
    };
    let Expression::CallExpression(call) = unparenthesize(&statement.expression) else {
        return None;
    };
    let Expression::ArrowFunctionExpression(arrow) = unparenthesize(&call.callee) else {
        return None;
    };

    match &arrow.body {
        ArrowFunctionBody::FunctionBody(body) => Some(body),
        _ => None,
    }
}

fn unparenthesize<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(paren) => unparenthesize(&paren.expression),
        other => other,
    }
}

pub fn source_type_for(filename: &str) -> SourceType {
    let lower = filename.to_ascii_lowercase();

    if lower.ends_with(".tsx") || lower.ends_with(".jsx") {
        SourceType::tsx()
    } else if lower.ends_with(".mjs") || lower.ends_with(".mts") {
        SourceType::mjs()
    } else {
        SourceType::ts()
    }
}

pub fn strip_types(
    source: &str,
    path: &Path,
    sourcemap: bool,
) -> Result<(String, Option<SourceMap<'static>>), SyntaxError> {
    lower(source, path, sourcemap, false)
}

/// Native plugin JSX defaults to the built-in factory. A module with its own
/// JSX pragmas retains the existing compiler behavior and local runtime.
pub fn strip_plugin_jsx(
    source: &str,
    path: &Path,
    sourcemap: bool,
) -> Result<(String, Option<SourceMap<'static>>), SyntaxError> {
    lower(source, path, sourcemap, true)
}

fn lower(
    source: &str,
    path: &Path,
    sourcemap: bool,
    native_jsx: bool,
) -> Result<(String, Option<SourceMap<'static>>), SyntaxError> {
    let allocator = Allocator::default();
    let source_type = source_type_for(&path.to_string_lossy());
    let parsed = Parser::new(&allocator, source, source_type).parse();

    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(SyntaxError(format!(
            "build couldn't build {}:\n{diagnostic}",
            path.display()
        )));
    }

    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().build(&program).semantic;
    let scoping = semantic.into_scoping();
    let mut options = TransformOptions::default();
    if native_jsx
        && !program
            .comments
            .iter()
            .any(|c| c.content_span().source_text(source).contains("@jsx"))
    {
        options.jsx.runtime = oxc_transformer::JsxRuntime::Classic;
        options.jsx.pragma = Some("bay.ui.element".into());
        options.jsx.pragma_frag = Some("bay.ui.Fragment".into());
    }
    let transformed =
        Transformer::new(&allocator, path, &options).build_with_scoping(scoping, &mut program);

    if let Some(diagnostic) = transformed.diagnostics.first() {
        return Err(SyntaxError(format!(
            "build couldn't build {}:\n{diagnostic}",
            path.display()
        )));
    }

    let generated = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: sourcemap.then(|| path.to_path_buf()),
            ..Default::default()
        })
        .build(&program);
    Ok((generated.code, generated.map.map(SourceMap::into_owned)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_types_and_returns_the_last_expression() {
        let output = prepare("const n: number = 2;\nn * 3", "<exec>").expect("it compiles");

        assert!(!output.contains("number"));
        assert!(output.contains("return ("));
        assert!(output.contains("n * 3"));
        assert!(output.starts_with("return "));
    }

    #[test]
    fn keeps_top_level_await() {
        let output = prepare(
            "const n: number = await Promise.resolve(2);\nn * 3",
            "<exec>",
        )
        .expect("it compiles");

        assert!(output.contains("await Promise.resolve(2)"));
    }

    #[test]
    fn reports_syntax_errors() {
        let error = prepare("const = ;", "<exec>").expect_err("it does not compile");

        assert!(error.0.starts_with("SyntaxError:"));
    }
}
