use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Message(String),

    #[error("I/O error: {source} (path: {})", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),

    #[error("TOML serialization error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("invalid package manifest: {0}")]
    Validation(String),

    #[error("this output has another or unfinished build; choose a new output or review '{}'", lock.display())]
    PublicationReserved { lock: PathBuf },

    #[error("unsupported archive format or version: {0}")]
    Format(String),

    #[error("integrity verification failed: {0}")]
    Integrity(String),

    #[error("cryptographic operation failed: {0}")]
    Crypto(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("administrator elevation is required")]
    ElevationRequired,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(source: std::io::Error) -> Self {
        Self::Io {
            path: PathBuf::new(),
            source,
        }
    }
}

impl Error {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    /// Stable machine-readable category for CLI and MCP clients.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Message(_) => "message",
            Self::Io { .. } => "io",
            Self::Json(_) => "json",
            Self::Toml(_) => "toml",
            Self::TomlSerialize(_) => "toml_serialize",
            // Keep the CLI/MCP category; Studio adds its more specific code.
            Self::Validation(_) | Self::PublicationReserved { .. } => "validation",
            Self::Format(_) => "format",
            Self::Integrity(_) => "integrity",
            Self::Crypto(_) => "crypto",
            Self::Cancelled => "cancelled",
            Self::ElevationRequired => "elevation_required",
        }
    }

    pub fn is_elevation_required(&self) -> bool {
        matches!(self, Self::ElevationRequired)
    }
}

pub trait IoContext<T> {
    fn context(self, path: impl AsRef<std::path::Path>) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn context(self, path: impl AsRef<std::path::Path>) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.as_ref().to_path_buf(),
            source,
        })
    }
}
