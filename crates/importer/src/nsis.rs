//! The NSIS lane reads source text only. It never invokes MakeNSIS, follows
//! includes, expands variables, or opens any referenced payload.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::inno::ImportOptions;
use crate::report::{
    ConvertedSummary, Finding, ImportOutcome, ImportReport, NsisFileReference, NsisReview,
    OutcomeCounts, RecoveredIdentity, SourceLocation,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 4096;
const MAX_FILES: usize = 1024;
const MAX_FINDINGS: usize = 256;

pub fn preview_nsis_project(options: &ImportOptions) -> Result<ImportReport, String> {
    let source = &options.source;
    if !source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("nsi"))
    {
        return Err("Choose an NSIS .nsi script file".into());
    }
    let file = source
        .file_name()
        .ok_or("Choose an NSIS .nsi script file")?
        .to_string_lossy()
        .into_owned();
    let requested_root = options.root.as_deref().unwrap_or_else(|| {
        source
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    });
    let root = requested_root
        .canonicalize()
        .map_err(|error| format!("Could not open the project root: {error}"))?;
    let real = source
        .canonicalize()
        .map_err(|error| format!("Could not open the NSIS script: {error}"))?;
    if !root.is_dir() || !real.starts_with(&root) {
        return Err("The NSIS script must be inside the selected project root".into());
    }
    let meta = fs::symlink_metadata(source)
        .map_err(|error| format!("Could not read the NSIS script: {error}"))?;
    if !meta.is_file() || meta.file_type().is_symlink() || is_reparse_point(&meta) {
        return Err("The NSIS script must be a regular file, not a link".into());
    }
    let mut bytes = Vec::new();
    File::open(&real)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read the NSIS script: {error}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The NSIS script exceeds the 2 MiB inspection limit".into());
    }
    let text = decode_source(&bytes)?;
    inspect(&file, &text)
}

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn decode_source(bytes: &[u8]) -> Result<String, String> {
    let invalid = "Use an NSIS script saved as UTF-8 or as UTF-16 LE with a BOM.";
    let text = if let Some(utf16) = bytes.strip_prefix(b"\xff\xfe") {
        let (pairs, tail) = utf16.as_chunks::<2>();
        if !tail.is_empty() {
            return Err(invalid.into());
        }
        let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&units).map_err(|_| invalid.to_string())?
    } else {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        String::from_utf8(bytes.to_vec()).map_err(|_| invalid.to_string())?
    };
    if text.chars().any(|ch| ch == '\0' || ch == '\u{fffe}') {
        return Err(invalid.into());
    }
    Ok(text)
}

struct Scan<'a> {
    file: &'a str,
    findings: Vec<Finding>,
    globals_seen: BTreeSet<String>,
    name: Option<String>,
    review: NsisReview,
}

impl Scan<'_> {
    fn note(&mut self, line: usize, section: &str, code: &str, message: &str) {
        let location = Some(SourceLocation {
            file: self.file.into(),
            line,
            section: section.into(),
            key: None,
        });
        if self.findings.len() < MAX_FINDINGS {
            self.findings
                .push(Finding::blocked(code, message, location));
        } else if self.findings.len() == MAX_FINDINGS {
            self.findings.push(Finding::blocked(
                "nsis.finding-limit",
                "More findings were omitted. Review the full script in the original editor.",
                location,
            ));
        }
    }

    fn global(&mut self, key: &str, args: &[String], line: usize) {
        let first = self.globals_seen.insert(key.into());
        let value = single_arg(args).filter(|value| {
            !value.is_empty()
                && !value.contains("${")
                && !value.contains("$(")
                && (key != "name" || !value.contains('$'))
                && (key != "requestexecutionlevel"
                    || matches!(
                        value.to_ascii_lowercase().as_str(),
                        "none" | "user" | "highest" | "admin"
                    ))
        });
        if !first || value.is_none() {
            self.note(
                line,
                "Installer settings",
                "nsis.ambiguous-setting",
                "A setting repeats or needs an expression. Confirm its final value in NSIS.",
            );
        }
        let value = if first { value } else { None };
        *match key {
            "name" => &mut self.name,
            "installdir" => &mut self.review.declared_install_dir,
            "outfile" => &mut self.review.declared_out_file,
            _ => &mut self.review.requested_execution_level,
        } = value;
    }

    fn finish(self) -> ImportReport {
        ImportReport {
            schema_version: 1,
            tool: "nsis".into(),
            source: self.file.into(),
            outcome: ImportOutcome::from_findings(&self.findings),
            counts: OutcomeCounts::from(self.findings.as_slice()),
            identity: self.name.map(|name| RecoveredIdentity {
                name,
                ..Default::default()
            }),
            converted: ConvertedSummary::default(),
            manifest_valid: false,
            manifest: None,
            installforge_review: None,
            nsis_review: Some(self.review),
            wix_review: None,
            advanced_installer_review: None,
            findings: self.findings,
        }
    }
}

