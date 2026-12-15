//! Inventory one Advanced Installer XML document, without evaluating MSI behavior.

use crate::report::{
    AdvancedInstallerDirectory, AdvancedInstallerFile, AdvancedInstallerReview, ConvertedSummary,
    Finding, ImportOutcome, ImportReport, OutcomeCounts, RecoveredIdentity, Severity,
    SourceLocation,
};
use crate::xml_source::{self, MAX_DEPTH, MAX_NODES};
use crate::ImportOptions;
use quick_xml::{
    events::{BytesStart, Event},
    name::ResolveResult,
    reader::NsReader,
    XmlVersion,
};
use std::collections::BTreeMap;

const PREFIX: &str = "caphyon.advinst.msicomp.";
const MAX_ITEMS: usize = 2048;
const MAX_FINDINGS: usize = 256;

pub fn preview_advanced_installer_project(options: &ImportOptions) -> Result<ImportReport, String> {
    if !options
        .source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("aip"))
    {
        return Err("Choose an Advanced Installer .aip source file, not an MSI or EXE.".into());
    }
    let file = options
        .source
        .file_name()
        .ok_or("Choose an Advanced Installer .aip source file.")?
        .to_string_lossy();
    let xml = xml_source::read(options, "Advanced Installer")?;
    inspect(&file, xml.strip_prefix('\u{feff}').unwrap_or(&xml))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Root,
    Properties,
    Directories,
    Files,
    Components,
    Row,
    Skip,
}

struct Review<'a> {
    source: &'a str,
    module_known: bool,
    omit_inventory: bool,
    has_tables: bool,
    details: AdvancedInstallerReview,
    properties: BTreeMap<&'static str, Option<String>>,
    findings: Vec<Finding>,
}

