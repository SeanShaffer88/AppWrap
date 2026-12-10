//! Flat parsing of preprocessed Inno Setup lines into typed sections/entries.

use std::collections::BTreeMap;

use crate::preprocess::ProcessedLine;
use crate::report::{Finding, SourceLocation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub key: String,
    pub value: String,
    pub location: SourceLocation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub section: String,
    pub parameters: Vec<Parameter>,
    /// File/line of the first parameter (or of the line for degenerate lines).
    pub location: SourceLocation,
}

impl Entry {
    pub fn get(&self, key: &str) -> Option<&Parameter> {
        self.parameters
            .iter()
            .find(|parameter| parameter.key.eq_ignore_ascii_case(key))
    }
}

#[derive(Debug, Default)]
pub struct ParsedProject {
    pub entries: Vec<Entry>,
    pub sections: BTreeMap<String, usize>,
}

impl ParsedProject {
    pub fn entries_in(&self, section: &str) -> impl Iterator<Item = &Entry> + '_ {
        let wanted = section.to_ascii_lowercase();
        self.entries
            .iter()
            .filter(move |entry| entry.section.eq_ignore_ascii_case(&wanted))
    }
}

/// Inno Setup treats a line whose first non-whitespace character is `;` as a
/// comment. There is no trailing inline comment syntax: in entry sections a
/// `;` always separates parameters.
fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with(';')
}

/// Detect an Inno line continuation: a line whose (unquoted) trailing
/// backslash means "join the next line".
fn has_continuation(line: &str) -> bool {
    let trimmed = line.trim_end();
    if !trimmed.ends_with('\\') {
        return false;
    }
    // Count unescaped double quotes before the backslash; an odd count means
    // the backslash is inside a string literal, not a continuation.
    let mut quotes = 0usize;
    for ch in trimmed[..trimmed.len() - 1].chars() {
        if ch == '"' {
            quotes += 1;
        }
    }
    quotes.is_multiple_of(2)
}

/// Join continuation lines (`... \` followed by the next line) before
/// comment stripping. Origin (file, line) is that of the first physical line.
fn join_continuations(lines: &[ProcessedLine]) -> Vec<ProcessedLine> {
    let mut joined: Vec<ProcessedLine> = Vec::with_capacity(lines.len());
    let mut pending: Option<ProcessedLine> = None;
    for line in lines {
        let combined_text = match &mut pending {
            Some(accumulated) => {
                accumulated.text.push(' ');
                accumulated.text.push_str(line.text.trim_start());
                std::mem::take(&mut accumulated.text)
            }
            None => line.text.clone(),
        };
        let origin_line = pending
            .as_ref()
            .map(|pending| pending.line)
            .unwrap_or(line.line);
        let origin_file = pending
            .as_ref()
            .map(|pending| pending.file.clone())
            .unwrap_or_else(|| line.file.clone());
        if has_continuation(&combined_text) {
            let without_backslash = combined_text[..combined_text.trim_end().len() - 1].to_string();
            pending = Some(ProcessedLine {
                file: origin_file,
                line: origin_line,
                text: without_backslash,
            });
            continue;
        }
        joined.push(ProcessedLine {
            file: origin_file,
            line: origin_line,
            text: combined_text,
        });
        pending = None;
    }
    if let Some(accumulated) = pending {
        joined.push(accumulated);
    }
    joined
}

/// Split a line into `;`-separated parameter chunks, respecting quotes.
/// Returns chunks with their offsets so later value positions remain close
/// to the original line.
fn split_parameters(line: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut in_quotes = false;
    let mut start = 0;
    for (index, byte) in line.bytes().enumerate() {
        match byte {
            b'"' => in_quotes = !in_quotes,
            b';' if !in_quotes => {
                chunks.push(line[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    chunks.push(line[start..].trim());
    chunks
        .into_iter()
        .filter(|chunk| !chunk.is_empty())
        .collect()
}

pub fn parse_project(lines: &[ProcessedLine]) -> (ParsedProject, Vec<Finding>) {
    let mut project = ParsedProject::default();
    let mut findings = Vec::new();
    let mut section = String::new();

    let lines = join_continuations(lines);
    for processed in &lines {
        let text = processed.text.trim().to_string();
        if text.is_empty() || is_comment(&text) {
            continue;
        }
        if let Some(inner) = text
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = inner.trim().to_string();
            *project
                .sections
                .entry(section.to_ascii_lowercase())
                .or_insert(0) += 1;
            continue;
        }
        if section.is_empty() {
            findings.push(Finding::blocked(
                "inno.content-before-section",
                format!("line {}: content before any [section]", processed.line),
                Some(SourceLocation {
                    file: processed.file.clone(),
                    line: processed.line,
                    section: String::new(),
                    key: None,
                }),
            ));
            continue;
        }

        if section.eq_ignore_ascii_case("setup") {
            // [Setup] uses Key=Value with a single pair per line.
            match text.split_once('=') {
                Some((key, value)) => {
                    let key = key.trim().to_string();
                    let location = SourceLocation {
                        file: processed.file.clone(),
                        line: processed.line,
                        section: section.clone(),
                        key: Some(key.clone()),
                    };
                    project.entries.push(Entry {
                        section: section.clone(),
                        parameters: vec![Parameter {
                            key,
                            value: unquote(value.trim()).to_string(),
                            location: location.clone(),
                        }],
                        location,
                    });
                }
                None => findings.push(Finding::blocked(
                    "inno.setup-syntax",
                    format!("[Setup] line {} is not Key=Value: '{text}'", processed.line),
                    Some(SourceLocation {
                        file: processed.file.clone(),
                        line: processed.line,
                        section: section.clone(),
                        key: None,
                    }),
                )),
            }
            continue;
        }

        // Every other section: `Param: value; Param: value; …`
        let mut parameters = Vec::new();
        for chunk in split_parameters(&text) {
            match chunk.split_once(':') {
                Some((key, value)) => {
                    let key = key.trim().to_string();
                    let location = SourceLocation {
                        file: processed.file.clone(),
                        line: processed.line,
                        section: section.clone(),
                        key: Some(key.clone()),
                    };
                    parameters.push(Parameter {
                        key,
                        value: unquote(value.trim()).to_string(),
                        location,
                    });
                }
                None => findings.push(Finding::manual(
                    "inno.parameter-syntax",
                    format!("entry content '{chunk}' is not 'Name: value' — review it manually"),
                    Some(SourceLocation {
                        file: processed.file.clone(),
                        line: processed.line,
                        section: section.clone(),
                        key: None,
                    }),
                )),
            }
        }
        if parameters.is_empty() {
            continue;
        }
        let location = parameters[0].location.clone();
        project.entries.push(Entry {
            section: section.clone(),
            parameters,
            location,
        });
    }
    (project, findings)
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}
