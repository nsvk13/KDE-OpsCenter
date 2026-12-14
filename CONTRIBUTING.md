# Contributing

## Engineering rules

- No `unsafe`, and no `unwrap`, `expect`, `panic!` or unchecked indexing on
  runtime paths. Errors are typed and carry context at boundaries.
- Everything is bounded: queues, concurrency, response and output sizes, and
  the time spent waiting on the bus, a provider or a child process. Every
  long-running task has a cancellation path and is joined on shutdown.
- QML only presents and interacts. It never runs commands or blocking work,
  and it shows daemon data only as plain text.
- Copies, allocations and dependencies need a reason; comments explain why,
  not what.
- No secrets in configuration, Nix expressions, arguments, IPC or logs, and no
  real personal or infrastructure identifiers anywhere in the repository. Use
  `example.com` and documentation addresses.

## Development shell

```sh
nix develop
```

The shell pins nixos-26.11 and provides Rust, clippy, rustfmt, rust-analyzer,
qmllint, the Plasma SDK, `plasmawindowed`, `dbus-daemon`, Python 3,
shellcheck, nixfmt, cargo-audit and gitleaks. It also sets `QML_IMPORT_PATH` for qmllint and drops
`QT_PLUGIN_PATH` and `NIXPKGS_QT6_QML_IMPORT_PATH` inherited from a running
Plasma session. `nix develop` still appends the host's `PATH` and
`XDG_DATA_DIRS`, and nixpkgs' Qt looks for plugins next to every `PATH` entry,
so Plasma tools started by hand in the shell can still load host Qt plugins.
The smoke test avoids this by starting `plasmawindowed` with a `PATH` reduced
to its own directory.

On a system whose nixpkgs differs from the pin, the first start downloads
about 1.2 GiB. `nix develop --override-input nixpkgs nixpkgs` reuses the
system's nixpkgs instead; the toolchain then has to provide Rust 1.89+ and
Plasma 6.4+.

Without Nix, install Rust 1.89 or newer, the D-Bus daemon, Python 3, qmllint
from Qt 6 and the Plasma 6 workspace.

## Checks

Run these from the repository root before sending changes:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings \
  -W clippy::redundant_clone -W clippy::clone_on_copy \
  -W clippy::unnecessary_to_owned -W clippy::await_holding_lock
cargo test --workspace --all-features
python3 plasmoid/check-qml.py plasmoid/package
scripts/plasmoid-smoke.sh
nix flake check
```

- The D-Bus tests start private `dbus-daemon` instances; nothing touches your
  session bus.
- `check-qml.py` fails on every qmllint finding except unqualified calls to
  the `i18n` family and reads of configuration keys declared in
  `contents/config/main.xml`, both of which qmllint cannot see. It also fails
  when a `Text`, `Label`, `Heading` or `SelectableLabel` does not set
  `textFormat: Text.PlainText`, or when a tooltip text comes without
  `toolTipTextFormat: Text.PlainText`.
- `scripts/plasmoid-smoke.sh` loads the widget into `plasmawindowed` with a
  private bus and a temporary home, starts the demo daemon from
  `target/debug`, and checks the first fetch, change signals, daemon loss and
  recovery, and a clean exit of the daemon and `plasmawindowed` after SIGTERM.
  Then `scripts/fixture-daemon.py` takes the demo daemon's name and serves
  `scripts/markup-snapshot.json`, whose text fields hold HTML and Markdown
  images: the test fails if the widget requests any of them, before or after
  the fixture leaves the bus, which would mean daemon data reached a rich-text
  renderer. It also fails when the widget's code or its
  logging category reports a warning or worse. It needs `python3`.
- `nix flake check` runs all of the above in the Nix sandbox. Flakes see only
  files tracked by Git, so `git add` new files first.

## Debugging the widget

The widget logs its data flow under the `io.github.opsdeck.widget` category,
silent by default:

```sh
QT_LOGGING_RULES="io.github.opsdeck.widget.debug=true" plasmawindowed io.github.opsdeck.opsdeck
```

Use the demo daemon for UI work and screenshots. Never use real hostnames,
context names, addresses or URLs in code, fixtures, screenshots or issues;
use synthetic names and `example.com`.

## Dependencies and secrets

Keep dependencies few. Run `cargo audit` after changing `Cargo.lock` and
`gitleaks detect` before publishing a branch.