impl Review<'_> {
    fn note(&mut self, severity: Severity, line: usize, section: &str, code: &str, text: &str) {
        let location = Some(SourceLocation {
            file: self.source.into(),
            line,
            section: section.into(),
            key: None,
        });
        if self.findings.len() < MAX_FINDINGS {
            self.findings
                .push(Finding::new(severity, code, text, location));
        } else if self.findings.len() == MAX_FINDINGS {
            self.findings.push(Finding::blocked(
                "aip.finding-limit",
                "More findings were omitted. Review the full source.",
                location,
            ));
        }
    }

    fn table(&mut self, cid: &str, line: usize) -> Kind {
        let (severity, section, code, message) = match cid.strip_prefix(PREFIX) {
            Some("MsiPropsComponent") => return Kind::Properties,
            Some("MsiDirsComponent") => return Kind::Directories,
            Some("MsiFilesComponent") => return Kind::Files,
            Some("MsiCompsComponent") => return Kind::Components,
            Some("MsiCustActComponent" | "MsiControlEventComponent" | "MsiInstExSeqComponent" | "MsiInstallUISequenceComponent") =>
                (Severity::Blocked, "Actions", "aip.actions", "Review custom actions, dialog events, and installer order. No action was run."),
            Some("MsiRemoveFileComponent" | "MsiRemoveFolderComponent" | "MsiRemoveFoldersComponent") =>
                (Severity::Blocked, "Removal", "aip.removal", "Review removal rules and the effect on user files separately."),
            Some("FragmentComponent" | "MsiBinaryComponent" | "MsiPrereqComponent" | "PrerequisitesComponent" | "MsiSynchronizeComponent") =>
                (Severity::Blocked, "External sources", "aip.external", "Review fragments, linked content, and dependencies. No referenced file was opened."),
            Some("MsiUpgradeComponent" | "MultipleInstancesComponent") =>
                (Severity::Blocked, "Upgrade", "aip.upgrade", "Review upgrade and instance rules. This report does not establish an upgrade path."),
            Some(_) =>
                (Severity::Manual, "Other table", "aip.unreviewed-table", "AppWrap did not read this table. Check it in Advanced Installer."),
            None =>
                (Severity::Blocked, "Other table", "aip.unrecognized-table", "This is not a recognized Advanced Installer table."),
        };
        self.note(severity, line, section, code, message);
        Kind::Skip
    }

    fn row(
        &mut self,
        kind: Kind,
        attrs: &BTreeMap<String, String>,
        line: usize,
    ) -> Result<(), String> {
        let get = |key: &str| attrs.get(key).filter(|value| !value.trim().is_empty());
        let literal = |key: &str| get(key).filter(|value| !expression(value)).cloned();
        let variant = ["Condition", "MultiBuildValue", "Builds", "Build"]
            .iter()
            .any(|key| get(key).is_some());
        if kind == Kind::Properties {
            let key = match get("Property").map(String::as_str) {
                Some("ProductName") => "ProductName",
                Some("ProductVersion") => "ProductVersion",
                Some("Manufacturer") => "Manufacturer",
                Some("UpgradeCode") => "UpgradeCode",
                Some("APPDIR" | "TARGETDIR") => {
                    if variant || literal("Value").is_none() {
                        self.note(Severity::Blocked, line, "Directories", "aip.unresolved-directory",
                            "An installation directory property depends on the build or uses an expression. AppWrap did not resolve it.");
                    }
                    return Ok(());
                }
                _ => return Ok(()),
            };
            let value = (!variant).then(|| literal("Value")).flatten();
            if value.is_none() {
                self.note(
                    Severity::Blocked,
                    line,
                    "Product",
                    "aip.unresolved-property",
                    "A product value is missing or depends on a build or expression.",
                );
            }
            if self.properties.insert(key, value).is_some() {
                self.properties.insert(key, None);
                self.note(
                    Severity::Blocked,
                    line,
                    "Product",
                    "aip.duplicate-property",
                    "This property has more than one row. AppWrap did not choose a value.",
                );
            }
            return Ok(());
        }
        if variant {
            self.note(
                Severity::Blocked,
                line,
                "Files and folders",
                "aip.conditional-row",
                "This row depends on a condition or build. AppWrap did not use it.",
            );
            return Ok(());
        }
        if kind == Kind::Components {
            return Ok(());
        }
        if self.details.directories.len() + self.details.files.len() >= MAX_ITEMS {
            return Err("source exceeds the inventory limit".into());
        }
        if kind == Kind::Files {
            let (Some(id), Some(source)) = (literal("File"), literal("SourcePath")) else {
                self.note(Severity::Blocked, line, "Files", "aip.unresolved-file", "This file has no direct source or uses an expression. AppWrap omitted the row.");
                return Ok(());
            };
            let declared_name = literal("FileName");
            let component_id = literal("Component_");
            if (declared_name.is_none() && get("FileName").is_some())
                || (component_id.is_none() && get("Component_").is_some())
                || get("SelfReg").is_some_and(|value| value != "false" && value != "0")
            {
                self.note(Severity::Blocked, line, "Files", "aip.file-behavior", "Review this file name, component, or automatic registration in Advanced Installer.");
            }
            self.details.files.push(AdvancedInstallerFile {
                id,
                source,
                declared_name,
                component_id,
                line,
            });
        } else {
            let Some(id) = literal("Directory") else {
                self.note(
                    Severity::Blocked,
                    line,
                    "Directories",
                    "aip.unresolved-directory",
                    "This directory has no literal ID. AppWrap omitted the row.",
                );
                return Ok(());
            };
            let default_dir = literal("DefaultDir");
            let parent_id = literal("Directory_Parent");
            if (default_dir.is_none() && get("DefaultDir").is_some())
                || (parent_id.is_none() && get("Directory_Parent").is_some())
            {
                self.note(
                    Severity::Blocked,
                    line,
                    "Directories",
                    "aip.unresolved-directory",
                    "This directory uses an expression. AppWrap did not resolve its path.",
                );
            }
            self.details.directories.push(AdvancedInstallerDirectory {
                id,
                default_dir,
                parent_id,
                line,
            });
        }
        Ok(())
    }

    fn finish(mut self) -> ImportReport {
        if self.omit_inventory {
            self.details.directories.clear();
            self.details.files.clear();
            self.properties.clear();
        }
        if self.module_known && !self.omit_inventory && !self.has_tables {
            self.note(
                Severity::Blocked,
                1,
                "Project",
                "aip.no-tables",
                "No selected MSI tables were found. Open the source project for review.",
            );
        }
        let mut take = |key| self.properties.remove(key).flatten();
        self.details.declared_upgrade_code = take("UpgradeCode");
        let identity = RecoveredIdentity {
            name: take("ProductName").unwrap_or_default(),
            version: take("ProductVersion").unwrap_or_default(),
            publisher: take("Manufacturer").unwrap_or_default(),
            ..RecoveredIdentity::default()
        };
        ImportReport {
            schema_version: 1,
            tool: "advanced-installer".into(),
            source: self.source.into(),
            outcome: ImportOutcome::from_findings(&self.findings),
            counts: OutcomeCounts::from(self.findings.as_slice()),
            identity: (identity != RecoveredIdentity::default()).then_some(identity),
            converted: ConvertedSummary::default(),
            manifest_valid: false,
            manifest: None,
            installforge_review: None,
            nsis_review: None,
            wix_review: None,
            advanced_installer_review: Some(self.details),
            findings: self.findings,
        }
    }
}

fn expression(value: &str) -> bool {
    value.contains(['<', '>', '*', '?'])
        || value.contains("$(")
        || value.contains("${")
        || value.contains("!(")
        || (value.contains('[') && value.contains(']'))
}

fn read_attrs(tag: &BytesStart<'_>) -> Result<BTreeMap<String, String>, &'static str> {
    let mut attrs = BTreeMap::new();
    for token in tag.attributes() {
        let attr = token.map_err(|_| "invalid or repeated attribute")?;
        if attrs.len() >= 64 || attr.value.len() > 16_384 {
            return Err("attributes exceed inspection limits");
        }
        let value = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| "invalid attribute value or entity")?;
        attrs.insert(attr.key.as_ref().to_owned(), value.into_owned());
    }
    Ok(attrs)
}

