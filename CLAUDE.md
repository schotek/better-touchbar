# Better Touchbar

A public fork of https://github.com/AsahiLinux/tiny-dfr, published at
https://github.com/schotek/better-touchbar under the same MIT / Apache-2.0 licences.
The owner works on it together with Claude.

tiny-dfr does not accept contributions from automated agents (its own AGENTS.md / CLAUDE.md say so).
Respect that:

- Never open pull requests, issues or comments on tiny-dfr from this work.
- Never push to the `upstream` remote (its push URL is disabled on purpose). `origin` is this project.
- Keep the LICENSE files and the tiny-dfr copyright notice intact.

Only the project is renamed. The binary, the systemd service and the config paths keep the `tiny-dfr`
name so the fork stays a drop-in replacement. Build with `cargo build --release`.
