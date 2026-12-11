# Hello World

A standalone MoviePilot plugin using the [Rust SDK](../../sdk/src/lib.rs). This directory owns the plugin source, Cargo package and manifest, including its settings and event declarations.

Run `pnpm plugin:hello-world` from the workspace root. The build tool packages the executable, platform-specific manifest, this README and the project license under `target/plugins/hello-world`. Import that directory from the desktop application's Plugins page, review it and enable it. `pnpm plugins:build` builds every plugin under `packages/plugins`.

- `hello.echo` returns the supplied JSON parameters, including `null`.
- `hello.configuration` returns selected public settings and the application language. It never returns the declared API token.
- `hello.event` returns the delivery ID, kind and title for download, organization, subscription-completion and site-refresh events. It performs no external actions.

The settings demonstrate strings, integers, booleans, choices and an optional OS-vault credential. The credential is excluded from results; never log or return private configuration. See the [plugin guide](../../../docs/guides/plugins.md) for the protocol, packaging and host behavior.
