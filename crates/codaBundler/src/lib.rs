//! 纯 Rust 编译期构建辅助库：基于 `oxc` 提供单文件 TS 去类型转译
//! 与 `@coda/bot` 白名单受限多文件 ESM 打包，彻底消除 `build.rs` 对外部 JS 运行时的依赖。
#![allow(non_snake_case, non_upper_case_globals)]

mod bundle;

use oxc::{
    allocator::Allocator,
    codegen::{Codegen, CodegenOptions},
    parser::Parser,
    semantic::SemanticBuilder,
    span::SourceType,
    transformer::{TransformOptions, Transformer},
};
use std::path::Path;

pub use bundle::{bundleBotPolicy, bundleWorkerEsm};

pub(crate) fn sourceTypeFor(path: &str) -> Result<SourceType, String> {
    if path.ends_with(".ts") || path.ends_with(".mts") {
        Ok(SourceType::ts())
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        Ok(SourceType::mjs())
    } else {
        Err(format!("仅支持 TS/JS ESM 模块：{path}"))
    }
}

pub(crate) fn formatDiagnostics(
    label: &str,
    diagnostics: &[oxc::diagnostics::OxcDiagnostic],
) -> String {
    let items: Vec<String> = diagnostics
        .iter()
        .take(5)
        .map(|d| format!("{label}: {d}"))
        .collect();
    if items.is_empty() {
        format!("{label} 语法无效")
    } else {
        items.join("\n")
    }
}

/// 将单文件 TypeScript/JavaScript ESM 模块去类型并输出保留 `export` 的标准 ESM JS 代码。
pub fn transpileTsModule(source: &str, relPath: &str) -> Result<String, String> {
    let sourceType = sourceTypeFor(relPath)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, sourceType).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics(relPath, &parsed.diagnostics));
    }
    let mut program = parsed.program;
    if sourceType.is_typescript() {
        let semantic = SemanticBuilder::new().build(&program);
        if !semantic.diagnostics.is_empty() {
            return Err(formatDiagnostics(relPath, &semantic.diagnostics));
        }
        let scoping = semantic.semantic.into_scoping();
        let options = TransformOptions::default();
        let transformed = Transformer::new(&allocator, Path::new(relPath), &options)
            .build_with_scoping(scoping, &mut program);
        if !transformed.diagnostics.is_empty() {
            return Err(formatDiagnostics(relPath, &transformed.diagnostics));
        }
    }
    let code = Codegen::new()
        .with_options(CodegenOptions::default())
        .build(&program)
        .code;
    Ok(code)
}