fn single_arg(args: &[String]) -> Option<String> {
    match args {
        [arg] => Some(arg.clone()),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Section,
    Uninstall,
    Function,
}

fn inspect(file: &str, text: &str) -> Result<ImportReport, String> {
    let mut scan = Scan {
        file,
        findings: vec![Finding::manual(
            "nsis.preview-only",
            "This report shows declarations in the selected script, not what the installer does. Rebuild the required settings and test the exact old and new installers in Windows.",
            None,
        )],
        globals_seen: BTreeSet::new(),
        name: None,
        review: NsisReview::default(),
    };
    let mut block = None;
    let mut skipped = Vec::new();
    let mut output = None;
    let mut comment = false;
    let mut continuation = false;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if line.len() > MAX_LINE_BYTES {
            return Err(format!(
                "NSIS script line {number} exceeds the 4096-byte inspection limit."
            ));
        }
        let was_continuation = continuation;
        let words = tokenize(line, &mut comment);
        continuation = !comment && line.trim_end().ends_with('\\');
        if was_continuation || continuation {
            if !was_continuation {
                scan.note(
                    number,
                    "Script",
                    "nsis.continuation",
                    "A continued instruction was skipped. Review the complete instruction in NSIS.",
                );
            }
            output = None;
            continue;
        }
        let Some(words) = words else {
            scan.note(
                number,
                "Script",
                "nsis.unreadable-line",
                "A line uses quoting or an escape that this review cannot read.",
            );
            output = None;
            continue;
        };
        let Some((token, args)) = words.split_first() else {
            continue;
        };
        let token = token.to_ascii_lowercase();
        if token.starts_with('!') {
            match token.as_str() {
                "!macro" => skipped.push("!macroend"),
                "!if" | "!ifdef" | "!ifndef" | "!ifmacrodef" | "!ifmacrondef" => {
                    skipped.push("!endif")
                }
                "!macroend" | "!endif" => match skipped.pop() {
                    Some(expected) if expected == token => {}
                    _ => {
                        return Err(format!(
                            "NSIS script line {number} closes an unknown preprocessor block."
                        ))
                    }
                },
                _ => {}
            }
            if skipped.len() > 64 {
                return Err("The NSIS script nests more than 64 preprocessor blocks.".into());
            }
            scan.note(number, "Preprocessor", "nsis.preprocessor",
                "Review includes, macros, and compile-time commands in NSIS. AppWrap did not read or run them.");
            output = None;
            continue;
        }
        if !skipped.is_empty() {
            continue;
        }
        match token.as_str() {
            "section" if block.is_none() => {
                let label = args.iter().find(|arg| !arg.starts_with('/'));
                block = if label.is_some_and(|value| {
                    let v = value.to_ascii_lowercase();
                    v == "uninstall" || v.starts_with("un.")
                }) {
                    scan.note(
                        number,
                        "Uninstall",
                        "nsis.uninstall",
                        "Review which files, settings, and shortcuts the uninstaller removes.",
                    );
                    Some(Block::Uninstall)
                } else {
                    if args.iter().any(|arg| arg.starts_with('/'))
                        || label.is_some_and(|v| v.contains('$'))
                    {
                        scan.note(number, "Section", "nsis.section-options",
                            "Review section selection and names. This report does not reproduce components.");
                    }
                    Some(Block::Section)
                };
                output = None;
            }
            "sectionend" if matches!(block, Some(Block::Section | Block::Uninstall)) => {
                block = None;
                output = None;
            }
            "function" if block.is_none() => {
                block = Some(Block::Function);
                scan.note(number, "Function", "nsis.function",
                    "This function was skipped. Review callbacks, custom actions, and their effects in NSIS.");
                output = None;
            }
            "functionend" if block == Some(Block::Function) => {
                block = None;
                output = None;
            }
            "section" | "sectionend" | "function" | "functionend" => {
                return Err(format!(
                    "The NSIS block ending at line {number} is not supported."
                ));
            }
            _ if matches!(block, Some(Block::Function | Block::Uninstall)) => {}
            "name" | "installdir" | "outfile" | "requestexecutionlevel" if block.is_none() => {
                scan.global(&token, args, number);
            }
            "setoutpath" if block == Some(Block::Section) => {
                output = single_arg(args).filter(|value| {
                    !value.is_empty() && !value.contains("${") && !value.contains("$(")
                });
                if output.is_none() {
                    scan.note(
                        number,
                        "Files",
                        "nsis.output-expression",
                        "Review the expression that chooses the output folder.",
                    );
                }
            }
            "file" if block == Some(Block::Section) => {
                if scan.review.files.len() >= MAX_FILES {
                    scan.note(
                        number,
                        "Files",
                        "nsis.file-limit",
                        "Only the first 1024 simple file references are shown.",
                    );
                    continue;
                }
                if let Some(path) = single_arg(args).filter(|value| {
                    !value.is_empty() && !value.starts_with('/') && !value.contains(['*', '?', '$'])
                }) {
                    if output.is_none() {
                        scan.note(number, "Files", "nsis.destination-unknown",
                            "No simple preceding output folder was identified. Verify this file's destination in NSIS.");
                    }
                    scan.review.files.push(NsisFileReference {
                        path,
                        preceding_out_path: output.clone(),
                        line: number,
                    });
                } else {
                    scan.note(number, "Files", "nsis.file-expression",
                        "File switches, patterns, variables, and multiple sources were not expanded.");
                }
            }
            _ => {
                scan.note(
                    number,
                    "Script",
                    "nsis.unmapped-directive",
                    "Review this instruction in NSIS. Its behavior was not imported.",
                );
                // Unknown commands can jump, call a function, or change the working folder.
                output = None;
            }
        }
    }
    if comment || continuation || !skipped.is_empty() || block.is_some() {
        return Err(
            "The NSIS script ended inside a block, comment, or continued instruction.".into(),
        );
    }
    Ok(scan.finish())
}

