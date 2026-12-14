//! Rendering of a snapshot for the terminal. Human-readable output passes all
//! snapshot strings through `sanitize_str` again, and JSON output escapes the
//! same characters, so even a spoofed daemon cannot write terminal control
//! sequences.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io;

use opsdeck_core::snapshot::{
    Attention, DaemonMode, ErrorKind, Freshness, HostStatus, KubernetesStatus, ProviderKind,
    ProviderState, ProviderStatus, Snapshot, VpnState, is_unsafe_char, sanitize_str,
};
use serde::Serialize as _;

const NAME_WIDTH_LIMIT: usize = 24;

/// Writes `value` as one line of JSON. Characters that `is_unsafe_char`
/// rejects are written as `\u` escapes, which leaves the JSON value unchanged.
pub(crate) fn write_json(out: &mut impl io::Write, value: &serde_json::Value) -> io::Result<()> {
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut *out,
        EscapeUnsafe,
    ))?;
    out.write_all(b"\n")
}

struct EscapeUnsafe;

impl serde_json::ser::Formatter for EscapeUnsafe {
    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        for piece in fragment.split_inclusive(is_unsafe_char) {
            let mut characters = piece.chars();
            match characters.next_back() {
                Some(last) if is_unsafe_char(last) => {
                    writer.write_all(characters.as_str().as_bytes())?;
                    for unit in last.encode_utf16(&mut [0; 2]) {
                        write!(writer, "\\u{unit:04x}")?;
                    }
                }
                _ => writer.write_all(piece.as_bytes())?,
            }
        }
        Ok(())
    }
}

pub(crate) fn render_status(snapshot: &Snapshot, now: u64) -> String {
    let mut out = String::new();
    let mode = match snapshot.daemon.mode {
        DaemonMode::Live => "live",
        DaemonMode::Demo => "demo",
        DaemonMode::Unknown => "unknown mode",
    };
    let _ = writeln!(
        out,
        "OpsDeck daemon {} ({mode}), attention: {}, updated {}",
        sanitize_str(&snapshot.daemon.version),
        attention_word(snapshot.attention),
        age(Some(snapshot.generated_at), now),
    );
    if snapshot.providers.is_empty() {
        out.push_str("No providers are enabled.\n");
        return out;
    }
    let names: Vec<Cow<'_, str>> = snapshot.providers.iter().map(display_name).collect();
    let width = names
        .iter()
        .map(|name| name.chars().count())
        .max()
        .unwrap_or(0)
        .min(NAME_WIDTH_LIMIT);
    for (provider, name) in snapshot.providers.iter().zip(&names) {
        let _ = writeln!(
            out,
            "{:<8}  {:<width$}  {}",
            attention_word(provider.attention),
            truncate(name, width),
            describe(provider, now),
        );
    }
    out
}

pub(crate) fn render_providers(snapshot: &Snapshot, now: u64) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<24}  {:<10}  {:<11}  {:<9}  {:<9}  {:<12}  ERROR",
        "ID", "KIND", "STATUS", "FRESHNESS", "ATTENTION", "LAST SUCCESS"
    );
    for provider in &snapshot.providers {
        let error = provider
            .error
            .as_ref()
            .map_or("-", |error| error_word(error.kind));
        let _ = writeln!(
            out,
            "{:<24}  {:<10}  {:<11}  {:<9}  {:<9}  {:<12}  {error}",
            provider.id.as_str(),
            kind_word(provider.kind),
            state_word(provider.status),
            freshness_word(provider.freshness),
            attention_word(provider.attention),
            age(provider.last_success, now),
        );
    }
    out
}

fn display_name(provider: &ProviderStatus) -> Cow<'_, str> {
    match (&provider.name, provider.kind) {
        (Some(name), _) => sanitize_str(name),
        (None, ProviderKind::Kubernetes) => Cow::Borrowed("Kubernetes"),
        (None, ProviderKind::Vpn) => Cow::Borrowed("VPN"),
        (None, ProviderKind::Host | ProviderKind::Unknown) => Cow::Borrowed(provider.id.as_str()),
    }
}

fn describe(provider: &ProviderStatus, now: u64) -> String {
    let sample = sample_summary(provider);
    let mut text = match provider.status {
        ProviderState::Ok => sample.unwrap_or_else(|| "no data".to_owned()),
        ProviderState::Disabled => "disabled".to_owned(),
        ProviderState::Unknown if provider.last_attempt.is_none() => {
            "waiting for the first refresh".to_owned()
        }
        ProviderState::Unknown => "unknown".to_owned(),
        ProviderState::Unavailable | ProviderState::Failed => {
            let mut text = format!("{}: ", state_word(provider.status));
            match &provider.error {
                Some(error) => {
                    text.push_str(error_word(error.kind));
                    if let Some(message) = &error.message {
                        let _ = write!(text, " ({})", sanitize_str(message));
                    }
                }
                None => text.push_str("unknown error"),
            }
            if let Some(sample) = sample {
                let _ = write!(text, "; last known: {sample}");
            }
            text
        }
    };
    if provider.freshness == Freshness::Stale {
        let _ = write!(
            text,
            " [stale, last success {}]",
            age(provider.last_success, now)
        );
    }
    text
}

