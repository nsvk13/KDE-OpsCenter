pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

import org.kde.kirigami as Kirigami
import org.kde.plasma.components as PlasmaComponents
import org.kde.plasma.extras as PlasmaExtras

PlasmaExtras.Representation {
    id: full

    required property DaemonClient client
    required property StatusFormat format
    // Whether the popup is shown; ages only tick while it is.
    property bool active: false

    signal configureRequested

    readonly property var snapshot: client.snapshot
    readonly property var providers: snapshot ? snapshot.providers : []
    readonly property int productionCount: providers.filter(provider => provider.status !== "disabled" && format.isProduction(provider)).length
    readonly property string attention: !client.running || !snapshot ? "unknown" : snapshot.attention
    property real now: Date.now() / 1000

    function colorFor(attention) {
        switch (attention) {
        case "critical":
            return Kirigami.Theme.negativeTextColor;
        case "warning":
            return Kirigami.Theme.neutralTextColor;
        default:
            return Kirigami.Theme.textColor;
        }
    }

    Layout.minimumWidth: Kirigami.Units.gridUnit * 18
    Layout.minimumHeight: Kirigami.Units.gridUnit * 12
    Layout.preferredWidth: Kirigami.Units.gridUnit * 24
    Layout.preferredHeight: Kirigami.Units.gridUnit * 22

    collapseMarginsHint: true

    onActiveChanged: {
        if (active) {
            // No row looks selected until the keyboard moves to one; see also
            // providerList.onModelChanged.
            providerList.currentIndex = -1;
            providerList.forceActiveFocus();
        }
    }

    Timer {
        interval: 1000
        repeat: true
        triggeredOnStart: true
        running: full.active
        onTriggered: full.now = Date.now() / 1000
    }

    header: PlasmaExtras.PlasmoidHeading {
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                source: full.client.running ? (full.format.badgeIcon(full.attention) || "emblem-success") : "network-disconnect"
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 3
                    text: full.client.running ? full.format.attentionText(full.attention) : i18nc("@title daemon state", "Daemon not running")
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                }

                PlasmaComponents.Label {
                    Layout.fillWidth: true
                    visible: full.snapshot !== null
                    text: {
                        if (!full.snapshot) {
                            return "";
                        }
                        const updated = i18nc("@info:status time since the last update", "Updated %1", full.format.ageText(full.snapshot.generated_at, full.now));
                        return full.snapshot.daemon.mode === "demo" ? i18nc("@info:status demo marker; update age", "Demo data · %1", updated) : updated;
                    }
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    opacity: 0.7
                }
            }

            PlasmaComponents.ToolButton {
                icon.name: "view-refresh"
                text: i18nc("@action:button", "Refresh All")
                display: PlasmaComponents.AbstractButton.IconOnly
                enabled: full.client.running
                onClicked: full.client.refresh()

                PlasmaComponents.ToolTip.text: text
                PlasmaComponents.ToolTip.visible: hovered
                PlasmaComponents.ToolTip.delay: Kirigami.Units.toolTipDelay
            }

            PlasmaComponents.ToolButton {
                icon.name: "configure"
                text: i18nc("@action:button", "Configure OpsDeck…")
                display: PlasmaComponents.AbstractButton.IconOnly
                onClicked: full.configureRequested()

                PlasmaComponents.ToolTip.text: text
                PlasmaComponents.ToolTip.visible: hovered
                PlasmaComponents.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            visible: full.client.incompatible
            type: Kirigami.MessageType.Error
            text: i18nc("@info", "The OpsDeck daemon sent data this widget cannot read. Update the widget and the daemon to the same version.")
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            visible: !full.client.running && !full.client.incompatible
            type: Kirigami.MessageType.Warning
            text: {
                if (full.snapshot) {
                    return i18nc("@info", "The OpsDeck daemon stopped. The values below are the last ones it reported and may be out of date.");
                }
                return full.client.demo ? i18nc("@info", "The OpsDeck demo daemon is not running. Start it with “opsdeck demo”.") : i18nc("@info", "The OpsDeck daemon is not running. Start opsdeck-daemon, or run “opsdeck demo” and enable demo data in the settings.");
            }
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            visible: full.productionCount > 0
            type: Kirigami.MessageType.Error
            icon.name: "data-warning"
            // InlineMessage renders its text as rich text, so daemon data never goes in here; the
            // rows below name the contexts as plain text.
            text: i18ncp("@info", "Production Kubernetes context selected", "Production Kubernetes contexts selected", full.productionCount)
        }

        PlasmaComponents.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true

            contentItem: ListView {
                id: providerList

                // Indexing keeps delegates alive across updates: a snapshot with
                // the same number of providers keeps focus, selection and scroll
                // position. A different count rebuilds the rows, so the selection
                // goes back to none instead of jumping to the first row.
                model: full.providers.length
                onModelChanged: currentIndex = -1
                clip: true
                activeFocusOnTab: true
                keyNavigationEnabled: true
                highlight: PlasmaExtras.Highlight {
                    opacity: providerList.activeFocus ? 1 : 0
                }
                highlightMoveDuration: 0
                currentIndex: -1
                spacing: Kirigami.Units.smallSpacing
                Accessible.role: Accessible.List
                Accessible.name: i18nc("@info accessible list name", "Providers")

                PlasmaExtras.PlaceholderMessage {
                    anchors.centerIn: parent
                    width: parent.width - Kirigami.Units.gridUnit * 4
                    visible: providerList.count === 0 && full.client.running
                    iconName: "utilities-system-monitor"
                    text: full.snapshot ? i18nc("@info:placeholder", "No providers are configured") : i18nc("@info:placeholder", "Waiting for the first status")
                }

                delegate: Item {
                    id: row

                    required property int index
                    readonly property var provider: full.providers[index] ?? null

                    width: ListView.view.width
                    implicitHeight: rowLayout.implicitHeight + Kirigami.Units.smallSpacing * 2

                    Accessible.role: Accessible.ListItem
                    Accessible.name: provider ? i18nc("@info provider name: provider state", "%1: %2", full.format.providerName(provider), full.format.detailText(provider)) : ""

                    RowLayout {
                        id: rowLayout

                        anchors.verticalCenter: parent.verticalCenter
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.leftMargin: Kirigami.Units.smallSpacing
                        anchors.rightMargin: Kirigami.Units.smallSpacing
                        spacing: Kirigami.Units.largeSpacing
                        visible: row.provider !== null

                        Kirigami.Icon {
                            Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                            Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                            Layout.alignment: Qt.AlignTop
                            source: row.provider ? full.format.providerIcon(row.provider) : ""

                            Kirigami.Icon {
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                width: Kirigami.Units.iconSizes.small
                                height: width
                                source: row.provider ? full.format.badgeIcon(row.provider.attention) : ""
                                visible: source !== ""
                            }
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0

                            RowLayout {
                                Layout.fillWidth: true

                                PlasmaComponents.Label {
                                    Layout.fillWidth: true
                                    text: row.provider ? full.format.providerName(row.provider) : ""
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    font.bold: true
                                }

                                PlasmaComponents.Label {
                                    text: row.provider ? full.format.ageText(row.provider.last_success, full.now) : ""
                                    textFormat: Text.PlainText
                                    opacity: 0.7
                                }
                            }

                            PlasmaComponents.Label {
                                Layout.fillWidth: true
                                text: row.provider ? full.format.detailText(row.provider) : ""
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                color: full.colorFor(row.provider ? row.provider.attention : "ok")
                                font.bold: row.provider !== null && full.format.isProduction(row.provider)
                            }

                            PlasmaComponents.Label {
                                Layout.fillWidth: true
                                visible: text !== ""
                                text: row.provider && row.provider.error && row.provider.error.message ? row.provider.error.message : ""
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                font: Kirigami.Theme.smallFont
                                opacity: 0.7
                            }
                        }
                    }
                }
            }
        }
    }
}