/// NSIS supports matching double, single, or backtick quotes. Backslashes in a
/// file name are literal. Escapes and attached quoted tokens need manual
/// review; silently guessing their values would corrupt the source inventory.
fn tokenize(line: &str, block_comment: &mut bool) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut tail = line;
    loop {
        if *block_comment {
            if let Some((_, remainder)) = tail.split_once("*/") {
                *block_comment = false;
                tail = remainder;
            } else {
                return Some(words);
            }
        }
        tail = tail.trim_start();
        let Some(first) = tail.chars().next() else {
            return Some(words);
        };
        if first == ';' || first == '#' {
            return Some(words);
        }
        if let Some(rest) = tail.strip_prefix("/*") {
            tail = rest;
            *block_comment = true;
            continue;
        }
        let word;
        if matches!(first, '"' | '\'' | '\u{60}') {
            let (value, rest) = tail[first.len_utf8()..].split_once(first)?;
            if rest
                .chars()
                .next()
                .is_some_and(|ch| !ch.is_whitespace() && ch != ';' && ch != '#')
            {
                return None;
            }
            word = value;
            tail = rest;
        } else {
            let end = tail
                .find(|ch: char| ch.is_whitespace() || ch == ';' || ch == '#')
                .unwrap_or(tail.len());
            word = &tail[..end];
            if word.contains(['"', '\'', '\u{60}']) || word.contains("/*") {
                return None;
            }
            tail = &tail[end..];
        }
        if word.contains("$\\") || word.ends_with('$') {
            return None;
        }
        words.push(word.into());
    }
}
