<img src="crates/app/assets/icon.svg" alt="Tern icon" width="96">

# Tern

[![CI](https://github.com/dev-en-m/tern/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/dev-en-m/tern/actions/workflows/ci.yml)

A small macOS desktop HTTP client for [OpenCollection](https://github.com/opencollection-dev/opencollection) YAML collections, the default file format of [Bruno](https://www.usebruno.com/) 3.1 and later. Written in Rust with [egui](https://github.com/emilk/egui).

![Tern selects a request, selects the httpbin environment, sends the request, and shows the formatted JSON response](docs/demo.gif)

![Tern with the demo collection open: the request tree, the params editor, and a formatted JSON response, with the httpbin environment selected and three request tabs open](docs/screenshot.png)

## Features

- Open a collection folder. Folders and requests show as a tree, in `seq` order.
- Create collections, folders, and requests. File names are slugs of the name (`Create User` → `create-user.yml`).
- Edit method, URL, query and path parameters, and headers. Each parameter and header can be disabled.
- Bodies: JSON (checked before it is sent), text, XML, form URL-encoded, and multipart (text and files).
- Authentication: Basic, Bearer, and API key (in a header or in the query string).
- `auth: inherit`: the request uses the auth of the nearest folder that has one, else the auth of the collection. The Auth tab shows the source.
- Environments from `environments/*.yml`, and an environment selector. "No environment" is a valid selection.
- `{{variables}}` in the URL, parameters, headers, body, and authentication. The order of precedence is the order of Bruno: request, folder, environment, collection. A warning names the variables that have no value.
- Request settings in a Settings tab: timeout, follow redirects, and maximum number of redirects. Tern uses them when it sends. "Encode URL" is kept in the file, but Tern always encodes the URL.
- Response: status, time, size, formatted JSON with colors, headers, cookies, raw response, and "Save response".
- Tabs: each request opens in its own tab, with its own edit copy, unsaved-changes dot (•), and response. When you close a tab with unsaved changes, Tern asks: save, discard, or cancel.
- Rename and delete requests and folders: secondary-click an item in the tree. Rename changes the name and the file name. Delete asks for confirmation first. Open tabs follow a rename or a delete.
- Assertions from `runtime.assertions`: `res.status`, `res.body` with a path (`res.body.items[0].id`), and `res.headers.<name>`, with the operators `eq`, `neq`, `contains`, `gt`, `gte`, `lt`, `lte`, and `isDefined`. The results show in the Tests tab of the response.
- Runner: **Run collection** in the toolbar, or **Run folder** in the menu of a folder. Tern sends the saved requests in `seq` order on a background thread and shows a table with name, status, time, and assertion results. **Stop** ends the run after the current request.
- Keyboard: <kbd>⌘</kbd> <kbd>S</kbd> saves, <kbd>⌘</kbd> <kbd>Enter</kbd> sends.
- Saves are atomic, and fields that Tern does not know stay in the file.
- Requests run on a background thread, so the window does not freeze.

## Not supported in v1.1

Tern opens files with these items without an error and keeps them when it saves. The window shows a "not supported" message.

- Values of secret variables. Bruno keeps them outside the files, so Tern shows them as missing.
- Editing environments in Tern. Edit the files in Bruno or in a text editor.
- Runtime, global, process environment (`{{process.env.NAME}}`) and dynamic (`{{$guid}}`) variables.
- Inherited auth of a type that Tern does not support. Tern shows a message and does not send the request.
- OAuth 1, OAuth 2, Digest, NTLM, AWS Signature 4, and WSSE.
- Scripts, actions, and tests (`runtime.scripts`, `runtime.actions`). Tern keeps them in the file and does not run them.
- Other assertion operators (for example `matches` or `isEmpty`) and other left sides (for example `res.responseTime`). They show as "Not supported".
- GraphQL, gRPC, and WebSocket requests.
- Body variants (a list of bodies), and the `file` and `sparql` body types.
- `.bru` collections.
- Windows and Linux.

## Security

> [!WARNING]
> Tern keeps passwords and tokens as plain text in the `.yml` files, as Bruno does. Do not commit real secrets to Git.

## Build

You need [Rust](https://rustup.rs/) (stable) on macOS.

```sh
cargo run -p app --release
```

To try it, click **Open collection** and select the folder `examples/demo`. Then select the environment **httpbin** in the toolbar. The demo has 15 ready requests to [httpbin.org](https://httpbin.org): query and path params, headers, all five body types, Basic, Bearer, and API key auth, cookies, a 404, and an HTML page.

The folders in `fixtures/` are test data. Some files in them are broken on purpose.

## Architecture

```
 Disk (.yml files)
      │  load_collection(path)
      ▼
 collection::Collection  (tree of folders and requests)
      │  select a request, edit it
      ▼
 app state (selected request, edit copy)
      │  Send
      ▼
 engine::send(request) on a background thread
      │  result through a channel
      ▼
 engine::Response (status, time, size, headers, cookies, body)
      │
      ▼
 Response panel
```

| Crate | Purpose |
|---|---|
| `crates/collection` | Data model. Reads, writes, and creates the `.yml` files. Unknown fields go into `other` maps and are written back. |
| `crates/engine` | Builds and sends one request with the blocking `reqwest` client. No async runtime. |
| `crates/app` | The `egui` desktop application. Tested with `egui_kittest`. |

## Compatibility

- OpenCollection specification version `1.0.0`.
- Tested with collections in the format of Bruno 3.1 and later, including two public collections from GitHub. One of them (`fixtures/collections/kumo`, 26 requests, MIT license) has an environment and inherited bearer auth. It loads, sends, and saves back with no change.

## Known limits

- YAML comments are not kept after a save. The order of keys can change, and strings can get different quotes.
- In the URL, the query string is replaced by the query parameters when the request has any.
- Folder and collection settings are not used. A request setting with the value `inherit` gives the default (30 seconds, follow up to 5 redirects).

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

The app icon is the bird emoji (1F426) from [OpenMoji](https://openmoji.org), licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
