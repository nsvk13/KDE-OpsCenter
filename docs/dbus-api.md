# D-Bus API, version 1

The daemon publishes its state on the **session bus**. The widget and the CLI
are clients of this API; nothing else in OpsDeck talks to the daemon.

> The `io.github.opsdeck` namespace is provisional until the first release.

## Names

| What | Value |
|---|---|
| Bus name, live daemon | `io.github.opsdeck.OpsDeck1` |
| Bus name, demo daemon | `io.github.opsdeck.OpsDeck1.Demo` |
| Object path | `/io/github/opsdeck/OpsDeck1` |
| Interface | `io.github.opsdeck.OpsDeck1.Status` |
| Error prefix | `io.github.opsdeck.OpsDeck1.Error` |

The major version is part of every name. A demo daemon serves the same object
and interface under its own bus name, so the two never answer for each other.

The daemon requests its name with `DO_NOT_QUEUE` and without
`ALLOW_REPLACEMENT` or `REPLACE_EXISTING`. A second daemon started while the
name is owned exits with status 3 and leaves the first one untouched; so does
a daemon that cannot connect to the session bus. If the daemon ever loses its
name or its bus connection, it shuts down with status 1. A client can
therefore treat a change of the name's owner as a daemon restart.

No activation file is installed yet. Until there is one, method calls to a
name nobody owns fail with `org.freedesktop.DBus.Error.ServiceUnknown`.

## Interface `io.github.opsdeck.OpsDeck1.Status`

| Member | Kind | Signature | Description |
|---|---|---|---|
| `Version` | property, read-only, `const` | `u` | API revision within version 1, currently `1`. Raised only for backwards-compatible additions. |
| `GetSnapshot` | method | `()` → `(s snapshot)` | Returns the current state as a UTF-8 JSON document, described below. |
| `SnapshotChanged` | signal | `(s snapshot)` | Carries each new snapshot document. |
| `RefreshAll` | method | `()` → `()` | Asks for a refresh of every provider. |
| `Refresh` | method | `(s id)` → `()` | Asks for a refresh of the provider with this id. |

`SnapshotChanged` is emitted at most once per 250 ms; changes within that
window are folded into the next signal, which carries the latest document.

The snapshot is exposed through a method and a signal rather than a property
because the Plasma QML D-Bus bindings return property values in inconsistent
shapes and do not re-read them when the service restarts. See
[ADR 0001](adr/0001-architecture.md).

Refresh methods reply as soon as the request is recorded, not when the refresh
has run; the result arrives as a snapshot change. Requests are idempotent and
coalesced per provider: while a refresh is pending, more requests for the same
provider are merged into it, and a provider is refreshed at most once every two
seconds on request. A refresh request never interrupts a running attempt.

### Errors

| Name | Returned by | Meaning |
|---|---|---|
| `io.github.opsdeck.OpsDeck1.Error.InvalidProviderId` | `Refresh` | The argument does not match the provider id grammar. |
| `io.github.opsdeck.OpsDeck1.Error.UnknownProvider` | `Refresh` | No configured provider has this id. |
| `org.freedesktop.DBus.Error.ServiceUnknown` | any call | No daemon owns the bus name. |
| `org.freedesktop.DBus.Error.UnknownMethod` | any call | The daemon is older than the client; fall back or ask the user to update. |

Error messages are plain English for logs and diagnostics. Clients branch on
the error name only.

A provider id is 1 to 64 bytes of `a-z`, `0-9`, `-` and `_`, starting with a
letter or a digit.

## Snapshot document, schema version 1

```json
{
  "schema_version": 1,
  "daemon": {
    "version": "0.1.0",
    "mode": "demo",
    "instance_id": "84537d29b0cbc74a",
    "started_at": 1797201546
  },
  "generation": 22,
  "generated_at": 1797201558,
  "attention": "warning",
  "providers": [
    {
      "id": "kubernetes",
      "kind": "kubernetes",
      "status": "ok",
      "freshness": "fresh",
      "attention": "warning",
      "last_attempt": 1797201557,
      "last_success": 1797201557,
      "kubernetes": { "context": "production", "namespace": "payments", "production": true }
    },
    {
      "id": "edge",
      "kind": "host",
      "name": "Edge gateway",
      "status": "failed",
      "freshness": "fresh",
      "attention": "warning",
      "last_attempt": 1797201558,
      "last_success": 1797201549,
      "error": { "kind": "timeout", "message": "timed out" },
      "host": { "cpu_percent": 12, "memory_percent": 34, "disk_percent": 48, "uptime_seconds": 32400 }
    }
  ]
}
```

Times are Unix seconds (UTC). Optional fields are omitted rather than set to
`null`.

### Top level

| Field | Type | Description |
|---|---|---|
| `schema_version` | integer | `1`. A client must reject any other value. |
| `daemon.version` | string | Daemon release, for diagnostics. |
| `daemon.mode` | `live`, `demo` | `demo` means all data is synthetic. |
| `daemon.instance_id` | string | Random per daemon start. |
| `daemon.started_at` | time | When this daemon instance started. |
| `generation` | integer | Starts at 1 for each instance and increases with every published change. Stays below 2^53. |
| `generated_at` | time | When this document was produced. |
| `attention` | attention | Highest attention among providers that are not disabled; `ok` without providers. |
| `providers` | array | At most 32 entries, in configuration order. |