fn inspect(file: &str, xml: &str) -> Result<ImportReport, String> {
    let lines: Vec<_> = xml.match_indices('\n').map(|(index, _)| index).collect();
    let mut reader = NsReader::from_str(xml);
    let mut stack = Vec::new();
    let mut seen_root = false;
    let mut seen_declaration = false;
    let mut count = 0;
    let mut result = Review {
        source: file,
        module_known: false,
        omit_inventory: false,
        has_tables: false,
        details: AdvancedInstallerReview::default(),
        properties: BTreeMap::new(),
        findings: vec![Finding::manual(
            "aip.preview-only",
            "This report lists selected declarations. It does not create a project or calculate where files will install.",
            None,
        )],
    };
    loop {
        let position = reader.buffer_position() as usize;
        let line = lines.partition_point(|&offset| offset < position) + 1;
        let invalid =
            |description: &str| format!("Advanced Installer XML, line {line}: {description}");
        let (ns, event) = reader
            .read_resolved_event()
            .map_err(|_| invalid("invalid XML"))?;
        let open = matches!(event, Event::Start(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(invalid("source exceeds XML structure limits"));
                }
                let local = tag.local_name();
                let name = local.as_ref();
                let unbound = matches!(ns, ResolveResult::Unbound);
                let attrs = read_attrs(&tag).map_err(invalid)?;
                let frame = match (stack.last().copied(), unbound, name) {
                    (None, true, "DOCUMENT") if !seen_root => {
                        if attrs.get("Type").map(String::as_str) != Some("Advanced Installer") {
                            return Err(invalid("not an Advanced Installer project document"));
                        }
                        let version = attrs
                            .get("version")
                            .filter(|value| {
                                !value.is_empty()
                                    && value.len() <= 32
                                    && value.split('.').all(|part| {
                                        !part.is_empty()
                                            && part.bytes().all(|byte| byte.is_ascii_digit())
                                    })
                            })
                            .ok_or_else(|| invalid("missing or invalid project version"))?;
                        result.details.format_version = version.clone();
                        result.details.declared_module = attrs
                            .get("Modules")
                            .filter(|value| value.len() <= 64)
                            .cloned()
                            .unwrap_or_default();
                        result.module_known = matches!(
                            result.details.declared_module.as_str(),
                            "simple" | "professional" | "enterprise"
                        );
                        if !result.module_known {
                            result.note(Severity::Blocked, line, "Project", "aip.unsupported-module",
                                "AppWrap could not identify a supported MSI project type. It did not list any files or folders.");
                        }
                        seen_root = true;
                        Kind::Root
                    }
                    (None, _, _) if seen_root => return Err(invalid("multiple root elements")),
                    (None, _, _) => {
                        return Err(invalid("not an Advanced Installer .aip XML document"))
                    }
                    (Some(Kind::Root), _, _) if !result.module_known => Kind::Skip,
                    (Some(Kind::Root), true, "COMPONENT") => {
                        let table = result.table(attrs.get("cid").map_or("", String::as_str), line);
                        result.has_tables |= table != Kind::Skip;
                        table
                    }
                    (
                        Some(
                            kind @ (Kind::Properties
                            | Kind::Directories
                            | Kind::Files
                            | Kind::Components),
                        ),
                        true,
                        "ROW",
                    ) => {
                        result
                            .row(kind, &attrs, line)
                            .map_err(|err| invalid(&err))?;
                        Kind::Row
                    }
                    (Some(Kind::Skip), _, _) => Kind::Skip,
                    _ => {
                        result.note(Severity::Blocked, line, "Source", "aip.unmapped-element",
                            "This XML element is not a recognized declaration. AppWrap did not evaluate it.");
                        Kind::Skip
                    }
                };
                if open {
                    stack.push(frame);
                }
            }
            Event::End(_) => {
                stack
                    .pop()
                    .ok_or_else(|| invalid("unexpected closing tag"))?;
            }
            Event::Decl(declaration) => {
                if seen_declaration
                    || seen_root
                    || !declaration.version().is_ok_and(|value| value == "1.0")
                    || declaration.encoding().is_some_and(|value| {
                        !value.is_ok_and(|encoding| encoding.eq_ignore_ascii_case("UTF-8"))
                    })
                {
                    return Err(invalid("only UTF-8 XML 1.0 is supported"));
                }
                seen_declaration = true;
            }
            Event::DocType(_) => {
                return Err(invalid(
                    "document types and external entities are not allowed",
                ))
            }
            Event::PI(_) => {
                result.omit_inventory = true;
                result.note(
                    Severity::Blocked,
                    line,
                    "Source",
                    "aip.processing-instruction",
                    "AppWrap did not run the XML processing instruction. It omitted the inventory.",
                );
            }
            Event::Text(text) if text.as_ref().bytes().all(|byte| byte.is_ascii_whitespace()) => (),
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if stack.is_empty() {
                    return Err(invalid("content outside the XML root"));
                }
                result.note(
                    Severity::Blocked,
                    line,
                    "Source",
                    "aip.unmapped-text",
                    "AppWrap did not read the embedded XML text or data.",
                );
            }
            Event::Eof => break,
            _ => (),
        }
    }
    if !seen_root || !stack.is_empty() {
        return Err("The Advanced Installer XML root is missing or not closed.".into());
    }
    Ok(result.finish())
}