fn sample_summary(provider: &ProviderStatus) -> Option<String> {
    match provider.kind {
        ProviderKind::Kubernetes => provider.kubernetes.as_ref().map(kubernetes_summary),
        ProviderKind::Vpn => provider
            .vpn
            .as_ref()
            .map(|vpn| vpn_word(vpn.state).to_owned()),
        ProviderKind::Host => provider.host.as_ref().map(host_summary),
        ProviderKind::Unknown => None,
    }
}

fn kubernetes_summary(kubernetes: &KubernetesStatus) -> String {
    let mut text = match (&kubernetes.context, &kubernetes.namespace) {
        (Some(context), Some(namespace)) => {
            format!("{} / {}", sanitize_str(context), sanitize_str(namespace))
        }
        (Some(context), None) => sanitize_str(context).into_owned(),
        (None, _) => "no current context".to_owned(),
    };
    if kubernetes.production {
        text.push_str("  PRODUCTION");
    }
    text
}

fn host_summary(host: &HostStatus) -> String {
    let mut parts = Vec::with_capacity(5);
    if let Some(cpu) = host.cpu_percent {
        parts.push(format!("cpu {cpu}%"));
    }
    if let Some(memory) = host.memory_percent {
        parts.push(format!("mem {memory}%"));
    }
    if let Some(disk) = host.disk_percent {
        parts.push(format!("disk {disk}%"));
    }
    if let Some(temperature) = host.temperature_celsius {
        parts.push(format!("temp {temperature}°C"));
    }
    if let Some(uptime) = host.uptime_seconds {
        parts.push(format!("up {}", duration_words(uptime)));
    }
    if parts.is_empty() {
        "no metrics reported".to_owned()
    } else {
        parts.join(", ")
    }
}

fn truncate(text: &str, width: usize) -> Cow<'_, str> {
    if text.chars().count() <= width {
        return Cow::Borrowed(text);
    }
    let mut shortened: String = text.chars().take(width.saturating_sub(1)).collect();
    shortened.push('…');
    Cow::Owned(shortened)
}

fn age(timestamp: Option<u64>, now: u64) -> String {
    match timestamp {
        None => "never".to_owned(),
        Some(timestamp) if timestamp > now => "just now".to_owned(),
        Some(timestamp) => format!("{} ago", duration_words(now - timestamp)),
    }
}

fn duration_words(seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    match seconds {
        0..MINUTE => format!("{seconds}s"),
        MINUTE..HOUR => format!("{}m", seconds / MINUTE),
        HOUR..DAY => format!("{}h {}m", seconds / HOUR, seconds % HOUR / MINUTE),
        _ => format!("{}d {}h", seconds / DAY, seconds % DAY / HOUR),
    }
}

fn attention_word(attention: Attention) -> &'static str {
    match attention {
        Attention::Ok => "ok",
        Attention::Unknown => "unknown",
        Attention::Warning => "warning",
        Attention::Critical => "critical",
    }
}

fn kind_word(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Kubernetes => "kubernetes",
        ProviderKind::Vpn => "vpn",
        ProviderKind::Host => "host",
        ProviderKind::Unknown => "unknown",
    }
}

fn state_word(state: ProviderState) -> &'static str {
    match state {
        ProviderState::Ok => "ok",
        ProviderState::Unknown => "unknown",
        ProviderState::Disabled => "disabled",
        ProviderState::Unavailable => "unavailable",
        ProviderState::Failed => "failed",
    }
}

fn freshness_word(freshness: Freshness) -> &'static str {
    match freshness {
        Freshness::Fresh => "fresh",
        Freshness::Stale => "stale",
        Freshness::Missing => "none",
        Freshness::Unknown => "unknown",
    }
}

fn vpn_word(state: VpnState) -> &'static str {
    match state {
        VpnState::Connected => "connected",
        VpnState::Connecting => "connecting",
        VpnState::Disconnected => "disconnected",
        VpnState::Unknown => "unknown",
    }
}

fn error_word(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Timeout => "timed out",
        ErrorKind::Unavailable => "backend unavailable",
        ErrorKind::Unreachable => "unreachable",
        ErrorKind::AuthFailed => "authentication failed",
        ErrorKind::HostKeyFailed => "host key verification failed",
        ErrorKind::InvalidData => "invalid data",
        ErrorKind::Internal => "internal error",
        ErrorKind::Unknown => "unknown error",
    }
}

#[cfg(test)]
mod tests {
    use opsdeck_core::snapshot::{DaemonInfo, ProviderError, SCHEMA_VERSION, VpnStatus};

    use super::*;

    const NOW: u64 = 1_700_000_100;

