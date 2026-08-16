use std::fmt;

#[derive(Debug)]
pub enum ProviderError {
    Http(reqwest::Error),
    Status(u16, String),
    Execution { exit_code: i64, stderr: String },
    Mapping(String),
    NotFound(String),
    InvalidMethod(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Http(e) => write!(f, "HTTP error: {}", e),
            ProviderError::Status(code, body) => {
                if body.is_empty() {
                    write!(f, "Provider returned HTTP {}", code)
                } else {
                    write!(f, "Provider returned HTTP {}: {}", code, body)
                }
            }
            ProviderError::Execution { exit_code, .. } => {
                write!(f, "Provider execution failed with exit code {}", exit_code)
            }
            ProviderError::Mapping(msg) => write!(f, "Mapping error: {}", msg),
            ProviderError::NotFound(msg) => write!(f, "Not found: {}", msg),
            ProviderError::InvalidMethod(m) => {
                write!(f, "Invalid HTTP method '{}' in provider manifest", m)
            }
        }
    }
}

impl std::error::Error for ProviderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ProviderError::Http(e) => Some(e),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for ProviderError {
    fn from(e: reqwest::Error) -> Self {
        ProviderError::Http(e)
    }
}
