# Tern

[![CI](https://github.com/dev-en-m/tern/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/dev-en-m/tern/actions/workflows/ci.yml)

A small macOS desktop HTTP client for [OpenCollection](https://github.com/opencollection-dev/opencollection) YAML collections, the default file format of [Bruno](https://www.usebruno.com/) 3.1 and later. Written in Rust with [egui](https://github.com/emilk/egui).

> **Status:** early development. The application opens an empty window. Features arrive in the order of the schedule in [PLAN.md](PLAN.md).

## Planned features (v1.0)

- Open, edit, create, and save collections, folders, and requests. Files stay compatible with Bruno.
- Method, URL, query and path parameters, and headers. You can disable each parameter and header.
- Bodies: JSON, text, XML, form URL-encoded, and multipart (text and files).
- Authentication: Basic, Bearer, and API key.
- Response view: status, time, size, formatted JSON, headers, cookies, raw body, and save to file.
- Unknown fields in a file stay in the file when Tern saves it.

## Not supported in v1.0

Environments and `{{variables}}`, inherited authentication, OAuth, Digest, and other authentication types, scripts and tests, GraphQL, gRPC, WebSocket, `.bru` files, and Windows and Linux.

## Security

Tern keeps passwords and tokens as plain text in the `.yml` files, as Bruno does. Do not commit real secrets to Git.

## Build

You need [Rust](https://rustup.rs/) (stable) on macOS.

```sh
cargo run -p app --release
```

## Project layout

| Crate | Purpose |
|---|---|
| `crates/collection` | Data model. Reads and writes the `.yml` files. |
| `crates/engine` | Builds and sends one HTTP request. |
| `crates/app` | The egui desktop application. |

## Contributing

The project uses git flow. `develop` is the merge branch.

1. Start a `feature/<name>` branch from `develop`.
2. Write [Conventional Commits](https://www.conventionalcommits.org/), for example `feat(engine): add bearer auth`.
3. Run the checks before you open a pull request:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all
   ```

4. Open a pull request into `develop`.

## License

[MIT](LICENSE)
