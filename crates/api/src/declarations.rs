//! TypeScript declarations generated from Rust types, written one field
//! per line, with each file importing what it uses from the others.

use std::any::TypeId;
use std::collections::{BTreeMap, HashSet};
use ts_rs::{Config, TypeVisitor, TS};

/// One generated declaration: how to write the type's TypeScript, and how
/// to visit the types it uses.
pub struct Declaration {
    text: fn(&Config) -> String,
    visit: fn(&mut TypeNames),
}

pub const fn declaration<T: TS + 'static>() -> Declaration {
    Declaration {
        text: declaration_text::<T>,
        visit: TypeNames::visit::<T>,
    }
}

/// The type's doc comment and its TypeScript.
fn declaration_text<T: TS>(config: &Config) -> String {
    format!(
        "{}export {}",
        T::docs().unwrap_or_default(),
        one_field_per_line(&T::decl(config))
    )
}

/// Every TypeScript name the declared types use, directly or through their
/// fields, with each distinct declaration given under that name. Two Rust
/// types that share a TypeScript name would otherwise leave one of them
/// undeclared.
struct TypeNames<'a> {
    config: &'a Config,
    visited: HashSet<TypeId>,
    declarations: BTreeMap<String, Vec<String>>,
    /// The Rust type behind each TypeScript name, for messages.
    rust_names: BTreeMap<String, &'static str>,
}

impl TypeVisitor for TypeNames<'_> {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_none() || !self.visited.insert(TypeId::of::<T>()) {
            return;
        }
        let declaration = T::decl(self.config);
        self.rust_names
            .entry(T::ident(self.config))
            .or_insert(std::any::type_name::<T>());
        let known = self.declarations.entry(T::ident(self.config)).or_default();
        if !known.contains(&declaration) {
            known.push(declaration);
        }
        T::visit_dependencies(self);
    }
}

impl TypeNames<'_> {
    /// The names a declared type and its fields use. A function pointer
    /// cannot carry the visitor's lifetime, so this takes it through
    /// [`TypeVisitor::visit`].
    fn visit<T: TS + 'static>(names: &mut TypeNames) {
        <TypeNames as TypeVisitor>::visit::<T>(names);
    }
}

fn config() -> Config {
    // The browser reads JSON numbers, so 64-bit integers are numbers there.
    Config::new().with_large_int("number")
}

