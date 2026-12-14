# Security policy

## Supported versions

OpsDeck has not been released yet. Security fixes go to the `main` branch.

## Reporting a vulnerability

Report vulnerabilities privately through GitHub's private vulnerability
reporting: open the repository's **Security** tab and choose **Report a
vulnerability**. Please do not open a public issue for a vulnerability.

Include the affected version or commit, the steps to reproduce, and the impact
you expect. Replace real hostnames, addresses, context names and URLs with
synthetic ones; never send credentials or private configuration.

## Scope

The [threat model](docs/threat-model.md) describes what OpsDeck protects and
what it does not. In scope, for example:

- the daemon executing anything that was not configured by the user, or
  accepting commands, hosts, paths or URLs over D-Bus;
- secrets or raw tool output reaching the snapshot, logs or the CLI;
- data that privacy mode should hide becoming visible;
- a client or the session being blocked, or resources growing without bound.

Out of scope: malware running as the same user, root or kernel compromise,
and what external applications display after an action starts them.
