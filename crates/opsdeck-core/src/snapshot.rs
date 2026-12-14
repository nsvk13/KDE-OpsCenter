//! Public status snapshot, schema version 1.
//!
//! This is the document the daemon publishes over D-Bus and the CLI prints
//! with `--json`. Readers must ignore unknown fields; unknown enum values
//! deserialize to the `Unknown` variant of the respective enum. Optional
//! fields are omitted when absent. Timestamps are Unix seconds (UTC).

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::ProviderId;

pub const SCHEMA_VERSION: u32 = 1;

/// Upper bound on the number of providers in one snapshot.
pub const MAX_PROVIDERS: usize = 32;

/// Upper bound, in bytes, on every free-text field (names, contexts, messages).
pub const MAX_TEXT_LEN: usize = 128;

/// Upper bound, in bytes, on a whole snapshot document.
pub const MAX_DOCUMENT_LEN: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema_version: u32,
    pub daemon: DaemonInfo,
    /// Increases by one with every published change of this daemon instance.
    pub generation: u64,
    pub generated_at: u64,
    /// Highest attention of all providers that are not disabled.
    pub attention: Attention,
    pub providers: Vec<ProviderStatus>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonInfo {
    pub version: String,
    pub mode: DaemonMode,
    /// Random per daemon start. A change means generations restarted.
    pub instance_id: String,
    pub started_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonMode {
    Live,
    Demo,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub id: ProviderId,
    pub kind: ProviderKind,
    /// User-facing name. Absent when the client should use a localized default
    /// for the provider kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub status: ProviderState,
    pub freshness: Freshness,
    pub attention: Attention,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ProviderError>,
    /// Last good sample, present only for `kind = "kubernetes"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kubernetes: Option<KubernetesStatus>,
    /// Last good sample, present only for `kind = "vpn"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn: Option<VpnStatus>,
    /// Last good sample, present only for `kind = "host"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Kubernetes,
    Vpn,
    Host,
    #[serde(other)]
    Unknown,
}

/// Outcome of the most recent refresh attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderState {
    /// The last attempt succeeded.
    Ok,
    /// The provider is configured but disabled.
    Disabled,
    /// The backend the provider needs is missing or not running.
    Unavailable,
    /// The last attempt failed; `error` says why.
    Failed,
    /// No attempt has completed yet, or the result could not be determined.
    #[serde(other)]
    Unknown,
}

/// Age of the last good sample relative to the provider's stale threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale,
    /// No sample has been collected yet.
    Missing,
    #[serde(other)]
    Unknown,
}

/// Ordered by urgency: `Ok < Unknown < Warning < Critical`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attention {
    Ok,
    Warning,
    Critical,
    #[serde(other)]
    Unknown,
}

impl Attention {
    const fn urgency(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Unknown => 1,
            Self::Warning => 2,
            Self::Critical => 3,
        }
    }
}

impl Ord for Attention {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.urgency().cmp(&other.urgency())
    }
}

