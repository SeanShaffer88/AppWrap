//! Read-only review of InstallForge XML project files. Never open a referenced
//! payload, resolve InstallForge variables, or infer an AppWrap manifest.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::inno::ImportOptions;
use crate::report::{
    ConvertedSummary, Finding, ImportOutcome, ImportReport, InstallForgeReview, OutcomeCounts,
    RecoveredIdentity, SourceFileReference, SourceLocation,
};

const MAX_PROJECT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_NODES: usize = 16_384;
const MAX_DEPTH: usize = 24;
const MAX_FIELDS: usize = 64;
const MAX_REVIEW_FIELD: usize = 4096;

#[derive(Default)]
struct Element {
    name: String,
    attributes: BTreeMap<String, String>,
    text: String,
    children: Vec<Element>,
    line: usize,
}

impl Element {
    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(String::as_str)
    }

    fn field(&self, name: &str) -> String {
        self.child(name)
            .filter(|node| node.children.is_empty())
            .map_or_else(String::new, |node| node.text.trim().to_owned())
    }

    fn loc(&self, file: &str) -> Option<SourceLocation> {
        Some(SourceLocation {
            file: file.into(),
            line: self.line,
            section: self.name.clone(),
            key: None,
        })
    }
}

/// Read a chosen .ifp file, without opening any file it references.
pub fn preview_installforge_project(options: &ImportOptions) -> Result<ImportReport, String> {
    let source = &options.source;
    let file = source
        .file_name()
        .ok_or("Choose an InstallForge .ifp project file")?
        .to_string_lossy()
        .into_owned();
    if !source
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ifp"))
    {
        return Err("Choose an InstallForge .ifp project file".into());
    }
    let requested_root = options.root.as_deref().unwrap_or_else(|| {
        source
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    });
    let root = requested_root
        .canonicalize()
        .map_err(|error| format!("Could not open the project root: {error}"))?;
    if !root.is_dir() {
        return Err("The project root must be a folder".into());
    }
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("Could not open the project file: {error}"))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
        return Err("The project file must be a regular file, not a link".into());
    }
    let canonical_source = source
        .canonicalize()
        .map_err(|error| format!("Could not open the project file: {error}"))?;
    if !canonical_source.starts_with(&root) {
        return Err("The project file is outside the selected project root".into());
    }
    let mut bytes = Vec::new();
    File::open(&canonical_source)
        .and_then(|file| file.take(MAX_PROJECT_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read the project file: {error}"))?;
    if bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err("The project exceeds the 4 MiB inspection limit".into());
    }
    inspect_installforge(&file, &bytes)
}

fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn inspect_installforge(file: &str, bytes: &[u8]) -> Result<ImportReport, String> {
    let xml = std::str::from_utf8(bytes)
        .map_err(|_| "Only UTF-8 InstallForge XML projects are supported. Open and save a copy in InstallForge 1.5 or later.")?;
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    if !xml.trim_start().starts_with('<') {
        return Err("Legacy binary and non-XML .ifp files are not supported. Open the project and save a copy in InstallForge 1.5 or later.".into());
    }
    let root = parse_xml(xml)?;
    if root.name != "InstallForgeProject" || !root.attributes.is_empty() {
        return Err("The file is not an InstallForge XML project".into());
    }
    let mut findings = vec![Finding::manual(
        "installforge.preview-only",
        "This is a review, not a conversion. Choose an AppWrap package ID, select the app folder, and rebuild the marked settings before testing on Windows.",
        None,
    )];
    let metadata = root.child("Metadata");
    let format_version = metadata
        .and_then(|node| node.attr("projectFileVersion"))
        .unwrap_or_default()
        .to_owned();
    if format_version != "2.0" {
        findings.push(Finding::blocked(
            "installforge.project-version",
            "Only InstallForge XML project format 2.0 is supported. Save a format 2.0 copy in InstallForge before trying again.",
            metadata.and_then(|node| node.loc(file)),
        ));
        return Ok(report(file, None, None, findings));
    }
    check_children(
        &root,
        &[
            "Metadata",
            "ProductInformation",
            "InstallerConfiguration",
            "UninstallerConfiguration",
            "VisualUpdateConfiguration",
            "BuildConfiguration",
        ],
        file,
        &mut findings,
    );
    let product = root.child("ProductInformation");
    let identity = product.map(|node| RecoveredIdentity {
        name: node.field("Name"),
        version: node.field("Version"),
        publisher: node.field("CompanyName"),
        ..RecoveredIdentity::default()
    });
    if let Some(product) = product {
        check_children(
            product,
            &["Name", "Version", "CompanyName", "WebURI"],
            file,
            &mut findings,
        );
        if identity.as_ref().is_some_and(|fields| {
            fields.name.is_empty() || fields.version.is_empty() || fields.publisher.is_empty()
        }) {
            findings.push(Finding::manual(
                "installforge.incomplete-identity",
                "Confirm the product name, version, and publisher before making a package.",
                product.loc(file),
            ));
        }
    }

    let mut review = InstallForgeReview {
        format_version,
        compiler_version: metadata
            .and_then(|node| node.attr("productVersion"))
            .map(str::to_owned),
        default_install_path: None,
        allow_path_edit: None,
        files: Vec::new(),
    };
    if let Some(installer) = root.child("InstallerConfiguration") {
        check_children(
            installer,
            &[
                "Prerequisites",
                "UserInterface",
                "InstallationFiles",
                "Languages",
                "Variables",
                "Commands",
                "Registry",
                "Shortcuts",
                "Serials",
                "SplashScreen",
                "License",
                "Finish",
            ],
            file,
            &mut findings,
        );
        if let Some(files) = installer.child("InstallationFiles") {
            review.default_install_path = files.attr("defaultInstallationPath").map(str::to_owned);
            review.allow_path_edit = match files.attr("isDefaultInstallationPathAlterable") {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            };
            for row in &files.children {
                if row.name != "InstallationFile"
                    || !row.children.is_empty()
                    || row.text.trim().is_empty()
                    || row
                        .attributes
                        .keys()
                        .any(|key| key != "size" && key != "type")
                {
                    findings.push(Finding::blocked(
                        "installforge.unrecognized-file-entry",
                        "An entry in the file list could not be read safely.",
                        row.loc(file),
                    ));
                    continue;
                }
                review.files.push(SourceFileReference {
                    path: row.text.trim().into(),
                    directory: row.attr("type") == Some("[Folder]"),
                    line: row.line,
                });
            }
        }
        for (name, code, message) in [
            (
                "Variables",
                "variables",
                "Rebuild the installer variables before choosing the install path.",
            ),
            (
                "Commands",
                "commands",
                "Review and rebuild installation commands. AppWrap did not run or copy them.",
            ),
            (
                "Registry",
                "registry",
                "Review the registry changes and uninstall rules separately.",
            ),
            (
                "Shortcuts",
                "shortcuts",
                "Rebuild shortcuts, including their scope and targets.",
            ),
            (
                "Prerequisites",
                "prerequisites",
                "Review Windows and prerequisite checks before building.",
            ),
            (
                "Languages",
                "languages",
                "Review the installer languages and text.",
            ),
        ] {
            if let Some(section) = installer
                .child(name)
                .filter(|node| !node.children.is_empty())
            {
                findings.push(Finding::manual(
                    format!("installforge.{code}"),
                    message,
                    section.loc(file),
                ));
            }
        }
        for (name, code, attribute) in [
            ("License", "license", "isDialogEnabled"),
            ("Serials", "serials", "isDialogEnabled"),
            ("Finish", "reboot", "isRebootMachineEnabled"),
        ] {
            if let Some(section) = installer
                .child(name)
                .filter(|node| node.attr(attribute) == Some("true"))
            {
                findings.push(Finding::blocked(
                    format!("installforge.{code}"),
                    "This enabled installer behavior must be rebuilt or explicitly removed before migration.",
                    section.loc(file),
                ));
            }
        }
        if let Some(program) = installer
            .child("Finish")
            .and_then(|n| n.child("Program"))
            .filter(|node| node.attr("isLaunchEnabled") == Some("true"))
        {
            findings.push(Finding::manual(
                "installforge.finish-action",
                "Review the program that runs after installation.",
                program.loc(file),
            ));
        }
    }
    if let Some(updater) = root
        .child("VisualUpdateConfiguration")
        .filter(|node| node.attr("isPackaged") == Some("true"))
    {
        findings.push(Finding::blocked(
            "installforge.updater",
            "Rebuild the old updater and verify the upgrade path before switching.",
            updater.loc(file),
        ));
    }
    if let Some(uninstaller) = root.child("UninstallerConfiguration") {
        findings.push(Finding::manual(
            "installforge.uninstaller",
            "Review the old uninstaller settings and test upgrade and uninstall with the previously shipped package.",
            uninstaller.loc(file),
        ));
    }
    if let Some(signing) = root
        .child("BuildConfiguration")
        .and_then(|n| n.child("CodeSigning"))
        .filter(|node| node.attr("isEnabled") == Some("true"))
    {
        findings.push(Finding::manual(
            "installforge.signing",
            "Configure code signing in AppWrap. The old signing command is not reused.",
            signing.loc(file),
        ));
    }
    Ok(report(file, identity, Some(review), findings))
}

fn report(
    file: &str,
    identity: Option<RecoveredIdentity>,
    review: Option<InstallForgeReview>,
    findings: Vec<Finding>,
) -> ImportReport {
    ImportReport {
        schema_version: 1,
        tool: "installforge".into(),
        source: file.into(),
        outcome: ImportOutcome::from_findings(&findings),
        counts: OutcomeCounts::from(findings.as_slice()),
        identity,
        converted: ConvertedSummary::default(),
        manifest_valid: false,
        manifest: None,
        installforge_review: review,
        nsis_review: None,
        wix_review: None,
        advanced_installer_review: None,
        findings,
    }
}

