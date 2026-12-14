pragma ComponentBehavior: Bound

import QtQuick

import org.kde.kirigami as Kirigami
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasmoid

PlasmoidItem {
    id: root

    readonly property var snapshot: daemon.snapshot
    readonly property string attention: !daemon.running || !snapshot ? "unknown" : snapshot.attention
    readonly property int wantedStatus: attention === "critical" ? PlasmaCore.Types.NeedsAttentionStatus : PlasmaCore.Types.ActiveStatus

    function tooltipLines() {
        if (daemon.incompatible) {
            return [i18nc("@info:tooltip", "The OpsDeck daemon and widget versions do not match")];
        }
        const lines = [];
        if (!daemon.running) {
            lines.push(i18nc("@info:tooltip", "The OpsDeck daemon is not running"));
        }
        if (!snapshot) {
            return lines.length > 0 ? lines : [i18nc("@info:tooltip", "Waiting for the first status")];
        }
        if (snapshot.daemon.mode === "demo") {
            lines.push(i18nc("@info:tooltip", "Demo data"));
        }
        for (const provider of snapshot.providers) {
            lines.push(i18nc("@info:tooltip provider name: provider state", "%1: %2", statusFormat.providerName(provider), statusFormat.detailText(provider)));
        }
        if (snapshot.providers.length === 0) {
            lines.push(i18nc("@info:tooltip", "No providers are configured"));
        }
        return lines;
    }

    Plasmoid.icon: "utilities-system-monitor"
    Plasmoid.status: wantedStatus

    // The popup host assigns Plasmoid.status while the popup is open, which removes this binding.
    // Its restore runs synchronously on collapse, so rebinding afterwards keeps the status live.
    onExpandedChanged: {
        if (!root.expanded) {
            Qt.callLater(() => Plasmoid.status = Qt.binding(() => root.wantedStatus));
        }
    }

    toolTipMainText: i18nc("@info:tooltip widget name", "OpsDeck")
    toolTipSubText: tooltipLines().join("\n")
    toolTipTextFormat: Text.PlainText

    switchWidth: Kirigami.Units.gridUnit * 16
    switchHeight: Kirigami.Units.gridUnit * 12

    Plasmoid.contextualActions: [
        PlasmaCore.Action {
            text: i18nc("@action", "Refresh All")
            icon.name: "view-refresh"
            enabled: daemon.running
            onTriggered: daemon.refresh()
        }
    ]

    DaemonClient {
        id: daemon
        demo: Plasmoid.configuration.useDemoDaemon
    }

    StatusFormat {
        id: statusFormat
    }

    compactRepresentation: CompactRepresentation {
        client: daemon
        format: statusFormat
        showLabels: Plasmoid.configuration.showLabels
        vertical: Plasmoid.formFactor === PlasmaCore.Types.Vertical
        expanded: root.expanded
        onExpandRequested: expand => root.expanded = expand
    }

    fullRepresentation: FullRepresentation {
        client: daemon
        format: statusFormat
        active: root.expanded
        onConfigureRequested: Plasmoid.internalAction("configure").trigger()
    }
}