    #[test]
    fn json_output_escapes_unsafe_characters_without_changing_the_value() {
        let value = serde_json::json!({
            "x\u{1b}[2J\u{9b}": ["\u{202e}a\u{61c}b\u{2028}\u{7f}", "plain é"],
        });
        let mut out = Vec::new();
        write_json(&mut out, &value).expect("written");
        let text = String::from_utf8(out).expect("UTF-8");
        assert!(text.ends_with('\n'), "{text:?}");
        assert!(!text.trim_end().chars().any(is_unsafe_char), "{text:?}");
        assert!(
            text.contains("\\u009b") && text.contains("\\u202e"),
            "{text:?}"
        );
        assert!(text.contains("plain é"), "{text:?}");
        let parsed: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(parsed, value);
    }

    fn provider(id: &str, kind: ProviderKind) -> ProviderStatus {
        ProviderStatus {
            id: id.parse().expect("valid id"),
            kind,
            name: None,
            status: ProviderState::Ok,
            freshness: Freshness::Fresh,
            attention: Attention::Ok,
            last_attempt: Some(NOW - 2),
            last_success: Some(NOW - 2),
            error: None,
            kubernetes: None,
            vpn: None,
            host: None,
        }
    }

    fn snapshot(providers: Vec<ProviderStatus>) -> Snapshot {
        Snapshot {
            schema_version: SCHEMA_VERSION,
            daemon: DaemonInfo {
                version: "0.1.0".to_owned(),
                mode: DaemonMode::Demo,
                instance_id: "1".to_owned(),
                started_at: NOW - 100,
            },
            generation: 3,
            generated_at: NOW - 1,
            attention: Attention::Critical,
            providers,
        }
    }

    #[test]
    fn renders_status_lines() {
        let rendered = render_status(
            &snapshot(vec![
                ProviderStatus {
                    attention: Attention::Warning,
                    kubernetes: Some(KubernetesStatus {
                        context: Some("production".to_owned()),
                        namespace: Some("payments".to_owned()),
                        production: true,
                    }),
                    ..provider("kubernetes", ProviderKind::Kubernetes)
                },
                ProviderStatus {
                    vpn: Some(VpnStatus {
                        state: VpnState::Connected,
                    }),
                    ..provider("vpn", ProviderKind::Vpn)
                },
                ProviderStatus {
                    name: Some("Edge gateway".to_owned()),
                    status: ProviderState::Failed,
                    freshness: Freshness::Stale,
                    attention: Attention::Critical,
                    last_success: Some(NOW - 14),
                    error: Some(ProviderError {
                        kind: ErrorKind::Unreachable,
                        message: None,
                    }),
                    host: Some(HostStatus {
                        cpu_percent: Some(12),
                        uptime_seconds: Some(3 * 86_400 + 4 * 3_600),
                        ..HostStatus::default()
                    }),
                    ..provider("edge", ProviderKind::Host)
                },
            ]),
            NOW,
        );
        let expected = "\
OpsDeck daemon 0.1.0 (demo), attention: critical, updated 1s ago
warning   Kubernetes    production / payments  PRODUCTION
ok        VPN           connected
critical  Edge gateway  failed: unreachable; last known: cpu 12%, up 3d 4h [stale, last success 14s ago]
";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn renders_waiting_and_empty_states() {
        let waiting = ProviderStatus {
            status: ProviderState::Unknown,
            freshness: Freshness::Missing,
            last_attempt: None,
            last_success: None,
            ..provider("vpn", ProviderKind::Vpn)
        };
        assert!(
            render_status(&snapshot(vec![waiting]), NOW).contains("waiting for the first refresh")
        );
        assert!(render_status(&snapshot(Vec::new()), NOW).ends_with("No providers are enabled.\n"));
    }

    #[test]
    fn strips_terminal_controls_from_daemon_strings() {
        let hostile = ProviderStatus {
            name: Some("evil\u{1b}[2J".to_owned()),
            ..provider("evil", ProviderKind::Host)
        };
        let rendered = render_status(&snapshot(vec![hostile]), NOW);
        assert!(!rendered.contains('\u{1b}'));
    }

    #[test]
    fn renders_provider_table() {
        let rendered = render_providers(&snapshot(vec![provider("vpn", ProviderKind::Vpn)]), NOW);
        let mut lines = rendered.lines();
        assert!(lines.next().is_some_and(|header| header.starts_with("ID")));
        assert_eq!(
            lines
                .next()
                .map(str::split_whitespace)
                .map(Iterator::collect::<Vec<_>>),
            Some(vec!["vpn", "vpn", "ok", "fresh", "ok", "2s", "ago", "-"])
        );
    }

    #[test]
    fn formats_durations() {
        assert_eq!(duration_words(59), "59s");
        assert_eq!(duration_words(61), "1m");
        assert_eq!(duration_words(3_660), "1h 1m");
        assert_eq!(duration_words(90_000), "1d 1h");
        assert_eq!(age(Some(NOW + 5), NOW), "just now");
        assert_eq!(age(None, NOW), "never");
        assert_eq!(truncate("abcdef", 4), "abc…");
    }
}
