//! A bounded WiX source inventory. No MSBuild, WiX build, import, binding, or payload reads.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

use crate::inno::ImportOptions;
use crate::report::{
    ConvertedSummary, Finding, ImportOutcome, ImportReport, OutcomeCounts, RecoveredIdentity,
    SourceLocation, WixDirectory, WixFeature, WixFile, WixReview,
};

const WIX_NS: &str = "http://wixtoolset.org/schemas/v4/wxs";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_NODES: usize = 16_384;
const MAX_DEPTH: usize = 32;
const MAX_FINDINGS: usize = 256;
const MAX_ITEMS: usize = 2048;

pub fn preview_wix_project(options: &ImportOptions) -> Result<ImportReport, String> {
    let source = &options.source;
    if !source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wxs"))
    {
        return Err(
            "Choose a WiX .wxs source file. Do not use .wixproj, .msi, or WixSharp C#.".into(),
        );
    }
    let file = source
        .file_name()
        .ok_or("Choose a WiX .wxs source file")?
        .to_string_lossy();
    let root = options
        .root
        .as_deref()
        .or_else(|| source.parent().filter(|path| !path.as_os_str().is_empty()))
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .map_err(|error| format!("Could not open the project root: {error}"))?;
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("Could not open the WiX source: {error}"))?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if !metadata.is_file() || metadata.file_type().is_symlink() || reparse {
        return Err("The WiX source must be a regular file, not a link".into());
    }
    let real = source
        .canonicalize()
        .map_err(|error| format!("Could not open the WiX source: {error}"))?;
    if !root.is_dir() || !real.starts_with(&root) {
        return Err("The WiX source must be inside the selected project root".into());
    }
    let mut bytes = Vec::new();
    File::open(&real)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read the WiX source: {error}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The WiX source exceeds the 4 MiB inspection limit".into());
    }
    let xml = std::str::from_utf8(&bytes)
        .map_err(|_| "Save a copy of the WiX source as UTF-8 XML before review.")?;
    inspect(&file, xml.strip_prefix('\u{feff}').unwrap_or(xml))
}

#[derive(PartialEq, Eq)]
enum Kind {
    Root,
    Package,
    Fragment,
    Directory,
    Component,
    ComponentGroup,
    Feature,
    File,
    Skipped,
}

struct Frame {
    kind: Kind,
    directory_id: Option<String>,
}

struct Review<'a> {
    file: &'a str,
    findings: Vec<Finding>,
    identity: Option<RecoveredIdentity>,
    review: WixReview,
    package_count: usize,
    conditional: bool,
}

