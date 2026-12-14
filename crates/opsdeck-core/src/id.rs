use std::borrow::Borrow;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const PROVIDER_ID_MAX_LEN: usize = 64;

/// Stable identifier of a configured provider instance.
///
/// Valid identifiers are 1 to [`PROVIDER_ID_MAX_LEN`] bytes of lowercase ASCII
/// letters, digits, `-` and `_`, starting with a letter or digit. The leading
/// character rule keeps identifiers from being parsed as command-line options.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ProviderId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProviderIdError {
    #[error("provider id is empty")]
    Empty,
    #[error("provider id is longer than {PROVIDER_ID_MAX_LEN} bytes")]
    TooLong,
    #[error("provider id must start with a lowercase letter or digit")]
    InvalidStart,
    #[error("provider id may contain only lowercase letters, digits, '-' and '_'")]
    InvalidCharacter,
}

impl ProviderId {
    pub fn new(value: String) -> Result<Self, ProviderIdError> {
        validate(&value)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn validate(value: &str) -> Result<(), ProviderIdError> {
    let Some(first) = value.bytes().next() else {
        return Err(ProviderIdError::Empty);
    };
    if value.len() > PROVIDER_ID_MAX_LEN {
        return Err(ProviderIdError::TooLong);
    }
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(ProviderIdError::InvalidStart);
    }
    let allowed = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
    };
    if value.bytes().all(allowed) {
        Ok(())
    } else {
        Err(ProviderIdError::InvalidCharacter)
    }
}

impl TryFrom<String> for ProviderId {
    type Error = ProviderIdError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl FromStr for ProviderId {
    type Err = ProviderIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl Borrow<str> for ProviderId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_typical_ids() {
        for id in ["kubernetes", "vpn", "home-server", "build_01", "0day", "a"] {
            assert_eq!(
                id.parse::<ProviderId>().map(|parsed| parsed.to_string()),
                Ok(id.to_owned())
            );
        }
    }

    #[test]
    fn rejects_invalid_ids() {
        assert_eq!(validate(""), Err(ProviderIdError::Empty));
        assert_eq!(validate("-rf"), Err(ProviderIdError::InvalidStart));
        assert_eq!(validate("_x"), Err(ProviderIdError::InvalidStart));
        assert_eq!(validate("Home"), Err(ProviderIdError::InvalidStart));
        assert_eq!(
            validate("home server"),
            Err(ProviderIdError::InvalidCharacter)
        );
        assert_eq!(
            validate("host.example.com"),
            Err(ProviderIdError::InvalidCharacter)
        );
        assert_eq!(validate("ünicode"), Err(ProviderIdError::InvalidStart));
        assert_eq!(validate("a\u{0}"), Err(ProviderIdError::InvalidCharacter));
        assert_eq!(validate(&"a".repeat(PROVIDER_ID_MAX_LEN)), Ok(()));
        assert_eq!(
            validate(&"a".repeat(PROVIDER_ID_MAX_LEN + 1)),
            Err(ProviderIdError::TooLong)
        );
    }

    #[test]
    fn deserialization_validates() {
        let parsed: Result<ProviderId, _> = serde_json::from_str("\"--help\"");
        assert!(parsed.is_err());
        let parsed: ProviderId = serde_json::from_str("\"edge\"").expect("valid id");
        assert_eq!(parsed.as_str(), "edge");
        assert_eq!(
            serde_json::to_string(&parsed).expect("serializable"),
            "\"edge\""
        );
    }
}
