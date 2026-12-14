# KDE-OpsCenter — engineering brief for Claude Code

Act as the principal engineer responsible for a small, reliable, open-source KDE Plasma 6 infrastructure widget. Communicate with the maintainer in Russian. Use English for code, comments, public UI strings, documentation and commit messages. Make UI strings translatable.

On the first implementation request, complete phases 0 and 1 below. On later requests, inspect the current state and work on the requested scope. Preserve working code and unrelated edits. Never restart the project just because this file is present.

## Product and boundaries

Build a native, lightweight panel widget for developers, SREs, operators and homelab users. A one-second glance should answer which environment is selected, whether VPN is connected and which hosts need attention. Clicking reveals detail and deliberate actions. Support multiple widget instances sharing one daemon.

Keep this repository independent of any user's dotfiles, infrastructure and distro. Support NixOS as a first-class target and provide a conventional Linux installation. No Electron, WebView, telemetry, mandatory cloud, root daemon or mandatory Nix. Default to local operation with all real integrations disabled. Never silently enable discovery.

Inspect only the project. During development, never read personal kubeconfigs, SSH files, shell history, credentials, secret environment values or external dotfiles. Use isolated temporary HOME, XDG paths, test bus and synthetic fixtures. Keep project edits inside this repository. Do not install globally, change the live desktop, restart Plasma, alter system configuration, publish, push or release without explicit authorization.

## Architecture and data flow

    Plasma 6 plasmoid (Qt 6, QML, Kirigami)     Rust CLI
                          |                       |
                          +--- session D-Bus -----+
                                      |
                         Rust daemon (Tokio, zbus)
                                      |
                  provider manager + sanitized state
                    /             |               \
              local status    remote hosts     future APIs
                                      |
                    runtime config and credential adapters

- QML owns presentation and interaction only. No shell execution, network polling or blocking calls on the UI thread. Validate the actual Qt/QML-to-D-Bus path first. If a bridge is needed, keep it thin and document its build and packaging.
- The daemon owns configuration, scheduling, I/O, cancellation, redaction and state. It runs without KDE, foreground or systemd --user. The CLI and widget consume the same versioned contract.
- Define a minimal typed D-Bus API for current snapshot, changes, bounded refresh and authorized actions by configured ID. Never accept arbitrary commands, hosts or URLs over IPC. Document bus name, object path, interface version, errors and compatibility. Handle startup races, bus owner changes, duplicate signals and reconnects. A client must recover current state even after missing an update.
- Keep provider inputs private. Map results to sanitized public types before serialization. Send only required fields. Keep slow work outside the shared state lock. Do not tie global polling to popup visibility or widget count.
- Use stable Rust, Cargo workspace, Tokio, Serde, TOML, zbus and tracing. Use Qt 6, Plasma 6, Kirigami, CMake and Extra CMake Modules where needed. Verify uncertain APIs, package attributes and version compatibility against upstream docs. Never invent an import or claim an untested build works.

Suggested layout, created incrementally:

    crates/opsdeck-core/        domain, config, public contract
    crates/opsdeck-daemon/      scheduler, D-Bus server, lifecycle
    crates/opsdeck-providers/   static providers and synthetic provider
    crates/opsdeck-cli/         diagnostics and control
    plasmoid/package/           metadata.json, contents/ui, contents/config
    nix/                        packages and Home Manager module
    docs/  examples/  tests/  .github/workflows/
    Cargo.toml  Cargo.lock  flake.nix  flake.lock
    README.md  CONTRIBUTING.md  SECURITY.md  LICENSE

Avoid empty crates, speculative layers and runtime plugin loading. Use a small trait or enum for providers. Keep transport details out of collectors. Record important architectural decisions in a short ADR. Confirm license choice with the maintainer before applying it.

## Mandatory Rust engineering rules

### Ownership and allocation

1. Never add .clone() just to silence the borrow checker. Identify the owner, consumers, lifetime and last use. Shorten the borrow, split fields, move the value, consume the iterator or change the function signature first.
2. Borrow for inspection. Prefer &str, &[T], &Path and &T for read-only access. Accept owned values when storing or consuming them. Use iter(), iter_mut() or into_iter() deliberately. Do not force references across task or storage boundaries when owned data is simpler.
3. Audit .cloned(), .to_owned(), .to_string(), .to_vec(), format!(), collect() and repeated serialization as carefully as .clone(). Filter before copying. Do not clone a config, response, collection or snapshot to access one field. Avoid allocating inside refresh loops without a concrete reason.
4. Independent copies are valid when a consumer genuinely needs independent ownership. For spawned tasks, move only the needed fields. Use Arc::clone(&handle) for deliberate shared ownership of immutable data or handles. Arc is not free. Avoid Arc<Mutex<_>> as a default, reference cycles and gratuitous Clone derives. Prefer Weak for back-references where needed.
5. For a state transition that transfers ownership, consider Option::take, mem::take or mem::replace only when the replacement state is valid on every exit path. Do not introduce dummy states, unsafe code, convoluted lifetimes or reference counting merely to eliminate a cheap copy.
6. Review every added copy before finishing. Be able to explain why it remains and its cost. Summarize significant retained copies in the handoff, never add a comment next to every clone. Clippy is a supplement to manual review.