/// The name each declaration exports, from its `export type Name`.
fn exported_name(declaration: &str) -> Option<&str> {
    let rest = declaration.split("export type ").nth(1)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Whether `name` appears in `text` as a whole identifier.
fn mentions(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// The text with its `/** ... */` comments removed, so a type named only
/// in a comment is not imported.
fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => rest = &rest[start + end + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Each file's name and text: `header`, an import of every type it uses
/// from the other files, then its declarations.
pub fn files(
    files: &[(&'static str, &[&[Declaration]])],
    header: &str,
) -> Vec<(&'static str, String)> {
    let config = config();
    let bodies: Vec<(&str, Vec<String>)> = files
        .iter()
        .map(|(name, declarations)| {
            let texts = declarations
                .iter()
                .flat_map(|list| list.iter())
                .map(|declaration| (declaration.text)(&config))
                .collect();
            (*name, texts)
        })
        .collect();
    let declared: Vec<(&str, Vec<String>)> = bodies
        .iter()
        .map(|(name, texts)| {
            let names = texts
                .iter()
                .filter_map(|text| exported_name(text).map(str::to_owned))
                .collect();
            (*name, names)
        })
        .collect();
    bodies
        .iter()
        .map(|(name, texts)| {
            let body = without_comments(&texts.join("\n\n"));
            let mut text = String::from(header);
            for (other, names) in &declared {
                if other == name {
                    continue;
                }
                let used: Vec<&str> = names
                    .iter()
                    .map(String::as_str)
                    .filter(|declared| mentions(&body, declared))
                    .collect();
                if used.is_empty() {
                    continue;
                }
                let module = other.trim_end_matches(".ts");
                text.push_str(&format!(
                    "\nimport type {{ {} }} from './{module}';\n",
                    used.join(", ")
                ));
            }
            for declaration in texts {
                text.push('\n');
                text.push_str(declaration);
                text.push('\n');
            }
            (*name, text)
        })
        .collect()
}

/// The TypeScript names that more than one Rust type generates, directly
/// or through their fields.
pub fn shared_names(files: &[(&'static str, &[&[Declaration]])]) -> Vec<String> {
    let config = config();
    let mut names = TypeNames {
        config: &config,
        visited: HashSet::new(),
        declarations: BTreeMap::new(),
        rust_names: BTreeMap::new(),
    };
    for (_, declarations) in files {
        for declaration in declarations.iter().flat_map(|list| list.iter()) {
            (declaration.visit)(&mut names);
        }
    }
    names
        .declarations
        .into_iter()
        .filter(|(_, declarations)| declarations.len() > 1)
        .map(|(name, _)| name)
        .collect()
}

/// The types a declared type uses that no file declares, each as its
/// TypeScript name and, in parentheses, its Rust type.
pub fn undeclared(files: &[(&'static str, &[&[Declaration]])]) -> Vec<String> {
    let config = config();
    let mut names = TypeNames {
        config: &config,
        visited: HashSet::new(),
        declarations: BTreeMap::new(),
        rust_names: BTreeMap::new(),
    };
    let mut declared = HashSet::new();
    for (_, declarations) in files {
        for declaration in declarations.iter().flat_map(|list| list.iter()) {
            (declaration.visit)(&mut names);
            if let Some(name) = exported_name(&(declaration.text)(&config)) {
                declared.insert(name.to_owned());
            }
        }
    }
    names
        .declarations
        .keys()
        .filter(|name| !declared.contains(*name))
        .map(|name| format!("{name} ({})", names.rust_names[name]))
        .collect()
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
    let object_close = matching_brace(declaration, open);
    // A struct with a flattened tagged enum is the struct's fields joined to
    // a union of the variants: `{ … } & ({ … } | { … })`. The fields get a
    // line each, then the variants do.
    if let Some(object_close) = object_close
        && let Some(union) = declaration[object_close + 1..]
            .trim_start()
            .strip_prefix("& (")
        && let Some(union) = union.trim_end().trim_end_matches(';').strip_suffix(')')
    {
        let fields = one_field_per_line(&format!("{};", &declaration[..=object_close]));
        let variants = one_variant_per_line(&format!("type U = {union};"));
        let variants = variants
            .strip_prefix("type U =")
            .unwrap_or(&variants)
            .trim_end_matches(';');
        return format!("{} & ({variants}\n);", fields.trim_end_matches(';'));
    }
    // A union of objects, such as a tagged enum, gets a line for each
    // variant instead.
    if object_close != Some(close) {
        return one_variant_per_line(declaration);
    }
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
    // An enum's newtype variant, such as `{ "bp_rp": number }`, ends without
    // a comma.
    if !field.trim().is_empty() {
        fields.push(field);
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

/// A union with each variant on a line of its own:
/// `type A =\n  | { … }\n  | { … };`.
fn one_variant_per_line(declaration: &str) -> String {
    let Some(equals) = declaration.find(" = ") else {
        return declaration.to_owned();
    };
    let body = declaration[equals + 3..].trim_end().trim_end_matches(';');
    let mut variants = Vec::new();
    let mut variant = String::new();
    let mut depth = 0usize;
    for c in body.chars() {
        match c {
            '{' | '[' | '(' | '<' => depth += 1,
            '}' | ']' | ')' | '>' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                variants.push(std::mem::take(&mut variant).trim().to_owned());
                continue;
            }
            _ => {}
        }
        variant.push(c);
    }
    variants.push(variant.trim().to_owned());
    if variants.len() < 2 {
        return declaration.to_owned();
    }
    let mut text = format!("{} =", &declaration[..equals]);
    for variant in variants {
        text.push_str("\n  | ");
        // A flattened field's doc comment puts a line break in a variant.
        let lines: Vec<&str> = variant
            .lines()
            .map(|line| {
                let line = line.trim_end();
                // A doc comment's lines keep the one space `ts-rs` gives them.
                if line.starts_with(" *") {
                    line
                } else {
                    line.trim_start()
                }
            })
            .collect();
        text.push_str(&lines.join("\n    "));
    }
    text.push(';');
    text
}

/// The index of the `}` that closes the `{` at `open`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            one_field_per_line("type C = { \"kind\": \"a\", x: number, } | { \"kind\": \"b\" };"),
            "type C =\n  | { \"kind\": \"a\", x: number, }\n  | { \"kind\": \"b\" };"
        );
        assert_eq!(
            one_field_per_line("type D = \"solar\" | { \"bp_rp\": number };"),
            "type D = \"solar\" | {\n  \"bp_rp\": number;\n};"
        );
        assert_eq!(
            one_field_per_line(
                "type E = { key: string, } & ({ \"by\": \"a\" } | { \"by\": \"b\", n: number, });"
            ),
            "type E = {\n  key: string;\n} & (\n  | { \"by\": \"a\" }\n  | { \"by\": \"b\", n: number, }\n);"
        );
    }
}
