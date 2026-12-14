import QtQuick

// Turns snapshot values into localized display text. Callers show every string
// that contains daemon data as plain text: in a Label or Heading with
// Text.PlainText, or in a tooltip with toolTipTextFormat Text.PlainText.
QtObject {
    function attentionRank(attention) {
        switch (attention) {
        case "ok":
            return 0;
        case "warning":
            return 2;
        case "critical":
            return 3;
        default:
            return 1;
        }
    }

    function worstAttention(providers) {
        let worst = "ok";
        for (const provider of providers) {
            if (provider.status !== "disabled" && attentionRank(provider.attention) > attentionRank(worst)) {
                worst = provider.attention;
            }
        }
        return worst;
    }

    function attentionText(attention) {
        switch (attention) {
        case "ok":
            return i18nc("@info:status overall state", "All good");
        case "warning":
            return i18nc("@info:status overall state", "Needs attention");
        case "critical":
            return i18nc("@info:status overall state", "Critical");
        default:
            return i18nc("@info:status overall state", "Unknown");
        }
    }

    function badgeIcon(attention) {
        switch (attention) {
        case "ok":
            return "";
        case "warning":
            return "emblem-warning";
        case "critical":
            return "emblem-error";
        default:
            return "emblem-question";
        }
    }

    function kindIcon(kind) {
        switch (kind) {
        case "kubernetes":
            return "preferences-virtualization-container";
        case "vpn":
            return "network-vpn";
        case "host":
            return "network-server";
        default:
            return "utilities-system-monitor";
        }
    }

    function providerIcon(provider) {
        return isProduction(provider) ? "data-warning" : kindIcon(provider.kind);
    }

    function isProduction(provider) {
        return provider.kind === "kubernetes" && !!provider.kubernetes && provider.kubernetes.production === true;
    }

    function providerName(provider) {
        if (provider.name) {
            return provider.name;
        }
        switch (provider.kind) {
        case "kubernetes":
            return i18nc("@label provider kind", "Kubernetes");
        case "vpn":
            return i18nc("@label provider kind", "VPN");
        case "host":
            return i18nc("@label provider kind", "Host");
        default:
            return i18nc("@label provider kind", "Provider");
        }
    }

    function vpnStateText(state) {
        switch (state) {
        case "connected":
            return i18nc("@info:status VPN", "Connected");
        case "connecting":
            return i18nc("@info:status VPN", "Connecting");
        case "disconnected":
            return i18nc("@info:status VPN", "Disconnected");
        default:
            return i18nc("@info:status VPN", "Unknown");
        }
    }

    // A short word for a provider status other than "ok", sized for the panel.
    function compactStateText(status) {
        switch (status) {
        case "unavailable":
            return i18nc("@info:status compact provider", "Unavailable");
        case "failed":
            return i18nc("@info:status compact provider", "Failed");
        case "unknown":
            return i18nc("@info:status compact provider", "Waiting");
        default:
            return i18nc("@info:status compact provider", "Unknown");
        }
    }

    function errorText(error) {
        switch (error ? error.kind : "") {
        case "timeout":
            return i18nc("@info:status provider error", "Timed out");
        case "unavailable":
            return i18nc("@info:status provider error", "Not available");
        case "unreachable":
            return i18nc("@info:status provider error", "Unreachable");
        case "auth_failed":
            return i18nc("@info:status provider error", "Authentication failed");
        case "host_key_failed":
            return i18nc("@info:status provider error", "Host key verification failed");
        case "invalid_data":
            return i18nc("@info:status provider error", "Invalid data");
        default:
            return i18nc("@info:status provider error", "Failed");
        }
    }

    // What the last good sample says, without status or age.
    function sampleText(provider) {
        if (provider.kind === "kubernetes" && provider.kubernetes) {
            const sample = provider.kubernetes;
            if (!sample.context) {
                return sample.production ? i18nc("@info:status Kubernetes production context without a name", "Production context") : i18nc("@info:status Kubernetes", "No context selected");
            }
            const location = sample.namespace ? i18nc("@info Kubernetes context / namespace", "%1 / %2", sample.context, sample.namespace) : sample.context;
            return sample.production ? i18nc("@info Kubernetes production context", "Production: %1", location) : location;
        }
        if (provider.kind === "vpn" && provider.vpn) {
            return vpnStateText(provider.vpn.state);
        }
        if (provider.kind === "host" && provider.host) {
            const sample = provider.host;
            const parts = [];
            if (sample.cpu_percent !== undefined) {
                parts.push(i18nc("@info host metric", "CPU %1%", sample.cpu_percent));
            }
            if (sample.memory_percent !== undefined) {
                parts.push(i18nc("@info host metric", "RAM %1%", sample.memory_percent));
            }
            if (sample.disk_percent !== undefined) {
                parts.push(i18nc("@info host metric", "Disk %1%", sample.disk_percent));
            }
            if (sample.temperature_celsius !== undefined) {
                parts.push(i18nc("@info host metric", "%1 °C", sample.temperature_celsius));
            }
            if (sample.uptime_seconds !== undefined) {
                parts.push(i18nc("@info host uptime", "up %1", durationText(sample.uptime_seconds)));
            }
            return parts.join(" · ");
        }
        return "";
    }

    // Status of the latest attempt, or an empty string when it succeeded and
    // the sample is fresh.
    function stateText(provider) {
        switch (provider.status) {
        case "disabled":
            return i18nc("@info:status provider", "Disabled");
        case "unavailable":
            return i18nc("@info:status provider", "Not available");
        case "failed":
            return errorText(provider.error);
        case "ok":
            return provider.freshness === "stale" ? i18nc("@info:status provider", "Outdated") : "";
        default:
            return i18nc("@info:status provider", "Waiting for data");
        }
    }

    function detailText(provider) {
        const sample = sampleText(provider);
        const state = stateText(provider);
        if (state && sample) {
            return i18nc("@info provider state; last known values", "%1 — last known: %2", state, sample);
        }
        return state || sample;
    }

    function durationText(seconds) {
        const value = Math.max(0, Math.floor(seconds));
        if (value < 60) {
            return i18ncp("@info duration", "%1 second", "%1 seconds", value);
        }
        if (value < 3600) {
            return i18ncp("@info duration", "%1 minute", "%1 minutes", Math.floor(value / 60));
        }
        if (value < 86400) {
            return i18ncp("@info duration", "%1 hour", "%1 hours", Math.floor(value / 3600));
        }
        return i18ncp("@info duration", "%1 day", "%1 days", Math.floor(value / 86400));
    }

    function ageText(timestamp, now) {
        if (timestamp === undefined) {
            return i18nc("@info:status never updated", "never");
        }
        const age = now - timestamp;
        return age < 5 ? i18nc("@info:status updated moments ago", "just now") : i18nc("@info:status age", "%1 ago", durationText(age));
    }
}
