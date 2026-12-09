//! A minimal, read-only Inno Setup preprocessor pass.
//!
//! What is supported (and why it is safe):
//! - `#define Name <literal>` where the value is a quoted string or a bare
//!   token. Values are substituted textually into later lines. Nothing is
//!   executed; a define whose value is a function call is recorded as
//!   *unsupported* and reported where it is used.
//! - `#ifdef` / `#ifndef` / `#else` / `#endif` decided purely by which names
//!   have been defined so far.
//! - `#include "relative.iss"` resolved only as a static, quoted, relative
//!   path under the project roots supplied by the caller. Absolute paths,
//!   `..`, `<angle>` includes, and preprocessor defines inside the include
//!   target's name are rejected. Nesting is capped and cycles are refused.
//! - `#undef Name`.
//!
//! Everything else — function-valued defines, `#if` expressions, `#pragma`,
//! `#error`, external preprocessors — is reported, never evaluated.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::report::{Finding, Severity, SourceLocation};

const MAX_INCLUDE_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefineValue {
    /// Substitutes textually for `{#Name}`.
    Literal(String),
    /// The define exists but its value is not a literal (e.g. a function
    /// call like `GetStringFileInfo(...)`). Reported at the use site.
    Unsupported(String),
}

/// A preprocessed logical line with its origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessedLine {
    /// Display path relative to the project root when possible.
    pub file: String,
    /// 1-based line in the original file.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Preprocessor {
    pub defines: BTreeMap<String, DefineValue>,
    pub lines: Vec<ProcessedLine>,
    pub findings: Vec<Finding>,
}

