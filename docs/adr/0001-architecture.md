# ADR 0001: Process architecture and status contract

Status: accepted, 2026-12-14. Applies from milestone 1 (demo) onwards.

## Context

OpsDeck shows, at a glance, which Kubernetes context is selected, whether the
VPN is up and which hosts need attention. Several widget instances and a CLI
must see the same state. Requirements that shape the architecture:

- no root daemon, no WebView, no telemetry, offline by default;
- the panel widget must never block plasmashell or run commands;
- the daemon must run without KDE, in the foreground or under systemd --user;
- NixOS is a first-class target, a conventional Linux install must also work;
- every client must recover the current state after missing updates.

Upstream facts this decision relies on, checked against source:

- The QML module `org.kde.plasma.workspace.dbus` ships `DBusServiceWatcher`
  since Plasma 6.1, `SessionBus.asyncCall` since 6.2, and `SignalWatcher`,
  `Properties` and the resolve/reject form of `asyncCall` since 6.4. It is
  intended for third-party widgets (stated in its commit messages), documented
  only in header comments, and unchanged from 6.6.0 to 6.8.4.
- In that module, `a{sv}` arguments containing null abort the host process,
  `aa{sv}` arguments lose all but the first element, 64-bit integers pass
  through a double, and `Properties` neither refetches when a service restarts
  nor decodes values arriving through `PropertiesChanged`.
- A JSON document inside an `s` argument round-trips exactly and parses in a
  few milliseconds at the sizes OpsDeck produces.
- zbus 6.6 (current stable) supports Tokio and requires Rust 1.89.

## Decision

**Processes.** One daemon per user (`opsdeck-daemon`, Rust, single-threaded
Tokio runtime, zbus 6) owns configuration, scheduling, I/O, redaction and
state. The Plasma widget and the `opsdeck` CLI are clients on the session bus.
Nothing else talks to the daemon.

**Contract.** One interface, `io.github.opsdeck.OpsDeck1.Status`, specified in
[dbus-api.md](../dbus-api.md):

- `GetSnapshot() → s` returns the whole sanitized state as a versioned JSON
  document (`schema_version`, `instance_id`, monotonic `generation`);
- `SnapshotChanged(s)` carries every new document, coalesced to at most one
  per 250 ms;
- `RefreshAll()` and `Refresh(s id)` request refreshes of configured providers;
- `Version` (`u`, const) is the API revision.

Clients subscribe first, fetch second, keep a document only if its instance
differs or its generation is higher, and refetch when the name gets a new owner.
Duplicate, reordered or missed signals are therefore harmless. A document is at
most 64 KiB: at most 32 providers, every text field sanitized and cut to 128
bytes.

**Name ownership.** The daemon requests its name with `DO_NOT_QUEUE` and never
allows replacement. A second instance exits with status 3; a daemon that loses
its name or connection shuts down. The demo daemon uses its own name
(`…OpsDeck1.Demo`) and selects synthetic providers before reading any
configuration, so demo and live instances never see each other.

**Daemon internals.**

- One worker task per provider performs at most one refresh at a time. Manual
  requests are coalesced through a `Notify` and honoured at most every 2 s.
  Failures back off exponentially up to a cap; intervals carry ±10 % jitter.
  A semaphore bounds concurrent refreshes to four.
- Workers send results through a bounded channel (64) to one aggregator task,
  the only owner of provider state. There is no shared mutex.
- The aggregator serializes each new state once and publishes it through a
  `watch` channel. Method handlers and the signal emitter only read the latest
  published document, so no bus call waits for provider I/O.
- All tasks live in a `JoinSet`. An unexpected task exit stops the daemon
  (systemd restarts it later). Shutdown stops scheduling, waits up to three
  seconds, aborts the rest, then gives the bus up to three more seconds to
  release the name and close the connection. A signal that arrives while the
  daemon is still connecting ends it before its providers start; calls it
  already answered and a name the bus already granted end with the connection.

**Providers.** A small enum of collectors in `opsdeck-providers`. Milestone 1
has only the deterministic synthetic provider; the live daemon starts with no
providers until configuration support lands.

**Widget.** Pure QML on `org.kde.plasma.workspace.dbus`, with the minimum
Plasma version set to 6.4 in `metadata.json`. The widget only renders and
sends asynchronous calls; it never polls providers or runs processes. A
60-second refetch while the daemon is present guards against lost signals.

**CLI.** Uses the same contract and prints the same document, re-encoded, with
`--json`, so the widget, the CLI and scripts share one schema. Exit codes are documented in
dbus-api.md.

## Consequences

- Any number of widgets costs the daemon nothing extra: they read the same
  published document; polling depends on configuration, not on viewers.
- The JSON schema needs its own version and validation on both ends. The cost
  is accepted: it sidesteps every QML marshalling defect listed above and keeps
  one document for the widget, CLI and diagnostics.
- D-Bus introspection shows `s`, not the structure. The schema lives in
  dbus-api.md and in `opsdeck-core`.
- Plasma 6.3 and older are unsupported (Debian 13 ships 6.3). Plasma there
  reports the widget as written for a newer Plasma instead of failing on an
  unknown QML type.
- The QML D-Bus module has no published stability promise. If it changes, a
  QML extension module in C++ (about 100 lines) is the fallback; it would tie
  the widget to Qt's ABI and per-distribution builds.
- The session bus is not a boundary between processes of one user; see the
  [threat model](../threat-model.md).
- There is no D-Bus activation file. Whether the systemd user unit should
  enable activation is decided with packaging in milestone 4.

## Alternatives considered

- **Typed `a{sv}` structures.** Rejected: the QML bindings abort or truncate
  on exactly these types.
- **D-Bus properties with `PropertiesChanged`.** Rejected: QML `Properties`
  keeps stale values across daemon restarts and leaves changed values undecoded.
- **One object per provider under `ObjectManager`.** Rejected for now: more
  round trips and state to reconcile in QML for no gain at this size. May fit
  actions later.
- **A C++ QML plugin as the bridge.** Rejected as the default because of the
  distribution cost; kept as the fallback.
- **Polling the daemon from the widget.** Rejected: wakeups and latency grow
  with the number of widgets.
- **Plasma5Support's executable data engine, sockets or HTTP.** Rejected: the
  widget must not run commands, and QML has no client for the others without a
  compiled bridge.