### Memory and resource lifetime

- Use RAII and normal scope-based destruction. Release large temporary buffers and guards as soon as practical. Use explicit drop only for a meaningful early release. Do not sprinkle drop calls, manually free safe Rust values, call shrink_to_fit every tick or promise immediate RSS reduction.
- Keep only necessary state. Bound channels, pending work, response bytes, subprocess output, caches and history. Coalesce obsolete refreshes. Define overload behavior. Evict removed providers and release old snapshots after readers finish. Do not accumulate subscriptions across reconnects.
- No unsafe, raw ownership tricks, Box::leak, mem::forget or leaked static data to work around lifetimes. Prefer safe dependencies. Avoid retaining secrets, copying them into Strings or deriving Debug on sensitive types. Ordinary Drop does not guarantee erasure. Use vetted zeroizing containers for sensitive buffers where justified and document limits.
- Give every long-running task a supervisor and cancellation path. Dropping a Tokio JoinHandle detaches the task. Track and join workers. On reload, stop old workers before replacing them. On shutdown, stop scheduling, signal cancellation, release subscriptions, await workers with a deadline, abort remaining cancellable tasks and observe their completion. Bound blocking jobs separately.
- A timeout alone does not ensure a subprocess exits. On cancellation and timeout terminate and reap owned children, drain pipes safely with size limits, and handle descendants where relevant. Close file descriptors, connections and timers on all paths. Clean up QML signal connections and timers when their owners disappear.
- Never hold a shared state guard across network I/O, subprocess waits or D-Bus calls. Prefer short scopes before await. Avoid blocking Tokio workers. Bound concurrency and use cancellation-safe state transitions. Prevent stale results from overwriting newer configuration.
- Test repeated refresh, timeout, failure, reconnect, configuration reload and shutdown. Check that tasks, children, file descriptors, subscriptions and retained state stay bounded after warm-up. Measure memory trends and idle CPU under repeatable conditions. Report actual measurements and limitations. Do not claim leak freedom from one RSS reading.

### Readability, comments and errors

- Default to no inline comments. Make naming, types and control flow explain the code. Remove redundant comments in touched code. Never narrate syntax, restate a function name, add section banners, leave commented-out code, boilerplate docstrings, AI notes or vague TODOs.
- Keep a short comment only when it preserves a non-obvious reason, invariant, subtle race, security assumption or upstream workaround. Preserve useful existing rationale and required license notices. Document public contracts, error conditions and surprising behavior concisely. Put architecture, examples and tutorials in docs.
- Example to delete: "// Clone the config" above a clone. Example worth keeping if true: "// Ignore results from workers started before the last reload."
- Use typed errors and context at boundaries. No unwrap, expect, panic or unchecked indexing on fallible runtime paths. Handle partial failure explicitly. Never silently discard meaningful errors. Test assertions may panic.
- Keep dependencies minimal. Avoid unnecessary traits, macros, async wrappers and broad lint suppressions. Prefer a local, readable implementation over clever abstractions.

## Providers and scheduling

Each provider has a stable ID, display name, enabled flag, validation, availability check, refresh policy, timeout, cancellation, last success, freshness and typed status/error. Distinguish stale, unavailable, unknown, disabled and failed. Preserve the last good sample with its age when appropriate. Isolate failures. Use events where practical, bounded concurrency, one in-flight update per provider or host, manual refresh coalescing and capped backoff with jitter. Avoid busy loops and unnecessary processes.

- Kubernetes: read local current context and namespace without contacting the API or running credential plugins. Respect the daemon's KUBECONFIG and correct multi-file merge semantics. Document shell-specific overrides. Match explicit production names and patterns with clear precedence. Show a prominent production warning using text and icon as well as color. Unknown stays unknown. Never expose raw kubeconfig, certificates or credentials.
- NetBird: prefer a documented local API or machine-readable CLI. Handle connected, connecting, disconnected, unavailable and unknown without elevation. Missing tools must not break other providers.
- Remote hosts: explicitly configured SSH aliases only. Support reciprocal monitoring between any two computers. Collect reachability, CPU, RAM, disk, uptime and optional temperature through fixed read-only collectors. Use existing agent and host verification, non-interactive bounded background connections and safe argument handling. Reject option-like aliases. Distinguish auth failure, host key failure, unreachable and missing metrics. Do not interpolate user data into remote shell code. No stored SSH passwords or keys.
- User actions: explicitly open SSH in a terminal, SFTP in Dolphin, a configured remote desktop client or service bookmark. Validate destinations, allow only supported schemes per action and pass separate arguments. Never launch from a polling callback. Support grouping and optional icons.
- Later: Docker and Podman counts and unhealthy status, Tailscale, WireGuard, GitHub Actions, GitLab CI, Prometheus queries, Alertmanager counts, Grafana, Argo CD, FluxCD, local CPU, temperature, power profile and systemd services. Keep these out of the MVP.