impl Review<'_> {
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
                "wix.finding-limit",
                "More findings were omitted. Review the complete source.",
                location,
            ));
        }
    }

    fn read(
        &mut self,
        tag: &BytesStart<'_>,
        in_wix_namespace: bool,
        parent: Option<&Frame>,
        line: usize,
    ) -> Result<Frame, String> {
        let local = tag.local_name();
        let name: &str = local.as_ref();
        let mut frame = Frame {
            kind: Kind::Skipped,
            directory_id: None,
        };
        if parent.is_none() && (!in_wix_namespace || name != "Wix") {
            return Err("Choose WiX source with the wixtoolset.org v4 XML namespace. WiX 3 and compiled MSI packages are not supported.".into());
        }
        if parent.is_some_and(|p| p.kind == Kind::Skipped) {
            return Ok(frame);
        }
        if !in_wix_namespace {
            self.note(
                line,
                "Extension",
                "wix.extension",
                "Review this WiX extension separately. Its elements and effects were not read.",
            );
            return Ok(frame);
        }
        let parent_kind = parent.map(|p| &p.kind);
        let mut attrs = BTreeMap::new();
        for attr in tag.attributes() {
            let attr = attr.map_err(|_| "A WiX attribute is invalid or repeated")?;
            let key: &str = attr.key.as_ref();
            if key == "xmlns" || key.starts_with("xmlns:") {
                continue;
            }
            if attrs.len() >= 64 || attr.value.len() > 4096 {
                return Err("WiX attributes exceed inspection limits".into());
            }
            let value = attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|_| "A WiX value contains an invalid entity")?;
            attrs.insert(key.to_owned(), value.into_owned());
        }
        frame.kind = match (parent_kind, name) {
            (None, "Wix") => Kind::Root,
            (Some(Kind::Root), "Package") => Kind::Package,
            (Some(Kind::Root), "Fragment") => Kind::Fragment,
            (
                Some(Kind::Package | Kind::Fragment | Kind::Directory),
                "Directory" | "StandardDirectory" | "DirectoryRef",
            ) => Kind::Directory,
            (
                Some(Kind::Package | Kind::Fragment | Kind::Directory | Kind::ComponentGroup),
                "Component",
            ) => Kind::Component,
            (Some(Kind::Package | Kind::Fragment), "ComponentGroup") => Kind::ComponentGroup,
            (Some(Kind::Package | Kind::Feature | Kind::Fragment), "Feature") => Kind::Feature,
            (Some(Kind::Package | Kind::Directory | Kind::Component), "File") => Kind::File,
            (_, "Bundle" | "Module" | "Patch") => {
                self.note(
                    line,
                    "Package",
                    "wix.unsupported-package",
                    "AppWrap cannot review this package type as a WiX MSI project.",
                );
                return Ok(frame);
            }
            (
                _,
                "CustomAction" | "CustomActionRef" | "InstallExecuteSequence" | "InstallUISequence",
            ) => {
                self.note(
                    line,
                    "Actions",
                    "wix.custom-action",
                    "Review installer actions and their order. No action was read or run.",
                );
                return Ok(frame);
            }
            (_, "MajorUpgrade" | "Upgrade" | "UpgradeVersion") => {
                self.note(
                    line,
                    "Upgrade",
                    "wix.upgrade",
                    "Review the upgrade and removal behavior on Windows before switching.",
                );
                return Ok(frame);
            }
            (
                _,
                "Files" | "ComponentGroupRef" | "ComponentRef" | "FeatureRef" | "FeatureGroupRef",
            ) => {
                self.note(line, "References", "wix.link-required",
                    "AppWrap did not expand a file group or link another declaration. Check all of its files and conditions.");
                return Ok(frame);
            }
            _ => {
                self.note(
                    line,
                    "Source",
                    "wix.unmapped-element",
                    "Review this declaration in WiX. Its behavior was not imported.",
                );
                return Ok(frame);
            }
        };
        let inherited_directory = parent.and_then(|p| p.directory_id.clone());
        match frame.kind {
            Kind::Root => {}
            Kind::Package => {
                self.package_count += 1;
                if self.package_count > 1 {
                    return Err(
                        "A WiX review needs at most one Package in the selected file".into(),
                    );
                }
                self.identity = Some(RecoveredIdentity {
                    name: literal(&attrs, "Name").unwrap_or_default(),
                    version: literal(&attrs, "Version").unwrap_or_default(),
                    publisher: literal(&attrs, "Manufacturer").unwrap_or_default(),
                    ..Default::default()
                });
                self.review.declared_package_id = literal(&attrs, "Id");
                self.review.declared_scope = literal(&attrs, "Scope");
                self.review.declared_upgrade_code = literal(&attrs, "UpgradeCode");
            }
            Kind::Fragment => {
                self.note(line, "Fragment", "wix.fragment",
                    "This fragment may not be linked to the output package. Its declarations are not an install plan.");
            }
            Kind::Directory => {
                frame.directory_id = literal(&attrs, "Id");
                if name == "DirectoryRef" {
                    self.note(
                        line,
                        "Directory",
                        "wix.directory-ref",
                        "This directory reference was not resolved against other source files.",
                    );
                }
                if let Some(id) = &frame.directory_id {
                    if self.review.directories.len() >= MAX_ITEMS {
                        return Err("WiX directory inventory exceeds 2048 entries".into());
                    }
                    self.review.directories.push(WixDirectory {
                        id: id.clone(),
                        name: literal(&attrs, "Name"),
                        parent_id: inherited_directory,
                        kind: name.into(),
                        line,
                    });
                }
            }
            Kind::Component | Kind::ComponentGroup => {
                // An explicit override supersedes the lexical parent. If there is
                // also a subdirectory expression, the intended directory is unknown.
                frame.directory_id = if attrs.contains_key("Subdirectory") {
                    None
                } else if attrs.contains_key("Directory") {
                    literal(&attrs, "Directory")
                } else {
                    inherited_directory
                };
            }
            Kind::File => {
                if let Some(source) =
                    literal(&attrs, "Source").filter(|value| !value.contains(['*', '?']))
                {
                    if self.review.files.len() >= MAX_ITEMS {
                        return Err("WiX file inventory exceeds 2048 entries".into());
                    }
                    self.review.files.push(WixFile {
                        source,
                        name: literal(&attrs, "Name"),
                        directory_id: inherited_directory,
                        line,
                    });
                } else {
                    self.note(line, "Files", "wix.file-source",
                        "This file does not have a simple explicit source path. Review the source and binding settings.");
                }
            }
            Kind::Feature => {
                if let Some(id) = literal(&attrs, "Id") {
                    if self.review.features.len() >= MAX_ITEMS {
                        return Err("WiX feature inventory exceeds 2048 entries".into());
                    }
                    self.review.features.push(WixFeature {
                        id,
                        title: literal(&attrs, "Title"),
                        line,
                    });
                }
            }
            Kind::Skipped => {}
        }
        let known: &[&str] = match frame.kind {
            Kind::Root => &[],
            Kind::Package => &[
                "Name",
                "Version",
                "Manufacturer",
                "Id",
                "Scope",
                "UpgradeCode",
            ],
            Kind::Fragment => &["Id"],
            Kind::Directory => &["Id", "Name"],
            Kind::Component => &["Id", "Guid", "Directory", "KeyPath"],
            Kind::ComponentGroup => &["Id", "Directory"],
            Kind::Feature => &["Id", "Title"],
            Kind::File => &["Id", "Source", "Name", "KeyPath"],
            Kind::Skipped => &[],
        };
        if attrs.keys().any(|key| !known.contains(&key.as_str())) {
            self.note(
                line,
                "Settings",
                "wix.unmapped-attribute",
                "Review additional settings on this declaration. The report does not copy them.",
            );
        }
        if attrs.values().any(|value| is_expression(value)) {
            self.note(
                line,
                "Settings",
                "wix.unresolved-expression",
                "AppWrap did not expand a variable, localized value, or installer property.",
            );
        }
        Ok(frame)
    }

    fn finish(mut self) -> ImportReport {
        if self.conditional {
            self.identity = None;
            self.review = WixReview::default();
            self.findings.push(Finding::blocked(
                "wix.conditional-inventory",
                "The source contains a conditional. The inventory was omitted to avoid mixing alternative declarations.",
                None,
            ));
        }
        if self.package_count == 0 {
            self.findings.push(Finding::blocked(
                "wix.no-package",
                "No WiX MSI Package is declared in this file. Review the main .wxs file too.",
                None,
            ));
        }
        ImportReport {
            schema_version: 1,
            tool: "wix".into(),
            source: self.file.into(),
            identity: self.identity,
            converted: ConvertedSummary::default(),
            manifest_valid: false,
            manifest: None,
            installforge_review: None,
            nsis_review: None,
            wix_review: Some(self.review),
            outcome: ImportOutcome::from_findings(&self.findings),
            counts: OutcomeCounts::from(self.findings.as_slice()),
            findings: self.findings,
        }
    }
}