impl Preprocessor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process(&mut self, entry: &Path, root: &Path) -> Result<(), String> {
        let canonical_root = fs::canonicalize(root)
            .map_err(|error| format!("project root {}: {error}", root.display()))?;
        let canonical_entry = fs::canonicalize(entry)
            .map_err(|error| format!("project file {}: {error}", entry.display()))?;
        if !canonical_entry.starts_with(&canonical_root) {
            return Err(format!(
                "project file {} is outside the project root {}",
                canonical_entry.display(),
                canonical_root.display()
            ));
        }
        self.process_file(&canonical_entry, &canonical_root, 0, &mut Vec::new());
        Ok(())
    }

    fn process_file(&mut self, file: &Path, root: &Path, depth: usize, stack: &mut Vec<PathBuf>) {
        if depth > MAX_INCLUDE_DEPTH {
            self.findings.push(Finding::blocked(
                "inno.include-depth",
                format!(
                    "include depth exceeds {MAX_INCLUDE_DEPTH} levels at {}",
                    file.display()
                ),
                Some(SourceLocation {
                    file: display_path(file, root),
                    line: 0,
                    section: String::new(),
                    key: None,
                }),
            ));
            return;
        }
        if stack.iter().any(|parent| parent == file) {
            self.findings.push(Finding::blocked(
                "inno.include-cycle",
                format!("include cycle detected at {}", file.display()),
                Some(SourceLocation {
                    file: display_path(file, root),
                    line: 0,
                    section: String::new(),
                    key: None,
                }),
            ));
            return;
        }
        stack.push(file.to_path_buf());

        let raw = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) => {
                self.findings.push(Finding::blocked(
                    "inno.read-failed",
                    format!("could not read {}: {error}", file.display()),
                    None,
                ));
                stack.pop();
                return;
            }
        };
        let display = display_path(file, root);
        let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        // Conditional stack. frame = (active, parent_active, condition_true, else_seen).
        let mut conditionals: Vec<(bool, bool, bool, bool)> = Vec::new();
        for (index, raw_line) in text.lines().enumerate() {
            let line_number = index + 1;
            let trimmed = raw_line.trim();
            if trimmed.starts_with('#') {
                self.handle_directive(
                    trimmed,
                    file,
                    &display,
                    line_number,
                    root,
                    depth,
                    stack,
                    &mut conditionals,
                );
                continue;
            }
            if !conditionals.iter().all(|frame| frame.0) {
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with(';') {
                continue;
            }
            self.lines.push(ProcessedLine {
                file: display.clone(),
                line: line_number,
                text: raw_line.to_string(),
            });
        }
        if !conditionals.is_empty() {
            self.findings.push(Finding::blocked(
                "inno.unterminated-conditional",
                format!("{display}: #ifdef/#ifndef without matching #endif"),
                Some(SourceLocation {
                    file: display.clone(),
                    line: 0,
                    section: String::new(),
                    key: None,
                }),
            ));
        }
        stack.pop();
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_directive(
        &mut self,
        trimmed: &str,
        file: &Path,
        display: &str,
        line_number: usize,
        root: &Path,
        depth: usize,
        stack: &mut Vec<PathBuf>,
        conditionals: &mut Vec<(bool, bool, bool, bool)>,
    ) {
        let location = |key: Option<&str>, section: &str| SourceLocation {
            file: display.to_string(),
            line: line_number,
            section: section.to_string(),
            key: key.map(str::to_string),
        };
        let body = trimmed[1..].trim();
        let mut parts = body.splitn(2, char::is_whitespace);
        let directive = parts.next().unwrap_or("").to_ascii_lowercase();
        let argument = parts.next().unwrap_or("").trim();
        let parent_active = conditionals.iter().all(|frame| frame.0);
        match directive.as_str() {
            "define" => {
                if !parent_active {
                    return;
                }
                match parse_define(argument) {
                    Some((name, value)) => {
                        self.defines.insert(name, value);
                    }
                    None => {
                        self.findings.push(Finding::blocked(
                            "inno.define-syntax",
                            format!("could not parse #define '{argument}'"),
                            Some(location(None, "preprocessor")),
                        ));
                    }
                }
            }
            "undef" => {
                if !parent_active {
                    return;
                }
                self.defines.remove(argument);
            }
            "ifdef" | "ifndef" => {
                let name = argument;
                let defined = self.defines.contains_key(name);
                let condition = if directive == "ifdef" {
                    defined
                } else {
                    !defined
                };
                let active = parent_active && condition;
                conditionals.push((active, parent_active, condition, false));
            }
            "else" => {
                if let Some(frame) = conditionals.last_mut() {
                    if frame.3 {
                        self.findings.push(Finding::blocked(
                            "inno.duplicate-else",
                            "duplicate #else in one conditional block",
                            Some(location(None, "preprocessor")),
                        ));
                    }
                    frame.0 = frame.1 && !frame.2;
                    frame.3 = true;
                } else {
                    self.findings.push(Finding::blocked(
                        "inno.else-without-if",
                        "#else without a matching #ifdef/#ifndef",
                        Some(location(None, "preprocessor")),
                    ));
                }
            }
            "endif" | "end" => {
                if conditionals.pop().is_none() {
                    self.findings.push(Finding::blocked(
                        "inno.endif-without-if",
                        "#endif without a matching #ifdef/#ifndef",
                        Some(location(None, "preprocessor")),
                    ));
                }
            }
            "include" => {
                if !parent_active {
                    return;
                }
                match resolve_include(argument, file, root) {
                    Ok(path) => self.process_file(&path, root, depth + 1, stack),
                    Err(message) => {
                        self.findings.push(Finding::blocked(
                            "inno.include",
                            message,
                            Some(location(None, "preprocessor")),
                        ));
                    }
                }
            }
            "error" => {
                self.findings.push(Finding::blocked(
                    "inno.error-directive",
                    format!("#error {argument}"),
                    Some(location(None, "preprocessor")),
                ));
            }
            "pragma" => {
                self.findings.push(Finding::manual(
                    "inno.pragma",
                    format!("#pragma {argument} was ignored (compiler directive, not evaluated)"),
                    Some(location(None, "preprocessor")),
                ));
            }
            _ => {
                self.findings.push(Finding {
                    severity: Severity::Blocked,
                    code: "inno.unknown-directive".into(),
                    message: format!("unsupported preprocessor directive '#{directive}'"),
                    location: Some(location(None, "preprocessor")),
                });
            }
        }
    }

    /// Like [`Preprocessor::resolve_value`], but for cosmetic strings (finish
    /// descriptions): unresolvable tokens are reported at `Info` severity and
    /// left in place instead of blocking the entry. Load-bearing values must
    /// keep using [`Preprocessor::resolve_value`].
    pub fn resolve_value_lenient(
        &self,
        raw: &str,
        location: &SourceLocation,
    ) -> (String, Vec<Finding>) {
        self.resolve_value_impl(raw, location, true)
    }

    /// Substitute `{#Name}` tokens in a raw entry value. Returns the resolved
    /// value; unsupported or unknown defines are reported and the result keeps
    /// the token so the caller can refuse to use the value.
    pub fn resolve_value(&self, raw: &str, location: &SourceLocation) -> (String, Vec<Finding>) {
        self.resolve_value_impl(raw, location, false)
    }

    fn resolve_value_impl(
        &self,
        raw: &str,
        location: &SourceLocation,
        lenient: bool,
    ) -> (String, Vec<Finding>) {
        let make = |code: &str, message: String, loc: SourceLocation| Finding {
            severity: if lenient {
                Severity::Info
            } else {
                Severity::Blocked
            },
            code: code.into(),
            message,
            location: Some(loc),
        };
        let mut findings = Vec::new();
        let mut output = String::with_capacity(raw.len());
        let mut rest = raw;
        loop {
            match rest.find("{#") {
                None => {
                    output.push_str(rest);
                    break;
                }
                Some(index) => {
                    // Leave escaped braces `{{` alone.
                    if index > 0 && rest.as_bytes()[index - 1] == b'{' {
                        output.push_str(&rest[..index + 2]);
                        rest = &rest[index + 2..];
                        continue;
                    }
                    output.push_str(&rest[..index]);
                    let after = &rest[index + 2..];
                    match after.find('}') {
                        Some(end) => {
                            let name = &after[..end];
                            match self.defines.get(name) {
                                Some(DefineValue::Literal(value)) => {
                                    output.push_str(value);
                                }
                                Some(DefineValue::Unsupported(reason)) => {
                                    findings.push(make(
                                        "inno.define-not-literal",
                                        format!(
                                            "define '{name}' is not a literal ({reason}); refusing to guess its value"
                                        ),
                                        location.clone(),
                                    ));
                                    output.push_str(&format!("{{#{name}}}"));
                                }
                                None => {
                                    findings.push(make(
                                        "inno.unknown-define",
                                        format!("unknown define '{name}'"),
                                        location.clone(),
                                    ));
                                    output.push_str(&format!("{{#{name}}}"));
                                }
                            }
                            rest = &after[end + 1..];
                        }
                        None => {
                            findings.push(Finding::blocked(
                                "inno.unterminated-define",
                                "unterminated {#define} token",
                                Some(location.clone()),
                            ));
                            output.push_str(&rest[index..]);
                            rest = "";
                            break;
                        }
                    }
                }
            }
        }
        // Inno escapes a literal brace as `{{` / `}}`.
        let output = output.replace("{{", "{").replace("}}", "}");
        (output, findings)
    }
}