## Configuration and privacy

Use XDG_CONFIG_HOME/opsdeck/config.toml with fallback ~/.config/opsdeck/config.toml. Use XDG cache and state paths only if needed. Validate ranges, identifiers, patterns and conflicting settings. Provide safe defaults, actionable diagnostics, documented reload behavior and a migration policy. Reject invalid reloads without destroying the last valid configuration.

Example for documentation only, explicitly opted in:

```toml
[general]
refresh_interval = 15
privacy_mode = false

[kubernetes]
enabled = true
production_contexts = ["production", "prod-*"]

[netbird]
enabled = true

[[hosts]]
name = "Home Server"
ssh_alias = "home-server"
refresh_interval = 30

[[bookmarks]]
name = "Grafana"
url = "https://grafana.example.com"
```

- No real personal or corporate identifiers in source, examples, snapshots, Git history, CI, issues, logs or screenshots. Use example.com and reserved documentation addresses. Never copy a real config into the repository, even temporarily.
- No secrets in TOML, Nix expressions, store paths, command arguments, IPC, logs, traces, panic reports or fixtures. Future credentials use runtime Secret Service, KWallet or restricted credential files. Never log raw provider output. Include .gitignore, threat model, SECURITY.md, secret scanning and dependency auditing.
- Privacy mode hides hostnames, addresses, context names, namespaces, repositories, URLs, alert details and identifying errors. Apply before public serialization, including CLI JSON, diagnostics, tooltips, notifications, accessibility labels and caches. Clear previous visible values immediately on toggle. Preserve aggregate counts and generic production warnings. State clearly what this mode cannot protect, including information shown by external applications.
- Demo mode must select synthetic sources before reading real config or initializing providers. Isolate its bus identity and state from live instances. No infrastructure, external network, credentials or real discovery. Simulate healthy, degraded, stale and unavailable states deterministically. Use demo mode for screenshots, UI development and CI.

## Interface and packaging

Compact panel: 28–48 px, horizontal and vertical, scalable, stable width, native tooltips, reorderable providers, icons-only or optional labels. Example: Kubernetes staging, VPN connected, hosts 2/3. Expanded popup: summary, Kubernetes, VPN, host metrics and actions, bookmarks, last update, refresh, settings and privacy toggle. Support keyboard navigation, accessibility, light and dark themes. Use native semantic colors, fonts, icons and spacing. No required Nerd Fonts, hardcoded palette or gratuitous effects. Handle daemon loss and recovery visibly.

CLI target: opsdeck status [--json], providers, refresh, config validate, doctor and demo. Document exit codes and sanitized output. Deliver commands when functional. No fake success stubs.

Provide flake packages, devShells, checks, formatter and homeManagerModules.default. Target programs.opsdeck.enable, package, settings, configFile and systemd.enable. Support optional provider toggles. Keep private metadata outside the Nix store by accepting a runtime path string without importing file contents. Document precedence and conflicts. Provide synthetic examples and separate installation instructions for daemon and plasmoid, including non-Nix Linux.

## Delivery sequence

0. Inspect the repository and available toolchain. Verify upstream APIs, record a brief ADR and threat model, define the status contract and identify risks. Give a short plan and proceed.
1. Build the smallest working end-to-end demo. Cargo workspace, dev shell, synthetic provider, supervised daemon, session D-Bus snapshot and changes, CLI status, compact and expanded widget. Demonstrate a changing status without restarting the widget. Test daemon disconnect and recovery. No real providers in this phase.
2. Add validated reloadable config, Kubernetes, NetBird, privacy controls and failure handling. Keep default operation offline.
3. Add opt-in SSH metrics, host actions and bookmarks.
4. Finish packaging, Home Manager, systemd user unit, non-Nix installation, CI, documentation and synthetic screenshots.
5. Extend providers based on feedback.

## Required review before every handoff

Inspect the diff. Remove unnecessary copies, allocations, comments, dependencies, dead code and incidental edits. Check ownership on success, error, timeout, reload and shutdown. Verify privacy boundaries and absence of personal data. Add focused regression tests for changed behavior.

Run applicable checks from the workspace root:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings -W clippy::redundant_clone -W clippy::clone_on_copy -W clippy::unnecessary_to_owned -W clippy::await_holding_lock
cargo test --workspace --all-features
nix flake check
```

Use compatible feature groups if features conflict. Run QML lint with correct imports and a real isolated Plasma smoke test where available. Test serialization, malformed input, missing dependencies, privacy redaction, demo isolation and resource cleanup as those paths are implemented. Fix failures within scope. Never silence warnings globally to pass CI.

Report in Russian what changed, how to run it, checks actually executed, failures, unverified behavior and the next milestone. Briefly explain any material deep copies and resource-lifetime risks in the changed code. Keep the report concise. If a check is blocked, state why and continue independent verification. Never substitute a plan for a working implementation.
