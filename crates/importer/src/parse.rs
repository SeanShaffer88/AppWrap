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
    pub fn entries_in(&self, section: &str) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(move |entry| entry.section.eq_ignore_ascii_case(section))
    }
}

fn strip_comment(line: &str) -> &str {
    // A semicolon starts a comment only outside double-quoted strings and
    // only when preceded by start-of-line or whitespace (Inno convention).
    let bytes = line.as_bytes();
    let mut in_quotes = false;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => in_quotes = !in_quotes,
            b';' if !in_quotes => {
                if index == 0 || bytes[index - 1] == b' ' || bytes[index - 1] == b'\t' {
                    return line[..index].trim_end();
                }
            }
            _ => {}
        }
        index += 1;
    }
    line.trim_end()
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

    for processed in lines {
        let text = strip_comment(processed.text.trim()).trim().to_string();
        if text.is_empty() {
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
                None => findings.push(Finding::blocked(
                    "inno.parameter-syntax",
                    format!("entry parameter '{chunk}' is not 'Name: value'"),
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