fn check_children(node: &Element, known: &[&str], file: &str, findings: &mut Vec<Finding>) {
    let mut seen = BTreeSet::new();
    for child in &node.children {
        if !known.contains(&child.name.as_str()) || !seen.insert(child.name.as_str()) {
            findings.push(Finding::blocked(
                "installforge.unrecognized-section",
                "A project section is unknown or repeated; review it in InstallForge.",
                child.loc(file),
            ));
        }
    }
}

fn parse_xml(xml: &str) -> Result<Element, String> {
    let linebreaks: Vec<usize> = xml
        .match_indices('\n')
        .map(|(position, _)| position)
        .collect();
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Element> = Vec::new();
    let mut root = None;
    let mut count = 0;
    let mut declaration = false;
    loop {
        let pos = reader.buffer_position() as usize;
        let line = linebreaks.partition_point(|&offset| offset < pos) + 1;
        let invalid = |message: &str| format!("InstallForge project XML, line {line}: {message}");
        match reader.read_event().map_err(|_| invalid("invalid XML"))? {
            Event::Start(tag) => {
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(invalid("project structure exceeds inspection limits"));
                }
                stack.push(read_tag(&tag, line).map_err(|message| invalid(&message))?);
            }
            Event::Empty(tag) => {
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(invalid("project structure exceeds inspection limits"));
                }
                let node = read_tag(&tag, line).map_err(|message| invalid(&message))?;
                add_node(node, &mut stack, &mut root).map_err(invalid)?;
            }
            Event::End(_) => {
                let node = stack
                    .pop()
                    .ok_or_else(|| invalid("unexpected closing tag"))?;
                add_node(node, &mut stack, &mut root).map_err(invalid)?;
            }
            Event::Text(text) => push_text(&mut stack, text.as_ref()).map_err(invalid)?,
            Event::CData(text) => push_text(&mut stack, text.as_ref()).map_err(invalid)?,
            Event::GeneralRef(reference) => {
                let entity: &str = reference.as_ref();
                if entity.len() > 16 {
                    return Err(invalid("unsupported entity"));
                }
                let escaped = format!("&{entity};");
                let value = quick_xml::escape::unescape(&escaped)
                    .map_err(|_| invalid("unsupported entity"))?;
                push_text(&mut stack, &value).map_err(invalid)?;
            }
            Event::Decl(decl) => {
                if declaration || root.is_some() || !stack.is_empty() {
                    return Err(invalid("unexpected XML declaration"));
                }
                if !decl.version().is_ok_and(|version| version == "1.0")
                    || decl.encoding().is_some_and(|value| {
                        !value.is_ok_and(|encoding| encoding.eq_ignore_ascii_case("UTF-8"))
                    })
                {
                    return Err(invalid("only UTF-8 XML 1.0 projects are supported"));
                }
                declaration = true;
            }
            Event::DocType(_) | Event::PI(_) => {
                return Err(invalid(
                    "document types and processing instructions are not supported",
                ));
            }
            Event::Comment(_) => {}
            Event::Eof => break,
        }
    }
    if !stack.is_empty() {
        return Err("InstallForge project XML has unclosed elements".into());
    }
    root.ok_or_else(|| "The file is not an InstallForge XML project. Legacy binary .ifp files must be saved as XML in InstallForge.".into())
}

fn push_text(stack: &mut [Element], text: &str) -> Result<(), &'static str> {
    if text
        .chars()
        .any(|c| c < '\u{20}' && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err("unsupported control character");
    }
    if let Some(node) = stack.last_mut() {
        // Only the few reviewed values contain useful text. In particular,
        // license data and commands never appear in the resulting report.
        if matches!(
            node.name.as_str(),
            "Name" | "Version" | "CompanyName" | "InstallationFile"
        ) {
            if node.text.len() + text.len() > MAX_REVIEW_FIELD {
                return Err("review field exceeds the inspection limit");
            }
            node.text.push_str(text);
        }
    } else if !text.trim().is_empty() {
        return Err("unexpected text outside the root element");
    }
    Ok(())
}

fn add_node(
    node: Element,
    stack: &mut [Element],
    root: &mut Option<Element>,
) -> Result<(), &'static str> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else if root.is_none() {
        *root = Some(node);
    } else {
        return Err("multiple root elements");
    }
    Ok(())
}

fn read_tag(tag: &BytesStart<'_>, line: usize) -> Result<Element, String> {
    let name = tag.name().as_ref().to_owned();
    if name.len() > 128 {
        return Err("element name exceeds the inspection limit".into());
    }
    let mut attributes = BTreeMap::new();
    for item in tag.attributes() {
        if attributes.len() >= MAX_FIELDS {
            return Err("too many element attributes".into());
        }
        let attr = item.map_err(|_| "invalid element attribute")?;
        let key: &str = attr.key.as_ref();
        if key.len() > 128 || attr.value.len() > MAX_REVIEW_FIELD {
            return Err("attribute exceeds the inspection limit".into());
        }
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|_| "invalid element attribute")?;
        attributes.insert(key.into(), value.into_owned());
    }
    Ok(Element {
        name,
        attributes,
        line,
        ..Element::default()
    })
}
