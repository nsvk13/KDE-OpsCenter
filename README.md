<div align="center">

# 🛰️ OpsDeck

**Kubernetes context, VPN and host health: one glance from your Plasma panel.**

A lightweight, native KDE Plasma 6 widget backed by a per-user Rust daemon.<br>
No Electron, no WebView, no telemetry, no root. Offline until you say otherwise.

[![CI](https://img.shields.io/github/actions/workflow/status/nsvk13/KDE-OpsCenter/ci.yml?branch=main&style=for-the-badge&logo=github&label=CI)](https://github.com/nsvk13/KDE-OpsCenter/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=for-the-badge)](LICENSE)
[![Status](https://img.shields.io/badge/status-early%20development-orange?style=for-the-badge)](CHANGELOG.md)

[![KDE Plasma](https://img.shields.io/badge/KDE%20Plasma-6.4%2B-1d99f3?style=for-the-badge&logo=kde&logoColor=white)](https://kde.org/plasma-desktop/)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-dea584?style=for-the-badge&logo=rust&logoColor=black)](https://www.rust-lang.org/)
[![Nix flake](https://img.shields.io/badge/Nix-flake-5277C3?style=for-the-badge&logo=nixos&logoColor=white)](flake.nix)
[![Telemetry](https://img.shields.io/badge/telemetry-none-2ea44f?style=for-the-badge)](docs/threat-model.md)

[![Quick start](https://img.shields.io/badge/%E2%96%B6-Quick%20start-2ea44f?style=for-the-badge)](#-quick-start)
[![CLI](https://img.shields.io/badge/%3E__-CLI-24292f?style=for-the-badge)](#-cli)
[![D-Bus API](https://img.shields.io/badge/%F0%9F%93%A1-D--Bus%20API-1d99f3?style=for-the-badge)](docs/dbus-api.md)
[![Threat model](https://img.shields.io/badge/%F0%9F%9B%A1-Threat%20model-d73a4a?style=for-the-badge)](docs/threat-model.md)
[![Contributing](https://img.shields.io/badge/%F0%9F%A4%9D-Contributing-8957e5?style=for-the-badge)](CONTRIBUTING.md)

</div>

---

> [!IMPORTANT]
> **Status: milestone 1, demo only.** The daemon, the CLI and the widget work
> end to end with synthetic data. Configuration and real providers
> (Kubernetes, NetBird, SSH hosts) come in the next milestones; until then the
> live daemon reports no providers.

## ✨ Highlights

| | |
|---|---|
| 👁️ **One-second glance** | Environment, VPN and host health in a compact panel view; click for detail. |
| 🧩 **Many widgets, one daemon** | Any number of widget instances share a single status source. |
| 🔒 **Private by design** | Offline by default, no telemetry, no cloud, no root daemon, no secrets in IPC. |
| 🚨 **Production warning** | Text, icon and colour, never colour alone. |
| 🔁 **Resilient** | Daemon loss and recovery are visible; a client re-syncs after any missed update. |
| 🧪 **Demo mode** | Deterministic synthetic data under its own bus name, isolated from a live daemon. |
| ⌨️ **Scriptable** | The `opsdeck` CLI speaks the same versioned contract, with JSON output. |

## 🏗️ Architecture

```mermaid
flowchart TD
    W["🖼️ Plasma widget<br/>(Qt 6, QML, Kirigami)"] -- session D-Bus --> D
    C["⌨️ opsdeck CLI"] -- session D-Bus --> D
    D["🦀 opsdeck-daemon<br/>(Tokio, zbus)"] --> M["provider manager<br/>+ sanitized state"]
    M --> S["🧪 synthetic provider"]
    M -.-> K["☸️ Kubernetes"]
    M -.-> V["🔐 NetBird"]
    M -.-> H["🖥️ SSH hosts"]
```

Dashed boxes are planned. Bus name `io.github.opsdeck.OpsDeck1`; read more in the
[architecture decision](docs/adr/0001-architecture.md),
[D-Bus API and snapshot schema](docs/dbus-api.md) and
[threat model](docs/threat-model.md).

## 📋 Requirements

- Linux with a session D-Bus
- Plasma 6.4 or newer for the widget
- Rust 1.89 or newer to build, or Nix with flakes

## 🚀 Quick start

```sh
nix develop          # or install Rust 1.89+ and the D-Bus daemon yourself
cargo build
target/debug/opsdeck demo
```

The demo daemon runs in the foreground with deterministic synthetic data under
its own bus name, `io.github.opsdeck.OpsDeck1.Demo`. It reads no configuration,
contacts nothing and can run next to a live daemon. In a second terminal:

```sh
target/debug/opsdeck --demo status
target/debug/opsdeck --demo status --json
target/debug/opsdeck --demo doctor
```

## 🧩 Install the widget

```sh
kpackagetool6 --type Plasma/Applet --install plasmoid/package
# after pulling changes:
kpackagetool6 --type Plasma/Applet --upgrade plasmoid/package
```

Add **OpsDeck** to a panel from *Add or Manage Widgets*. To see the demo data,
keep `opsdeck demo` running and enable *Use demo daemon* in the widget
settings.

With Nix, `.#opsdeck-plasmoid` installs the widget into
`share/plasma/plasmoids`. Add it to `environment.systemPackages` or, with Home
Manager, to `home.packages`; Plasma finds it there. A Home Manager module
arrives with milestone 4.

## 🦀 Run the daemon

```sh
opsdeck-daemon                  # live daemon in the foreground, logs to stderr
opsdeck-daemon --demo           # the same as `opsdeck demo`
OPSDECK_LOG=debug opsdeck-daemon
```

With Nix: `nix build .#opsdeck` builds both programs and runs the test suite;
`nix run . -- --demo status` runs the CLI. A systemd user unit comes with
milestone 4.

Only one daemon of each kind can run per session. A second one exits with
status 3 and leaves the first untouched; so does a daemon started without a
session bus.

## 💻 CLI

```
opsdeck [--demo] status [--json]     current status
opsdeck [--demo] providers [--json]  providers with their state
opsdeck [--demo] refresh [<id>]      ask for a refresh of one provider or all
opsdeck [--demo] doctor              diagnose the connection to the daemon
opsdeck demo                         run a demo daemon in the foreground
```

`status --json` prints the snapshot document described in the
[API](docs/dbus-api.md#snapshot-document-schema-version-1), and `providers --json` prints its
`providers` array. Both re-encode the document: unknown fields are kept, keys
come out sorted, a repeated key keeps its last value, numbers beyond 64-bit
integers or double precision are rounded, and a document nested too deeply to
re-encode ends with exit code 4. Control and bidirectional
formatting characters from the daemon are written as `\u` escapes, so both are
safe to print to a terminal. Exit codes are listed
[there as well](docs/dbus-api.md#cli-exit-codes).

## 🗺️ Roadmap

- [x] **Milestone 1**: daemon, D-Bus contract, CLI, widget and demo mode
- [ ] **Milestone 2**: validated reloadable config, Kubernetes, NetBird, privacy mode
- [ ] **Milestone 3**: opt-in SSH host metrics, host actions, bookmarks
- [ ] **Milestone 4**: Home Manager module, systemd user unit, packaging, screenshots
- [ ] **Later**: Docker and Podman, Tailscale, WireGuard, CI systems, Prometheus, Argo CD, Flux

## 🤝 Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the development shell and the
checks, and [SECURITY.md](SECURITY.md) for reporting vulnerabilities.
Commits follow [Conventional Commits](https://www.conventionalcommits.org/).

## 📄 License

GPL-3.0-or-later. See [LICENSE](LICENSE).