impl PartialOrd for Attention {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderError {
    pub kind: ErrorKind,
    /// Short sanitized description; never raw provider output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Timeout,
    Unavailable,
    Unreachable,
    AuthFailed,
    HostKeyFailed,
    InvalidData,
    Internal,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KubernetesStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub production: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VpnStatus {
    pub state: VpnState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VpnState {
    Connected,
    Connecting,
    Disconnected,
    #[serde(other)]
    Unknown,
}

/// Host metrics. Each metric is absent when the host did not report it.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_celsius: Option<i16>,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("snapshot is not valid: {0}")]
    Malformed(#[from] serde_json::Error),
    #[error("snapshot schema version {found} is not supported (expected {SCHEMA_VERSION})")]
    UnsupportedVersion { found: u32 },
    #[error("snapshot is {len} bytes; at most {MAX_DOCUMENT_LEN} are allowed")]
    TooLarge { len: usize },
    #[error("snapshot lists {count} providers; at most {MAX_PROVIDERS} are allowed")]
    TooManyProviders { count: usize },
}

impl Snapshot {
    /// Parses a snapshot document, rejecting oversized documents and other
    /// schema versions before interpreting the rest of the document.
    pub fn from_json(json: &str) -> Result<Self, SnapshotError> {
        #[derive(Deserialize)]
        struct Header {
            schema_version: u32,
        }

        if json.len() > MAX_DOCUMENT_LEN {
            return Err(SnapshotError::TooLarge { len: json.len() });
        }
        let header: Header = serde_json::from_str(json)?;
        if header.schema_version != SCHEMA_VERSION {
            return Err(SnapshotError::UnsupportedVersion {
                found: header.schema_version,
            });
        }
        let snapshot: Self = serde_json::from_str(json)?;
        if snapshot.providers.len() > MAX_PROVIDERS {
            return Err(SnapshotError::TooManyProviders {
                count: snapshot.providers.len(),
            });
        }
        Ok(snapshot)
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// Highest attention among providers that are not disabled; `Ok` when there
/// are none.
pub fn overall_attention(providers: &[ProviderStatus]) -> Attention {
    providers
        .iter()
        .filter(|provider| provider.status != ProviderState::Disabled)
        .map(|provider| provider.attention)
        .max()
        .unwrap_or(Attention::Ok)
}

/// Makes free text safe to publish: replaces every [`is_unsafe_char`] with
/// U+FFFD and truncates to [`MAX_TEXT_LEN`] bytes on a character boundary.
/// Returns the input unchanged when it is already safe.
pub fn sanitize_text(text: String) -> String {
    if is_display_safe(&text) {
        text
    } else {
        sanitized_copy(&text)
    }
}

/// Borrowing variant of [`sanitize_text`] for display-only use.
pub fn sanitize_str(text: &str) -> Cow<'_, str> {
    if is_display_safe(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(sanitized_copy(text))
    }
}

fn is_display_safe(text: &str) -> bool {
    text.len() <= MAX_TEXT_LEN && !text.chars().any(is_unsafe_char)
}

fn sanitized_copy(text: &str) -> String {
    let mut sanitized = String::with_capacity(text.len().min(MAX_TEXT_LEN));
    for character in text.chars() {
        let character = if is_unsafe_char(character) {
            char::REPLACEMENT_CHARACTER
        } else {
            character
        };
        if sanitized.len() + character.len_utf8() > MAX_TEXT_LEN {
            break;
        }
        sanitized.push(character);
    }
    sanitized
}

/// Characters never published or printed: control characters, the Unicode
/// bidirectional formatting characters, and the line and paragraph separators.
pub fn is_unsafe_char(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{2028}'
                | '\u{2029}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, status: ProviderState, attention: Attention) -> ProviderStatus {
        ProviderStatus {
            id: id.parse().expect("valid id"),
            kind: ProviderKind::Host,
            name: None,
            status,
            freshness: Freshness::Missing,
            attention,
            last_attempt: None,
            last_success: None,
            error: None,
            kubernetes: None,
            vpn: None,
            host: None,
        }
    }

    fn sample_snapshot() -> Snapshot {
        Snapshot {
            schema_version: SCHEMA_VERSION,
            daemon: DaemonInfo {
                version: "0.1.0".to_owned(),
                mode: DaemonMode::Demo,
                instance_id: "00000000000000ff".to_owned(),
                started_at: 1_700_000_000,
            },
            generation: 7,
            generated_at: 1_700_000_042,
            attention: Attention::Warning,
            providers: vec![
                ProviderStatus {
                    kubernetes: Some(KubernetesStatus {
                        context: Some("production".to_owned()),
                        namespace: Some("payments".to_owned()),
                        production: true,
                    }),
                    kind: ProviderKind::Kubernetes,
                    freshness: Freshness::Fresh,
                    last_attempt: Some(1_700_000_040),
                    last_success: Some(1_700_000_040),
                    ..provider("kubernetes", ProviderState::Ok, Attention::Warning)
                },
                ProviderStatus {
                    name: Some("edge".to_owned()),
                    freshness: Freshness::Stale,
                    error: Some(ProviderError {
                        kind: ErrorKind::Timeout,
                        message: None,
                    }),
                    host: Some(HostStatus {
                        cpu_percent: Some(12),
                        ..HostStatus::default()
                    }),
                    ..provider("edge", ProviderState::Failed, Attention::Warning)
                },
            ],
        }
    }

    #[test]
    fn round_trips_and_omits_absent_fields() {
        let snapshot = sample_snapshot();
        let json = snapshot.to_json().expect("serializable");
        assert!(
            !json.contains("null"),
            "absent fields must be omitted: {json}"
        );
        assert!(json.contains("\"kind\":\"kubernetes\""));
        assert!(json.contains("\"freshness\":\"stale\""));
        assert_eq!(Snapshot::from_json(&json).expect("parsable"), snapshot);
    }

    #[test]
    fn tolerates_unknown_fields_and_enum_values() {
        let json = r#"{
            "schema_version": 1,
            "future_field": {"nested": [1, 2, 3]},
            "daemon": {"version": "9.9.9", "mode": "kiosk", "instance_id": "x", "started_at": 1},
            "generation": 1,
            "generated_at": 2,
            "attention": "catastrophic",
            "providers": [{
                "id": "docker",
                "kind": "docker",
                "status": "paused",
                "freshness": "ancient",
                "attention": "ok",
                "error": {"kind": "quota_exceeded"},
                "docker": {"containers": 3}
            }]
        }"#;
        let snapshot = Snapshot::from_json(json).expect("tolerant parse");
        assert_eq!(snapshot.daemon.mode, DaemonMode::Unknown);
        assert_eq!(snapshot.attention, Attention::Unknown);
        let provider = &snapshot.providers[0];
        assert_eq!(provider.kind, ProviderKind::Unknown);
        assert_eq!(provider.status, ProviderState::Unknown);
        assert_eq!(provider.freshness, Freshness::Unknown);
        assert_eq!(
            provider.error.as_ref().map(|error| error.kind),
            Some(ErrorKind::Unknown)
        );
    }

    #[test]
    fn known_values_still_parse_to_their_own_variant() {
        let parsed: ProviderState = serde_json::from_str("\"unknown\"").expect("parsable");
        assert_eq!(parsed, ProviderState::Unknown);
        let parsed: Attention = serde_json::from_str("\"critical\"").expect("parsable");
        assert_eq!(parsed, Attention::Critical);
    }

    #[test]
    fn rejects_other_schema_versions_and_malformed_input() {
        let newer = r#"{"schema_version": 2, "providers": "changed shape"}"#;
        assert!(matches!(
            Snapshot::from_json(newer),
            Err(SnapshotError::UnsupportedVersion { found: 2 })
        ));
        assert!(matches!(
            Snapshot::from_json("{"),
            Err(SnapshotError::Malformed(_))
        ));
        assert!(matches!(
            Snapshot::from_json("[]"),
            Err(SnapshotError::Malformed(_))
        ));
        let invalid_id = r#"{"schema_version": 1, "daemon": {"version": "1", "mode": "live", "instance_id": "x", "started_at": 1},
            "generation": 1, "generated_at": 1, "attention": "ok",
            "providers": [{"id": "-x", "kind": "host", "status": "ok", "freshness": "fresh", "attention": "ok"}]}"#;
        assert!(matches!(
            Snapshot::from_json(invalid_id),
            Err(SnapshotError::Malformed(_))
        ));
    }