### Provider

| Field | Type | Description |
|---|---|---|
| `id` | provider id | Stable identifier from the configuration. |
| `kind` | `kubernetes`, `vpn`, `host` | Selects which sample field may be present. |
| `name` | string, optional | Display name. When absent, show a localized default for the kind. |
| `status` | `ok`, `disabled`, `unavailable`, `failed`, `unknown` | Outcome of the latest attempt. `unknown` until the first attempt finishes. |
| `freshness` | `fresh`, `stale`, `missing` | Age of the last good sample against the provider's threshold. `missing` when there is none. |
| `attention` | attention | How urgently this provider needs a look. |
| `last_attempt`, `last_success` | time, optional | Start of the latest attempt; time the latest successful result was recorded. |
| `error` | object, optional | Present when `status` is `failed` or `unavailable`: `kind` is one of `timeout`, `unavailable`, `unreachable`, `auth_failed`, `host_key_failed`, `invalid_data`, `internal`; `message` is an optional short description. |
| `kubernetes` | object, optional | `context` (absent when no current context is selected), `namespace` (absent when the context names none) and `production` (boolean; a client shows its production warning even when `context` is absent). A provider that cannot read the current context reports `failed` or `unavailable`, never a sample without one. |
| `vpn` | object, optional | `state`: `connected`, `connecting`, `disconnected` or `unknown`. |
| `host` | object, optional | `cpu_percent`, `memory_percent`, `disk_percent` (0–100), `uptime_seconds`, `temperature_celsius`; each optional. |

The sample objects hold the **last good sample**. After a failure they stay in
place so clients can show the last known values together with the error and
the freshness.

`freshness` is computed on the monotonic clock, which stops while the system
is suspended. After a resume, a sample taken before the suspend stays `fresh`
until a newer successful result replaces it or until it has been as old as
the provider's threshold in awake time, whichever comes first; a failed
attempt does not end this window. The next attempt is due after the rest of
the current interval or backoff, ±10 %, or sooner after a manual refresh; it
then waits for a free refresh slot and can take up to the provider's timeout. `last_attempt` and `last_success` are wall-clock times, so ages
computed from them include the suspend.

`attention` is one of `ok`, `warning`, `critical` and `unknown`. The daemon
sends `unknown` when it cannot judge yet: for a provider whose `status` is
`unknown`, as every provider is in the first document of an instance, or
`unavailable`, and for a VPN in an unknown state. A stale sample raises a
provider's attention to at least `warning`. Clients order attention as
`ok < unknown < warning < critical` and treat any value they do not recognise
as `unknown`.

### Guarantees

- Every free-text field (`name`, `context`, `namespace`, `message`,
  `daemon.version`) is at most 128 bytes and contains no control characters,
  no Unicode bidirectional formatting characters (U+061C, U+200E, U+200F,
  U+202A–U+202E, U+2066–U+2069) and no line or paragraph separators (U+2028,
  U+2029). Clients still display it as plain text, since markup characters
  such as `<` and `&` are allowed.
- The document is at most 64 KiB and lists at most 32 providers. The CLI
  rejects documents beyond either bound.
- The snapshot never contains credentials, raw tool output, SSH aliases or
  anything not meant for display.

## Compatibility

Within version 1 the daemon may add properties, methods, errors, JSON fields
and enum values. Clients must ignore unknown fields, treat unknown enum values
as `unknown`, and handle `UnknownMethod` from older daemons. Removing or
changing the meaning of anything is a breaking change: it gets new names
(`OpsDeck2`) and `schema_version` 2, and the daemon serves the old version
alongside the new one for at least one release.

## Client recovery

A client stays correct across daemon restarts, missed signals and duplicate
signals with this procedure:

1. Watch the owner of the bus name and subscribe to `SnapshotChanged`
   **before** fetching anything.
2. Call `GetSnapshot`.
3. Accept a document only if its `instance_id` differs from the current one or
   its `generation` is higher. This drops duplicate and reordered documents.
4. When the name loses its owner, keep the last document but show the daemon as
   lost and the data as outdated. When a new owner appears, go back to step 2.
5. Optionally call `GetSnapshot` at a slow interval; step 3 makes this
   harmless.

Because the daemon never allows its name to be taken over, an owner change
always passes through "no owner", so watchers that only report registration
and unregistration still see every restart.

## CLI exit codes

| Code | Meaning |
|---|---|
| 0 | Success. |
| 1 | Other failure: bus error, timeout, an error reply other than the two below, or output that cannot be written. A closed pipe ends the command quietly with this code. |
| 2 | Invalid command line. |
| 3 | No session bus, or no daemon owns the name. For `opsdeck demo`: no session bus, or a demo daemon already runs. |
| 4 | The daemon answered with a document this CLI cannot read or, with `--json`, cannot re-encode. |
| 5 | The daemon rejected the request (invalid or unknown provider id). |