fn is_expression(value: &str) -> bool {
    value.contains("$(")
        || value.contains("!(")
        || value.contains("${")
        || (value.contains('[') && value.contains(']'))
}

fn literal(attrs: &BTreeMap<String, String>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .filter(|value| !value.trim().is_empty() && !is_expression(value))
        .cloned()
}

fn inspect(file: &str, xml: &str) -> Result<ImportReport, String> {
    let lines: Vec<_> = xml.match_indices('\n').map(|(index, _)| index).collect();
    let mut reader = NsReader::from_str(xml);
    let mut stack = Vec::new();
    let mut root_seen = false;
    let mut declaration = false;
    let mut count = 0;
    let mut result = Review {
        file,
        findings: vec![Finding::manual(
            "wix.preview-only",
            "This report lists literal declarations in one source file. Review them and test on Windows before switching.",
            None,
        )],
        identity: None,
        review: WixReview::default(),
        package_count: 0,
        conditional: false,
    };
    loop {
        let pos = reader.buffer_position() as usize;
        let line = lines.partition_point(|&offset| offset < pos) + 1;
        let invalid = |message: &str| format!("WiX XML, line {line}: {message}");
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|_| invalid("invalid XML"))?;
        let start = matches!(event, Event::Start(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                if stack.is_empty() && root_seen {
                    return Err(invalid("multiple root elements"));
                }
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(invalid("source exceeds XML structure limits"));
                }
                root_seen = true;
                let is_wix =
                    matches!(namespace, ResolveResult::Bound(uri) if uri.as_ref() == WIX_NS);
                let frame = result
                    .read(&tag, is_wix, stack.last(), line)
                    .map_err(|err| invalid(&err))?;
                if start {
                    stack.push(frame);
                }
            }
            Event::End(_) => {
                stack
                    .pop()
                    .ok_or_else(|| invalid("unexpected closing tag"))?;
            }
            Event::Decl(decl) => {
                if declaration
                    || root_seen
                    || !decl.version().is_ok_and(|version| version == "1.0")
                    || decl.encoding().is_some_and(|value| {
                        !value.is_ok_and(|encoding| encoding.eq_ignore_ascii_case("UTF-8"))
                    })
                {
                    return Err(invalid("only UTF-8 XML 1.0 is supported"));
                }
                declaration = true;
            }
            Event::DocType(_) => {
                return Err(invalid(
                    "document types and external entities are not allowed",
                ))
            }
            Event::PI(pi) => {
                let target = pi.target().to_ascii_lowercase();
                result.conditional |= matches!(
                    target.as_str(),
                    "if" | "ifdef"
                        | "ifndef"
                        | "elseif"
                        | "else"
                        | "endif"
                        | "foreach"
                        | "endforeach"
                );
                result.note(
                    line,
                    "Preprocessor",
                    "wix.preprocessor",
                    "AppWrap did not open includes or execute a preprocessor instruction.",
                );
            }
            Event::Text(text) if !text.as_ref().bytes().all(|byte| byte.is_ascii_whitespace()) => {
                if stack.is_empty() {
                    return Err(invalid("text outside the XML root"));
                }
                result.note(
                    line,
                    "Source",
                    "wix.unmapped-text",
                    "Review this text in WiX. Its value or behavior was not imported.",
                );
            }
            Event::CData(_) | Event::GeneralRef(_) => {
                if stack.is_empty() {
                    return Err(invalid("content outside the XML root"));
                }
                result.note(
                    line,
                    "Source",
                    "wix.unmapped-text",
                    "Review this content in WiX. Its value or behavior was not imported.",
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_seen || !stack.is_empty() {
        return Err("The WiX XML root is missing or not closed".into());
    }
    Ok(result.finish())
}
