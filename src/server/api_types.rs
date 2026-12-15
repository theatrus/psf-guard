//! The browser's API types that are generated from the server's response
//! types, so a field added here reaches TypeScript without being typed
//! twice.
//!
//! Each file under `static/src/generated/api/` is written from the Rust
//! types listed in [`FILES`]. The test in this module fails when a file on
//! disk differs from what the types generate; run it with
//! `PSF_GUARD_WRITE_API_TYPES=1` to write the files again.

use std::path::PathBuf;
use ts_rs::{Config, TS};

/// One generated declaration: the type's doc comment and its TypeScript.
type Declaration = fn(&Config) -> String;

fn declaration<T: TS>(config: &Config) -> String {
    format!(
        "{}export {}",
        T::docs().unwrap_or_default(),
        one_field_per_line(&T::decl(config))
    )
}

/// The generated files, each with the types it declares, in order. A type
/// that another type's field uses must be in the same file.
const FILES: &[(&str, &[Declaration])] = &[(
    "mosaic.ts",
    &[
        declaration::<crate::server::sky_coverage::SkyTanWcs>,
        declaration::<crate::server::sky_coverage::SkyPreview>,
        declaration::<crate::server::mosaic_scope::MosaicSource>,
        declaration::<crate::server::mosaic_scope::MosaicPanel>,
        declaration::<crate::server::mosaic_scope::ProjectMosaic>,
        declaration::<crate::server::mosaic_scope::ProjectMosaicResponse>,
    ],
)];

const HEADER: &str = "\
// Generated from the server's Rust types by src/server/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types
";

fn generated_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static/src/generated/api")
}

fn file_text(declarations: &[Declaration]) -> String {
    // The browser reads JSON numbers, so 64-bit integers are numbers there.
    let config = Config::new().with_large_int("number");
    let mut text = String::from(HEADER);
    for declare in declarations {
        text.push('\n');
        text.push_str(&declare(&config));
        text.push('\n');
    }
    text
}

/// A declaration with each field of its object type on a line of its own,
/// indented, so adding a field changes one line of the generated file.
/// `ts-rs` writes undocumented fields on one line and indents nothing.
fn one_field_per_line(declaration: &str) -> String {
    let Some(open) = declaration.find("{ ") else {
        return declaration.to_owned();
    };
    let Some(close) = declaration.rfind('}') else {
        return declaration.to_owned();
    };
    let body = &declaration[open + 1..close];
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut depth = 0usize;
    let mut in_comment = false;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if in_comment {
            field.push(c);
            if field.ends_with("*/") {
                in_comment = false;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'*') => {
                in_comment = true;
                field.push(c);
            }
            '{' | '[' | '(' | '<' => {
                depth += 1;
                field.push(c);
            }
            '}' | ']' | ')' | '>' => {
                depth = depth.saturating_sub(1);
                field.push(c);
            }
            ',' if depth == 0 => {
                fields.push(std::mem::take(&mut field));
            }
            _ => field.push(c),
        }
    }
    let mut text = String::from(&declaration[..open]);
    text.push_str("{\n");
    for field in fields {
        for line in field.trim().lines() {
            // A doc comment's lines keep the one space `ts-rs` gives them.
            let line = line.trim_end();
            if line.starts_with(" *") {
                text.push_str("  ");
                text.push_str(line);
            } else {
                text.push_str("  ");
                text.push_str(line.trim_start());
            }
            if !line.starts_with("/**") && !line.starts_with(" *") {
                text.push(';');
            }
            text.push('\n');
        }
    }
    text.push('}');
    text.push_str(declaration[close + 1..].trim_end());
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_api_types_match_the_rust_types() {
        let write = std::env::var_os("PSF_GUARD_WRITE_API_TYPES").is_some();
        let dir = generated_dir();
        let mut stale = Vec::new();
        for (name, declarations) in FILES {
            let path = dir.join(name);
            let expected = file_text(declarations);
            // Git may check the file out with CRLF line ends on Windows.
            let on_disk = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .replace("\r\n", "\n");
            if on_disk == expected {
                continue;
            }
            if write {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, expected).unwrap();
            } else {
                stale.push(*name);
            }
        }
        assert!(
            stale.is_empty(),
            "These files under static/src/generated/api/ differ from the Rust types: {}. \
             Run `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types` \
             and commit the result.",
            stale.join(", ")
        );
    }

    #[test]
    fn a_declaration_gets_one_field_per_line() {
        assert_eq!(
            one_field_per_line(
                "type A = { a: number, \n/**\n * The b.\n */\nb?: Array<[number, number]>, c: { x: number, y: number, } | null, };"
            ),
            "type A = {\n  a: number;\n  /**\n   * The b.\n   */\n  b?: Array<[number, number]>;\n  c: { x: number, y: number, } | null;\n};"
        );
        assert_eq!(
            one_field_per_line("type B = \"one\" | \"two\";"),
            "type B = \"one\" | \"two\";"
        );
    }
}