    #[test]
    fn rejects_documents_beyond_the_published_bounds() {
        let oversized = format!(
            r#"{{"schema_version": 1, "padding": "{}"}}"#,
            "x".repeat(MAX_DOCUMENT_LEN)
        );
        assert!(matches!(
            Snapshot::from_json(&oversized),
            Err(SnapshotError::TooLarge { .. })
        ));

        let mut snapshot = Snapshot {
            schema_version: SCHEMA_VERSION,
            daemon: DaemonInfo {
                version: "1".to_owned(),
                mode: DaemonMode::Live,
                instance_id: "a".to_owned(),
                started_at: 1,
            },
            generation: 1,
            generated_at: 1,
            attention: Attention::Ok,
            providers: Vec::new(),
        };
        for index in 0..=MAX_PROVIDERS {
            snapshot.providers.push(provider(
                &format!("host-{index}"),
                ProviderState::Ok,
                Attention::Ok,
            ));
        }
        let json = snapshot.to_json().expect("serializable");
        assert!(json.len() <= MAX_DOCUMENT_LEN);
        assert!(matches!(
            Snapshot::from_json(&json),
            Err(SnapshotError::TooManyProviders { count }) if count == MAX_PROVIDERS + 1
        ));
        snapshot.providers.pop();
        let json = snapshot.to_json().expect("serializable");
        assert_eq!(Snapshot::from_json(&json).expect("within bounds"), snapshot);
    }

    #[test]
    fn overall_attention_ignores_disabled_providers() {
        assert_eq!(overall_attention(&[]), Attention::Ok);
        let providers = [
            provider("a", ProviderState::Ok, Attention::Ok),
            provider("b", ProviderState::Disabled, Attention::Critical),
            provider("c", ProviderState::Unknown, Attention::Unknown),
        ];
        assert_eq!(overall_attention(&providers), Attention::Unknown);
        let providers = [
            provider("a", ProviderState::Failed, Attention::Critical),
            provider("b", ProviderState::Ok, Attention::Warning),
        ];
        assert_eq!(overall_attention(&providers), Attention::Critical);
    }

    #[test]
    fn sanitize_text_keeps_safe_text_and_fixes_unsafe_text() {
        assert!(matches!(sanitize_str("staging"), Cow::Borrowed("staging")));
        assert_eq!(sanitize_str("a\u{9b}31m"), "a\u{FFFD}31m");
        assert_eq!(sanitize_text("staging".to_owned()), "staging");
        assert_eq!(
            sanitize_text("prod\u{1b}[31m".to_owned()),
            "prod\u{FFFD}[31m"
        );
        assert_eq!(sanitize_text("a\u{202E}b".to_owned()), "a\u{FFFD}b");
        assert_eq!(sanitize_str("a\u{061C}b"), "a\u{FFFD}b");
        assert_eq!(sanitize_str("a\u{2028}b\u{2029}c"), "a\u{FFFD}b\u{FFFD}c");
        let long = "é".repeat(MAX_TEXT_LEN);
        let sanitized = sanitize_text(long);
        assert!(sanitized.len() <= MAX_TEXT_LEN);
        assert_eq!(sanitized.chars().count(), MAX_TEXT_LEN / 2);
    }
}
