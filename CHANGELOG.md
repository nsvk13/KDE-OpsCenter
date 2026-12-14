# Changelog

All notable changes are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions will follow
[Semantic Versioning](https://semver.org/) once releases start.

## [Unreleased]

### Added

- `opsdeck-daemon`: per-user daemon serving D-Bus API version 1 on the session
  bus, with supervised provider workers, coalesced refresh requests, capped
  backoff with jitter, bounded queues and graceful shutdown.
- Demo mode: deterministic synthetic providers under a separate bus name,
  isolated from a live daemon.
- `opsdeck` CLI: `status`, `providers`, `refresh`, `doctor` and `demo`, with
  JSON output and documented exit codes.
- Plasma 6 widget: compact panel view, popup with provider details, tooltip,
  production warning, demo data toggle, and visible daemon loss and recovery.
- Nix flake with packages, a development shell, checks and a formatter.
- Isolated widget smoke test, which also checks that markup in daemon data
  never reaches a rich-text renderer, QML lint gate, architecture decision
  record, D-Bus API reference and threat model.