fn parse_define(argument: &str) -> Option<(String, DefineValue)> {
    let mut name_end = 0;
    for (index, byte) in argument.bytes().enumerate() {
        let valid = byte == b'_' || byte.is_ascii_alphanumeric();
        if !valid {
            break;
        }
        name_end = index + 1;
    }
    if name_end == 0 {
        return None;
    }
    let name = argument[..name_end].to_string();
    let value = argument[name_end..].trim();
    if value.is_empty() {
        return Some((name, DefineValue::Literal(String::new())));
    }
    if value.starts_with('"') {
        let closing = value.rfind('"')?;
        if closing == 0 {
            return None;
        }
        return Some((name, DefineValue::Literal(value[1..closing].to_string())));
    }
    if value
        .chars()
        .any(|c| matches!(c, '(' | ')' | '{' | '}' | '[' | ']'))
        || value.contains(char::is_whitespace)
    {
        // Something like `GetStringFileInfo(...)` or `A + B`: not a literal.
        return Some((
            name,
            DefineValue::Unsupported(format!("'{value}' requires the Inno preprocessor")),
        ));
    }
    Some((name, DefineValue::Literal(value.to_string())))
}

fn resolve_include(argument: &str, including_file: &Path, root: &Path) -> Result<PathBuf, String> {
    if argument.contains('<') || argument.contains('>') {
        return Err(
            "angle-bracket includes are not supported; use a quoted relative include".into(),
        );
    }
    let raw = argument.trim();
    let inner = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or_else(|| "#include requires a quoted file name".to_string())?;
    if inner.contains("{#") {
        return Err("#include file names may not contain defines".into());
    }
    let candidate = Path::new(inner);
    if candidate.is_absolute()
        || candidate
            .components()
            .any(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
    {
        return Err(format!(
            "include '{inner}' is absolute; only quoted relative includes are supported"
        ));
    }
    if candidate
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!(
            "include '{inner}' escapes its folder; .. is not allowed"
        ));
    }
    let base = including_file.parent().unwrap_or(root);
    let canonical_root = fs::canonicalize(root)
        .map_err(|error| format!("project root {}: {error}", root.display()))?;
    for directory in [base.to_path_buf(), canonical_root.clone()] {
        let joined = directory.join(candidate);
        match fs::canonicalize(&joined) {
            Ok(canonical) if canonical.starts_with(&canonical_root) => return Ok(canonical),
            Ok(_) => {
                return Err(format!(
                    "include '{inner}' resolves outside the project root"
                ))
            }
            Err(_) => continue,
        }
    }
    Err(format!(
        "include '{inner}' was not found under {}",
        base.display()
    ))
}

fn display_path(file: &Path, root: &Path) -> String {
    file.strip_prefix(root)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| file.to_string_lossy().into_owned())
}
