//! AppWrap Migration Assistant importers.
//!
//! Read-only conversion of existing installer projects into AppWrap manifests.
//! Nothing here executes project code: Pascal, plug-ins, custom commands and
//! preprocessors are never run; only static, quoted `#include`s under
//! caller-supplied roots are followed, and literal `#define`s are substituted
//! textually.
//!
//! Three outcomes are produced: [`ImportOutcome::Ready`],
//! [`ImportOutcome::ManualWork`], and [`ImportOutcome::Blocked`]. A blocked
//! result is never a compatibility pass.

pub mod advanced_installer;
pub mod inno;
pub mod installforge;
pub mod nsis;
pub mod parse;
pub mod portable;
pub mod preprocess;
pub mod report;
pub mod wix;
mod xml_source;

pub use advanced_installer::preview_advanced_installer_project;
pub use inno::{import_inno_project, ImportOptions};
pub use installforge::preview_installforge_project;
pub use nsis::preview_nsis_project;
pub use report::{
    ConvertedSummary, Finding, ImportOutcome, ImportReport, OutcomeCounts, RecoveredIdentity,
    Severity, SourceLocation,
};
pub use wix::preview_wix_project;
