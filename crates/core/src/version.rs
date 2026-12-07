use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

use crate::{Error, Result};

/// A deliberately small, deterministic semantic version implementation.
/// Numeric versions such as `1.2` and Windows versions such as `1.2.3.4` are accepted.
#[derive(Debug, Clone, Eq)]
pub struct Version {
    pub numbers: Vec<u64>,
    pub prerelease: Option<String>,
    pub build: Option<String>,
}

impl Version {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() || value.len() > 128 || !value.is_ascii() {
            return Err(Error::message("version must be non-empty ASCII"));
        }
        let without_build = value.split_once('+').map(|(v, _)| v).unwrap_or(value);
        if without_build.matches('+').count() > 0 {
            return Err(Error::message(
                "version contains more than one build suffix",
            ));
        }
        let (core, prerelease) = without_build
            .split_once('-')
            .map(|(v, pre)| (v, Some(pre.to_owned())))
            .unwrap_or((without_build, None));
        let core_parts: Vec<&str> = core.split('.').collect();
        if core_parts.is_empty() || core_parts.len() > 4 {
            return Err(Error::message(
                "version must contain one to four numeric parts",
            ));
        }
        let mut numbers = Vec::with_capacity(core_parts.len());
        for part in core_parts {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::message(format!(
                    "invalid numeric version part '{part}'"
                )));
            }
            numbers.push(
                part.parse::<u64>()
                    .map_err(|_| Error::message("version part is too large"))?,
            );
        }
        if let Some(pre) = &prerelease {
            if pre.is_empty()
                || !pre
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            {
                return Err(Error::message("invalid prerelease suffix"));
            }
        }
        Ok(Self {
            numbers,
            prerelease,
            build: value.split_once('+').map(|(_, build)| build.to_owned()),
        })
    }

    pub fn compare(&self, other: &Self) -> Ordering {
        let width = self.numbers.len().max(other.numbers.len());
        for index in 0..width {
            let left = self.numbers.get(index).copied().unwrap_or(0);
            let right = other.numbers.get(index).copied().unwrap_or(0);
            let ordering = left.cmp(&right);
            if ordering != Ordering::Equal {
                return ordering;
            }
        }
        match (&self.prerelease, &other.prerelease) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(left), Some(right)) => compare_prerelease(left, right),
        }
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        self.compare(other) == Ordering::Greater
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.compare(other) == Ordering::Equal
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.numbers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".")
        )?;
        if let Some(pre) = &self.prerelease {
            write!(f, "-{pre}")?;
        }
        if let Some(build) = &self.build {
            write!(f, "+{build}")?;
        }
        Ok(())
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.compare(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.compare(other)
    }
}

impl Serialize for Version {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

fn compare_prerelease(left: &str, right: &str) -> Ordering {
    let left_parts: Vec<&str> = left.split('.').collect();
    let right_parts: Vec<&str> = right.split('.').collect();
    for index in 0..left_parts.len().max(right_parts.len()) {
        match (left_parts.get(index), right_parts.get(index)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                if let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>()) {
                    return a.cmp(&b);
                }
                if a.bytes().all(|b| b.is_ascii_digit()) {
                    return Ordering::Less;
                }
                if b.bytes().all(|b| b.is_ascii_digit()) {
                    return Ordering::Greater;
                }
                return a.cmp(b);
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => unreachable!(),
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_like_semver() {
        assert!(Version::parse("1.10.0").unwrap() > Version::parse("1.9.9").unwrap());
        assert!(Version::parse("2.0.0").unwrap() > Version::parse("2.0.0-rc.1").unwrap());
        assert!(Version::parse("2.0.0-rc.10").unwrap() > Version::parse("2.0.0-rc.2").unwrap());
        assert_eq!(
            Version::parse("1.2").unwrap(),
            Version::parse("1.2.0.0").unwrap()
        );
    }
}
