import QtQuick

import org.kde.plasma.workspace.dbus as DBus

// Follows one OpsDeck daemon over the session bus as described in
// docs/dbus-api.md: subscribe, fetch, drop outdated documents, refetch when the
// daemon reappears.
Item {
    id: client

    property bool demo: false

    readonly property string service: demo ? "io.github.opsdeck.OpsDeck1.Demo" : "io.github.opsdeck.OpsDeck1"
    readonly property string objectPath: "/io/github/opsdeck/OpsDeck1"
    readonly property string statusInterface: "io.github.opsdeck.OpsDeck1.Status"

    readonly property bool running: serviceWatcher.registered
    // The latest accepted snapshot document, or null before the first one.
    property var snapshot: null
    // The daemon sent a document this widget cannot read.
    property bool incompatible: false

    function fetch() {
        const requested = service;
        DBus.SessionBus.asyncCall({
            service: requested,
            path: objectPath,
            iface: statusInterface,
            member: "GetSnapshot"
        }, reply => {
            if (requested === client.service) {
                client.accept(reply.value, "fetch");
            }
        }, reply => {
            console.debug(log, "GetSnapshot failed:", reply.error.name);
        });
    }

    function accept(value, source) {
        let next;
        try {
            next = JSON.parse(String(value));
        } catch (error) {
            next = null;
        }
        // Live and demo daemons share the interface, so a signal queued before a
        // switch can still arrive from the daemon this widget no longer follows.
        // Only a reply to this widget's own request can mark the daemon unreadable.
        // The contract allows at most 32 providers, and the compact cells rely on it.
        if (!next || next.schema_version !== 1 || !next.daemon || !Array.isArray(next.providers) || next.providers.length > 32) {
            if (source === "fetch") {
                console.warn(log, "Ignored a snapshot this widget cannot read");
                incompatible = true;
            } else {
                console.debug(log, "Ignored an unreadable document received via", source);
            }
            return;
        }
        if ((next.daemon.mode === "demo") !== client.demo) {
            console.debug(log, "Ignored a document from the other daemon, received via", source);
            return;
        }
        incompatible = false;
        const current = snapshot;
        // Signals and fetches can overtake each other; keep the newest.
        if (current && current.daemon.instance_id === next.daemon.instance_id && next.generation <= current.generation) {
            return;
        }
        console.debug(log, "Accepted generation", next.generation, "of instance", next.daemon.instance_id, "via", source);
        snapshot = next;
    }

    function refresh(providerId) {
        const message = providerId === undefined ? {
            service: service,
            path: objectPath,
            iface: statusInterface,
            member: "RefreshAll"
        } : {
            service: service,
            path: objectPath,
            iface: statusInterface,
            member: "Refresh",
            arguments: [providerId],
            signature: "(s)"
        };
        DBus.SessionBus.asyncCall(message, () => {}, reply => {
            console.warn(log, "Refresh request failed:", reply.error.name);
        });
    }

    onServiceChanged: {
        snapshot = null;
        incompatible = false;
        fetch();
    }

    Component.onCompleted: Qt.callLater(fetch)

    // Silent by default; QT_LOGGING_RULES="io.github.opsdeck.widget.debug=true" shows the data flow.
    LoggingCategory {
        id: log
        name: "io.github.opsdeck.widget"
        defaultLogLevel: LoggingCategory.Warning
    }

    DBus.DBusServiceWatcher {
        id: serviceWatcher
        busType: DBus.BusType.Session
        watchedService: client.service
        onRegisteredChanged: {
            console.debug(log, registered ? "Daemon appeared on the bus" : "Daemon left the bus");
            if (registered) {
                client.fetch();
            }
        }
    }

    DBus.SignalWatcher {
        busType: DBus.BusType.Session
        service: client.service
        path: client.objectPath
        iface: client.statusInterface

        function dbusSnapshotChanged(document) {
            client.accept(document, "signal");
        }
    }

    // Recovers from anything the signals missed; harmless thanks to the
    // generation check in accept().
    Timer {
        interval: 60000
        repeat: true
        running: client.running
        onTriggered: client.fetch()
    }
}
