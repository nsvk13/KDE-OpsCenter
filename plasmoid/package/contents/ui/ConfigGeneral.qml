import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

import org.kde.kcmutils as KCM
import org.kde.kirigami as Kirigami

KCM.SimpleKCM {
    property alias cfg_showLabels: showLabels.checked
    property alias cfg_useDemoDaemon: useDemoDaemon.checked
    property bool cfg_showLabelsDefault: true
    property bool cfg_useDemoDaemonDefault: false

    Kirigami.FormLayout {
        QQC2.CheckBox {
            id: showLabels
            Kirigami.FormData.label: i18nc("@title:group", "Panel:")
            text: i18nc("@option:check", "Show labels next to icons")
        }

        QQC2.CheckBox {
            id: useDemoDaemon
            Kirigami.FormData.label: i18nc("@title:group", "Data source:")
            text: i18nc("@option:check", "Use demo daemon (synthetic data)")
        }

        QQC2.Label {
            Layout.fillWidth: true
            text: i18nc("@info", "Start the demo daemon with “opsdeck demo”. It never reads your configuration or contacts real infrastructure.")
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
        }
    }
}
