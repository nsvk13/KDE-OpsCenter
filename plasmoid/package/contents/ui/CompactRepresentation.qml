pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

import org.kde.kirigami as Kirigami
import org.kde.plasma.components as PlasmaComponents

MouseArea {
    id: compact

    required property DaemonClient client
    required property StatusFormat format
    property bool showLabels: true
    property bool vertical: false
    property bool expanded: false

    signal expandRequested(bool expand)

    readonly property var snapshot: client.snapshot
    readonly property var cells: buildCells(snapshot, client.running, client.incompatible)
    readonly property int iconSize: {
        const thickness = vertical ? width : height;
        return Math.max(Kirigami.Units.iconSizes.small, Math.min(Kirigami.Units.iconSizes.smallMedium, thickness));
    }

    property bool wasExpanded: false

    function cell(icon, badge, label, labelWidth, emphasis, description) {
        return {
            icon: icon,
            badge: badge,
            label: label,
            labelWidth: labelWidth,
            emphasis: emphasis,
            description: description
        };
    }

    function buildCells(snapshot, running, incompatible) {
        if (incompatible) {
            return [cell("dialog-error", "", i18nc("@info:status compact", "Update needed"), 0, "critical", i18nc("@info:status", "The OpsDeck daemon and widget versions do not match"))];
        }
        const result = [];
        if (!running) {
            result.push(cell("network-disconnect", "", i18nc("@info:status compact", "Offline"), 0, "warning", i18nc("@info:status", "The OpsDeck daemon is not running")));
        }
        if (!snapshot) {
            if (running) {
                result.push(cell("utilities-system-monitor", "", i18nc("@info:status compact", "Waiting"), 0, "ok", i18nc("@info:status", "Waiting for the first status")));
            }
            return result;
        }
        const providers = snapshot.providers.filter(provider => provider.status !== "disabled");
        if (providers.length === 0) {
            const text = snapshot.providers.length === 0 ? i18nc("@info:status", "No providers are configured") : i18nc("@info:status", "All providers are disabled");
            result.push(cell("utilities-system-monitor", "", i18nc("@info:status compact", "No providers"), 0, "ok", text));
            return result;
        }
        const hosts = providers.filter(provider => provider.kind === "host");
        const others = providers.filter(provider => !["kubernetes", "vpn", "host"].includes(provider.kind));
        for (const provider of providers) {
            if (provider.kind === "kubernetes") {
                // A failed read says nothing about the current context, so the panel shows the
                // failure; a production context seen last keeps its warning colour and icon.
                const production = format.isProduction(provider);
                let label = format.compactStateText(provider.status);
                if (provider.status === "ok" && provider.kubernetes) {
                    const context = provider.kubernetes.context;
                    if (production) {
                        label = context ? i18nc("@info:status compact; short marker before a production Kubernetes context", "PROD %1", context) : i18nc("@info:status compact; marker for a production Kubernetes context without a name", "PROD");
                    } else {
                        label = context || i18nc("@info:status compact Kubernetes", "none");
                    }
                }
                result.push(cell(format.providerIcon(provider), format.badgeIcon(provider.attention), label, Kirigami.Units.gridUnit * 6, production ? "critical" : provider.attention, describe(provider)));
            } else if (provider.kind === "vpn") {
                const label = provider.status === "ok" && provider.vpn ? format.vpnStateText(provider.vpn.state) : format.compactStateText(provider.status);
                result.push(cell(format.providerIcon(provider), format.badgeIcon(provider.attention), label, vpnWidth.textWidth, provider.attention, describe(provider)));
            }
        }
        if (hosts.length > 0) {
            const healthy = hosts.filter(host => host.attention === "ok").length;
            const attention = format.worstAttention(hosts);
            result.push(cell(format.kindIcon("host"), format.badgeIcon(attention), i18nc("@info:status compact healthy hosts of all hosts", "%1/%2", healthy, hosts.length), hostsWidth.textWidth, attention, i18ncp("@info:status", "%2 of %1 host healthy", "%2 of %1 hosts healthy", hosts.length, healthy)));
        }
        if (others.length > 0) {
            // Providers of kinds added after this widget was written.
            const attention = format.worstAttention(others);
            result.push(cell(format.kindIcon(""), format.badgeIcon(attention), i18nc("@info:status compact number of other providers", "+%1", others.length), othersWidth.textWidth, attention, i18ncp("@info:status", "%1 more provider: %2", "%1 more providers: %2", others.length, format.attentionText(attention))));
        }
        return result;
    }

    function describe(provider) {
        return i18nc("@info provider name: provider state", "%1: %2", format.providerName(provider), format.detailText(provider));
    }

    function colorFor(emphasis) {
        switch (emphasis) {
        case "critical":
            return Kirigami.Theme.negativeTextColor;
        case "warning":
            return Kirigami.Theme.neutralTextColor;
        default:
            return Kirigami.Theme.textColor;
        }
    }

    Layout.minimumWidth: vertical ? 0 : grid.implicitWidth
    Layout.minimumHeight: vertical ? grid.implicitHeight : 0
    implicitWidth: grid.implicitWidth
    implicitHeight: grid.implicitHeight

    hoverEnabled: true
    activeFocusOnTab: true
    acceptedButtons: Qt.LeftButton

    onPressed: wasExpanded = expanded
    onClicked: expandRequested(!wasExpanded)
    Keys.onPressed: event => {
        if (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Select) {
            expandRequested(!expanded);
            event.accepted = true;
        }
    }

    Accessible.role: Accessible.Button
    Accessible.onPressAction: expandRequested(!expanded)
    Accessible.name: i18nc("@info:tooltip widget name", "OpsDeck")
    Accessible.description: cells.map(item => item.description).join("; ")

    // The widest of the given lines in both weights a cell label uses, since
    // hinting can make either one the wider.
    component WidestText: Item {
        id: widest

        required property list<string> lines
        readonly property real textWidth: Math.max(regular.implicitWidth, bold.implicitWidth)

        visible: false

        PlasmaComponents.Label {
            id: regular
            textFormat: Text.PlainText
            text: widest.lines.join("\n")
        }

        PlasmaComponents.Label {
            id: bold
            textFormat: Text.PlainText
            font.bold: true
            text: widest.lines.join("\n")
        }
    }

    // A snapshot holds at most 32 providers, so a count has at most two digits,
    // and no count is wider than one repeating the widest digit.
    readonly property list<int> widestCounts: [0, 11, 22, 33, 44, 55, 66, 77, 88, 99]

    WidestText {
        id: vpnWidth
        lines: ["connected", "connecting", "disconnected", "unknown"].map(state => compact.format.vpnStateText(state)).concat(["unavailable", "failed", "unknown", ""].map(status => compact.format.compactStateText(status)))
    }

    WidestText {
        id: hostsWidth
        lines: compact.widestCounts.map(count => i18nc("@info:status compact healthy hosts of all hosts", "%1/%2", count, count))
    }

    WidestText {
        id: othersWidth
        lines: compact.widestCounts.map(count => i18nc("@info:status compact number of other providers", "+%1", count))
    }

    GridLayout {
        id: grid

        anchors.centerIn: parent
        flow: compact.vertical ? GridLayout.TopToBottom : GridLayout.LeftToRight
        rows: compact.vertical ? Math.max(1, compact.cells.length) : 1
        columns: compact.vertical ? 1 : Math.max(1, compact.cells.length)
        rowSpacing: Kirigami.Units.smallSpacing
        columnSpacing: Kirigami.Units.largeSpacing

        Repeater {
            model: compact.cells.length

            delegate: RowLayout {
                id: cellLayout

                required property int index
                readonly property var modelData: compact.cells[index] ?? compact.cell("", "", "", 0, "ok", "")

                spacing: Kirigami.Units.smallSpacing
                opacity: compact.client.running ? 1 : 0.6

                Kirigami.Icon {
                    Layout.preferredWidth: compact.iconSize
                    Layout.preferredHeight: compact.iconSize
                    source: cellLayout.modelData.icon
                    color: compact.colorFor(cellLayout.modelData.emphasis)
                    active: compact.containsMouse

                    Kirigami.Icon {
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        width: Math.round(parent.width / 2)
                        height: width
                        source: cellLayout.modelData.badge
                        visible: cellLayout.modelData.badge !== ""
                    }
                }

                // A fixed width per cell keeps the panel from jumping when values change.
                PlasmaComponents.Label {
                    Layout.preferredWidth: cellLayout.modelData.labelWidth > 0 ? Math.ceil(cellLayout.modelData.labelWidth) : implicitWidth
                    Layout.minimumWidth: Layout.preferredWidth
                    visible: compact.showLabels && !compact.vertical
                    text: cellLayout.modelData.label
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: compact.colorFor(cellLayout.modelData.emphasis)
                    font.bold: cellLayout.modelData.emphasis === "critical"
                }
            }
        }
    }
}
