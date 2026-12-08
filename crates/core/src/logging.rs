//! Local, secret-redacted diagnostics shared by the CLI, MCP server, and desktop.
//! Writes are append-only per process and never open a viewer themselves.
//!
//! Logging is deliberately best-effort: a full disk or read-only profile must not
//! turn a successful install into a failed transaction.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::paths::app_data_dir;

const DEFAULT_LOG_BYTES: u64 = 1024 * 1024;

/// Replace common credential forms without ever retaining the matched value.
pub fn redact_secrets(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut remaining = input;
    while let Some(start) = remaining.find("-----BEGIN") {
        output.push_str(&remaining[..start]);
        let tail = &remaining[start..];
        if let Some(end) = tail.find("-----END") {
            let after = end + "-----END".len();
            if let Some(newline) = tail[after..].find(['\r', '\n']) {
                let consume = after + newline + 1;
                output.push_str("[REDACTED PRIVATE KEY]");
                remaining = &tail[consume..];
                continue;
            }
        }
        output.push_str("[REDACTED PRIVATE KEY]");
        break;
    }
    output.push_str(remaining);
    let output = redact_bearer(&output);
    redact_assignments(&output)
}

fn redact_bearer(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (index, _) in lower.match_indices("bearer ") {
        if index < cursor {
            continue;
        }
        output.push_str(&input[cursor..index + 7]);
        let value_start = index + 7;
        let value_end = input[value_start..]
            .find(|character: char| {
                character.is_whitespace() || matches!(character, '"' | '\'' | ',' | ';')
            })
            .map(|offset| value_start + offset)
            .unwrap_or(input.len());
        output.push_str("[REDACTED]");
        cursor = value_end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn redact_assignments(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let markers = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "authorization",
        "credential",
        "private_key",
        "privatekey",
        "hardware_secret",
    ];
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some((index, marker)) = markers
        .iter()
        .filter_map(|marker| {
            lower[cursor..]
                .find(marker)
                .map(|offset| (cursor + offset, *marker))
        })
        .min_by_key(|(index, _)| *index)
    {
        let mut value_start = index + marker.len();
        while let Some(character) = input[value_start..].chars().next() {
            if character.is_whitespace() || matches!(character, '"' | '\'' | ':' | '=') {
                value_start += character.len_utf8();
            } else {
                break;
            }
        }
        if value_start <= index + marker.len() {
            output.push_str(&input[cursor..value_start]);
            cursor = value_start;
            continue;
        }
        let value_end = input[value_start..]
            .find(|character: char| {
                character.is_whitespace() || matches!(character, ',' | ';' | '&' | '"' | '\'')
            })
            .map(|offset| value_start + offset)
            .unwrap_or(input.len());
        if value_end == value_start {
            output.push_str(&input[cursor..value_start]);
            cursor = value_start;
            continue;
        }
        output.push_str(&input[cursor..value_start]);
        output.push_str("[REDACTED]");
        cursor = value_end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn environment_secrets() -> &'static Vec<String> {
    static SECRETS: OnceLock<Vec<String>> = OnceLock::new();
    SECRETS.get_or_init(|| {
        std::env::vars_os()
            .filter_map(|(name, value)| {
                let name = name.to_string_lossy().to_ascii_uppercase();
                let sensitive = ["PASSWORD", "TOKEN", "SECRET", "PRIVATE_KEY", "API_KEY"]
                    .iter()
                    .any(|marker| name.contains(marker));
                if !sensitive {
                    return None;
                }
                let value = value.to_string_lossy().into_owned();
                (value.len() >= 4).then_some(value)
            })
            .collect()
    })
}

/// Redact protocol output as well as named environment secret values.
pub fn redact_diagnostic(input: &str) -> String {
    let mut output = redact_secrets(input);
    for secret in environment_secrets() {
        if !secret.is_empty() {
            output = output.replace(secret, "[REDACTED]");
        }
    }
    output
}

pub fn default_log_path() -> Option<PathBuf> {
    app_data_dir()
        .ok()
        .map(|path| path.join("Logs").join("run.log"))
}

pub struct RunLog {
    path: PathBuf,
    writer: Mutex<Option<fs::File>>,
}

impl RunLog {
    pub fn open(path: PathBuf) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let writer = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            path,
            writer: Mutex::new(Some(writer)),
        })
    }

    pub fn open_default() -> std::io::Result<Option<Self>> {
        match default_log_path() {
            Some(path) => Self::open(path).map(Some),
            None => Ok(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&self, level: &str, message: &str) -> std::io::Result<()> {
        let message = redact_diagnostic(message);
        let event = serde_json::json!({
            "timestamp": timestamp(),
            "timestamp_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
            "level": level,
            "message": message,
        });
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| std::io::Error::other("log lock poisoned"))?;
        if let Some(writer) = guard.as_mut() {
            serde_json::to_writer(&mut *writer, &event)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
        Ok(())
    }

    /// Read at most `max_bytes` from the end and return redacted complete lines.
    pub fn tail(&self, max_bytes: u64, max_lines: usize) -> std::io::Result<Vec<String>> {
        let mut file = fs::File::open(&self.path)?;
        let length = file.metadata()?.len();
        let start = length.saturating_sub(max_bytes.min(DEFAULT_LOG_BYTES));
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(max_bytes.min(DEFAULT_LOG_BYTES))
            .read_to_end(&mut bytes)?;
        if start > 0 {
            if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
                bytes.drain(..=newline);
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text
            .lines()
            .map(|line| redact_diagnostic(line))
            .collect::<Vec<_>>();
        if lines.len() > max_lines {
            lines = lines.split_off(lines.len() - max_lines);
        }
        Ok(lines)
    }
}

impl Default for RunLog {
    fn default() -> Self {
        let path = default_log_path().unwrap_or_default();
        match Self::open(path.clone()) {
            Ok(log) => log,
            Err(_) => Self {
                path,
                writer: Mutex::new(None),
            },
        }
    }
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = seconds.div_euclid(86400);
    let seconds_of_day = seconds.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_credentials_without_logging_values() {
        let value = redact_secrets(
            "password=hunter2 token: abc123 Authorization: Bearer xyz999 api_key=\"secret-value\"",
        );
        assert!(!value.contains("hunter2"));
        assert!(!value.contains("abc123"));
        assert!(!value.contains("xyz999"));
        assert!(!value.contains("secret-value"));
        assert!(value.contains("[REDACTED]"));
    }

    #[test]
    fn redacts_private_key_blocks() {
        let value = redact_secrets(
            "before\n-----BEGIN PRIVATE KEY-----\nABCDEF\n-----END PRIVATE KEY-----\nafter",
        );
        assert!(!value.contains("ABCDEF"));
        assert!(value.contains("before"));
        assert!(value.contains("after"));
    }

    #[test]
    fn timestamp_has_a_utc_shape() {
        let value = timestamp();
        assert_eq!(value.len(), 20);
        assert!(value.ends_with('Z'));
    }
}
