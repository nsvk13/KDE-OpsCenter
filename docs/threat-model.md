# Threat model

Status: covers the architecture in [ADR 0001](adr/0001-architecture.md) and
the D-Bus contract in [dbus-api.md](dbus-api.md). Items marked *planned* belong
to later milestones and are listed so that earlier code does not close the door
on them.

## What OpsDeck handles

| Asset | Examples | Exposure goal |
|---|---|---|
| Infrastructure metadata | Kubernetes context and namespace names, host display names, VPN state, bookmark URLs, error summaries | Shown to the user; never leaves the machine; hidden by privacy mode |
| Credentials of other tools | kubeconfig client certificates and tokens, SSH keys and agent, VPN keys | Never read, copied, logged or forwarded by OpsDeck |
| The user's desktop session | plasmashell responsiveness, terminals and file managers launched by actions | Never blocked; actions only by explicit user intent |
| Local resources | CPU, memory, file descriptors, child processes | Bounded and released on every path |

## Actors and trust boundaries

1. **The user** writes the configuration and triggers actions. Trusted, but
   configuration is validated because it is often copied from elsewhere.
2. **Other processes of the same user** can reach the session bus. The session
   bus is not a security boundary between processes of one user: any of them
   can read the published snapshot, call methods, or claim the bus name while
   the daemon is not running.
3. **Sandboxed applications** (Flatpak and similar) reach session-bus names only
   through the portal proxy's allow-list; OpsDeck does not ask to be exposed.
4. **Other local users** cannot connect to the user's session bus.
5. **Remote hosts and local tools** (*planned* providers) produce output that is
   treated as untrusted data.
6. **People who see the screen** (screen sharing, screenshots, shoulder
   surfing) see whatever the widget renders.

## Threats and mitigations

### IPC misuse by same-user processes

- *Command injection over IPC.* The interface accepts only provider
  identifiers that are validated against a fixed grammar and then looked up in
  the daemon's own configuration. No method takes commands, hosts, paths or
  URLs. *Planned* actions are referenced by configured ID only and are executed
  with separate arguments, never through a shell.
- *Resource exhaustion.* Refresh requests are coalesced per provider and
  limited to one attempt per provider per minimum interval; concurrency of
  refreshes is bounded; the snapshot has a fixed upper size; method handlers do
  not wait on provider I/O.
- *Data harvesting.* Anything in the snapshot is readable by every same-user
  process, so the snapshot contains only display data: no addresses unless
  displayed, no aliases, no credentials, no raw tool output. Accepting this is a
  deliberate consequence of using the session bus.
- *Daemon impersonation.* A process that claims the bus name before the daemon
  can feed false status to clients. This cannot be prevented on the session
  bus. The daemon requests its name without queueing or replacement and exits
  if the name is taken, so the conflict is visible. Clients never execute
  anything based on snapshot content; *planned* actions are executed by the
  daemon from its own configuration.

### Untrusted text reaching the user

Context names, host names and error messages can contain terminal escape
sequences, bidirectional overrides or markup.

- The daemon replaces control characters, bidirectional formatting characters
  and line or paragraph separators, and truncates every free-text field to
  128 bytes before publishing.
- The widget renders every data string as plain text, never as rich text, so
  markup cannot load resources or change layout. Components that always render
  rich text, such as Kirigami's `InlineMessage`, only ever get fixed,
  translated text. The QML lint gate fails unless every text element and
  every tooltip of the widget sets plain text. The smoke test serves a
  snapshot whose text fields hold HTML and Markdown images and fails if the
  widget requests any of them, also after the daemon has left the bus.
  Tooltips render only on hover, so for them the lint rule is the only check.
- The CLI treats the daemon as untrusted too, since any same-user process can
  claim the name while the daemon is down. Its human-readable output passes
  every peer string through the same sanitizer, and its error messages either
  sanitize peer text or quote it with Rust's escaping; `--json` writes those
  characters as `\u` escapes, which keeps the JSON value unchanged. It rejects
  documents over 64 KiB or with more than 32 providers, and gives up on the
  bus or the daemon after five seconds.

### Credential exposure

- OpsDeck never stores secrets in its configuration, Nix expressions, command
  arguments, IPC, logs or fixtures. Future credentials use Secret Service,
  KWallet or restricted credential files resolved at runtime.
- *Planned* Kubernetes support reads only the current context and namespace,
  without contacting the API server or running credential plugins, and drops
  the rest of the kubeconfig after parsing.
- *Planned* SSH support relies on the user's agent and known-hosts
  verification, runs non-interactively, and never handles passwords or keys.
- Logs contain identifiers and error kinds, never raw provider output. The
  widget's debug log category reports only daemon instance ids, generation
  numbers and D-Bus error names, never snapshot content.

### Hostile remote or tool output (*planned* providers)

Collectors run fixed read-only commands, never interpolate user data into
remote shell code, read bounded amounts of output, parse strictly, time out,
and terminate and reap their child processes on timeout and cancellation.

### Desktop availability

- The widget performs only asynchronous D-Bus calls and never runs commands.
- The widget shows daemon loss and recovers by itself when the daemon returns.
- The daemon bounds queues, concurrency, retained history and snapshot size,
  and polls on its own schedule regardless of how many widgets are open.

### Exposure to onlookers

*Planned* privacy mode hides hostnames, addresses, context names, namespaces,
repositories, URLs, alert details and identifying errors before serialization,
while keeping aggregate counts and the generic production warning. It cannot
hide what external applications opened by actions display.

### Demo mode leaking into live state

Demo mode selects synthetic providers before any configuration is read, uses
its own bus name, and touches no network, credentials or discovery mechanisms.
A demo daemon and a live daemon can run side by side without seeing each
other.

### Supply chain

Dependencies are kept few and locked (`Cargo.lock`, `flake.lock`). The
development shell provides `cargo audit` and `gitleaks`; *planned* CI runs
both on every change.

## Non-goals

- Protecting status data from malware running as the same user.
- Protecting against root or a compromised kernel.
- Hiding information that external applications show after an action starts.
