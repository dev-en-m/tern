# Plan: OpenCollection HTTP Client in Rust (egui)

A small desktop application for macOS. It opens, edits, creates, and runs collections in the OpenCollection YAML format (the default file format of Bruno 3.1 and later).

This is a portfolio project. The plan is for a person who is new to Rust and has 1 to 2 weeks.

---

## 1. Scope

### 1.1 In scope (version 1.0)

| Area | What the application does |
|---|---|
| Collections | Open a collection folder. Show folders and requests as a tree, in `seq` order. |
| Create | Create a new collection, a new folder, and a new request. |
| Edit and save | Edit a request in the application. Save it back to its `.yml` file. |
| Request | Method, address, query parameters, headers. Each parameter and header can be disabled. |
| Body | `json`, `text`, `xml`, `form-urlencoded`, `multipart-form` (text fields and files). |
| Authentication | `basic`, `bearer`, `apikey` (in a header or in the query string). Request level only. |
| Response | Status, time, size. Formatted JSON with colors. Headers tab. Cookies tab. Raw tab. "Save response" button. |
| Platform | macOS only. |
| App icon | The window and Dock show the bird icon (`crates/app/assets/icon.svg`, OpenMoji 1F426). |
| Quality | Unit tests, integration tests with a mock server, continuous integration on GitHub Actions, README with screenshots and a GIF. |

### 1.2 Out of scope (version 1.0)

The application must not crash when a file contains these items. It must keep them in the file when it saves (see section 4.4). It shows a small "not supported" label in the interface.

Version 1.1 added environments, `{{variables}}`, `auth: inherit` and assertions. See section 11.

- Environments and `{{variables}}`. The application sends `{{name}}` as plain text and shows a warning.
- `auth: inherit`, folder-level and collection-level authentication.
- OAuth 1, OAuth 2, Digest, NTLM, AWS Signature 4, WSSE.
- Scripts, assertions, actions, tests in the `runtime` section.
- GraphQL, gRPC, WebSocket requests.
- Body variants (a list of bodies) and the `file` body type.
- `.bru` files.
- Windows and Linux.

### 1.3 Decisions from the interview

| Question | Decision |
|---|---|
| Language | Rust |
| Interface | Desktop application with egui (through `eframe`) |
| File access | Read, edit, save, and create |
| Authentication location | Request level only |
| Secrets | Kept as plain text in the `.yml` file (the README must warn about Git) |
| Plan format | This Markdown file |

---

## 2. The OpenCollection file format (what you must support)

Source: the official type definitions in the `opencollection-dev/opencollection` repository on GitHub (`packages/oc-types/src`), and the Bruno documentation.

### 2.1 Folder layout on disk

```
my-collection/
├── opencollection.yml      # collection root file
├── users/
│   ├── folder.yml          # folder information (name, seq)
│   ├── create-user.yml     # one request
│   └── get-user.yml
└── health.yml
```

Rules:

- A folder is a collection when it contains `opencollection.yml`.
- A sub-folder is a folder item. `folder.yml` is optional. If it is missing, use the folder name.
- Each other `.yml` file is one request.
- Sort items by `info.seq`. If `seq` is missing, sort by name.
- A collection cannot mix `.bru` and `.yml` files. If you find `bruno.json`, show the message "This is a .bru collection. It is not supported."

### 2.2 Collection root file (`opencollection.yml`)

The root type has these optional fields: `opencollection` (the specification version), `info`, `config`, `items`, `request`, `docs`, `bundled`, `extensions`.

Minimum file that your application writes for a new collection:

```yaml
opencollection: "1.0.0"
info:
  name: My Collection
```

> Check: create a collection in Bruno, then open its `opencollection.yml`. Make sure that your new-collection file has the same fields. Do this in target 3.

### 2.3 Folder file (`folder.yml`)

```yaml
info:
  name: Users
  type: folder
  seq: 1
```

### 2.4 Request file

```yaml
info:
  name: Create User
  type: http
  seq: 2
  tags:
    - smoke

http:
  method: POST
  url: https://api.example.com/users
  params:
    - name: limit
      value: "10"
      type: query          # query or path
  headers:
    - name: Content-Type
      value: application/json
      disabled: true       # optional
  body:
    type: json             # json | text | xml | form-urlencoded | multipart-form
    data: |-
      { "name": "John Doe" }
  auth:
    type: bearer
    token: abc123

settings:                  # keep, do not use in version 1.0
  timeout: 0
  followRedirects: true

docs: |-                   # keep, do not use in version 1.0
  # Create a user
```

### 2.5 Body shapes

| `type` | `data` shape |
|---|---|
| `json`, `text`, `xml` | A string |
| `form-urlencoded` | A list of `{ name, value, disabled? }` |
| `multipart-form` | A list of `{ name, type: text \| file, value, contentType?, disabled? }`. For a file, `value` is a path (or a list of paths). |

### 2.6 Authentication shapes

```yaml
# Basic
auth:
  type: basic
  username: admin
  password: secret

# Bearer
auth:
  type: bearer
  token: abc123

# Key
auth:
  type: apikey
  key: x-api-key
  value: abc123
  placement: header    # header or query

# Not supported in version 1.0, but must load without an error
auth: inherit
```

Note: `auth` is a string (`inherit`) **or** an object. Your Rust type must accept both.

---

## 3. Architecture

### 3.1 Cargo workspace with three crates

```
opencollection-client/
├── Cargo.toml                 # workspace
├── crates/
│   ├── collection/            # data model, read and write .yml files
│   ├── engine/                # build and send one HTTP request
│   └── app/                   # egui desktop application
├── fixtures/                  # sample collections for tests
└── .github/workflows/ci.yml
```

Why three crates:

- Each crate has one job. Reviewers see clean boundaries.
- You can test `collection` and `engine` without the interface.
- `app` depends on the other two. The other two do not depend on `app`.

### 3.2 Data flow

```
 Disk (.yml files)
      │  load_collection(path)
      ▼
 collection::Collection  (tree of Folder and Request)
      │  user selects a request, edits it
      ▼
 app state (selected request, edit buffer)
      │  "Send" button
      ▼
 engine::send(request) on a background thread
      │  result through a channel
      ▼
 engine::Response (status, time, size, headers, cookies, bytes)
      │
      ▼
 Response panel
```

### 3.3 The threading model (important for egui)

egui draws the window again and again (immediate mode). If you send an HTTP request on the interface thread, the window freezes.

Use this simple model. It does not need Tokio or `async`:

1. The "Send" button starts a new thread with `std::thread::spawn`.
2. The thread uses the `reqwest` **blocking** client to send the request.
3. The thread sends the result through a `std::sync::mpsc` channel.
4. The thread calls `ctx.request_repaint()` so that egui draws again.
5. In each frame, the application calls `receiver.try_recv()`. If a result is there, it shows it.

While the request runs, show a spinner and disable the "Send" button.

### 3.4 Crates (libraries)

| Crate | Purpose | Notes |
|---|---|---|
| `eframe`, `egui` | Window and interface | Use the newest version. |
| `egui_extras` | Tables and syntax colors | The built-in highlighter colors JSON. Do not enable `syntect`: it adds a large dependency for no gain here. |
| `serde` | Rust structs from and to data | Use `derive`. |
| `serde-saphyr` | YAML read and write | **Do not use `serde_yaml`.** Its author archived it in March 2024. `serde_yml` is also unmaintained. |
| `serde_json` | Format the JSON response | `to_string_pretty`. Enable `preserve_order` so that formatted JSON keeps the key order of the server. |
| `reqwest` | HTTP client | Features: `blocking`, `multipart`, `rustls-tls`. |
| `cookie` | Read `Set-Cookie` headers | For the cookies tab. |
| `rfd` | Native macOS file dialogs | Open folder, choose a file for multipart, save response. |
| `thiserror` | Error types in `collection` and `engine` | |
| `anyhow` | Error handling in `app` | |
| `walkdir` | Walk the collection folders | Optional. `std::fs::read_dir` is enough. |
| `httpmock` (test only) | Local mock HTTP server | Works without Tokio. |
| `tempfile` (test only) | Temporary folders for save tests | |

Before you start: run `cargo add` for each crate. Check its newest version and its documentation on docs.rs.

---

## 4. Design of each crate

### 4.1 `collection` crate: data model

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestFile {
    pub info: RequestInfo,
    #[serde(default)]
    pub http: HttpDetails,
    // Keep every field that we do not understand (runtime, settings, docs, ...)
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HttpDetails {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub params: Vec<Param>,
    #[serde(default)]
    pub headers: Vec<Header>,
    pub body: Option<BodyField>,
    pub auth: Option<AuthField>,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BodyField {
    Known(Body),                       // json, text, xml, form-urlencoded, multipart-form
    Unsupported(serde_json::Value),    // graphql, file, a list of bodies: kept as it is
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Body {
    Json { data: String },
    Text { data: String },
    Xml  { data: String },
    FormUrlencoded { data: Vec<FormEntry> },
    MultipartForm  { data: Vec<MultipartEntry> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuthField {
    Keyword(String),                   // "inherit"
    Known(Auth),                       // basic, bearer, apikey
    Unsupported(serde_json::Value),    // oauth2, digest, ...: kept as it is
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Auth {
    Basic  { username: Option<String>, password: Option<String> },
    Bearer { token: Option<String> },
    Apikey { key: Option<String>, value: Option<String>, placement: Option<Placement> },
}
```

Why `Unsupported(serde_json::Value)`:

- serde tries the variants of an `untagged` enum from top to bottom. `Unsupported` is last, so it accepts each value that the other variants refuse.
- An unknown body type or authentication type does not stop the load. The file does not go to `errors`.
- The save writes the original value back, so no data is lost (section 4.4).
- Do not use `#[serde(other)]`. It reads the value but drops its fields, and the next save deletes them.

The tree:

```rust
pub enum Item {
    Folder  { path: PathBuf, info: FolderInfo, children: Vec<Item> },
    Request { path: PathBuf, file: RequestFile },
}

pub struct Collection {
    pub root: PathBuf,
    pub root_file: RootFile,
    pub items: Vec<Item>,
}
```

Public functions:

- `load_collection(path) -> Result<Collection, LoadError>`
- `load_request(path) -> Result<RequestFile, LoadError>`
- `save_request(path, &RequestFile) -> Result<(), SaveError>`
- `create_collection(parent, name) -> Result<Collection, ...>`
- `create_folder(parent, name) -> Result<PathBuf, ...>`
- `create_request(folder, name) -> Result<PathBuf, ...>`

Rules for `load_collection`:

- One bad file must not stop the load. Put the error into a list (`Collection.errors`) and show it in the interface.
- Ignore hidden files and folders (names that start with `.`).
- Skip the `environments/` folder. It holds environment files, not requests.
- Skip each name in `extensions.bruno.ignore` of `opencollection.yml` (for example `node_modules`).
- Skip `folder.yml` and `opencollection.yml` when you look for requests. A real repository can have an `opencollection.yml` in a sub-folder.
- If two items have the same `seq`, sort them by name. Real collections have equal `seq` values.

### 4.2 `collection` crate: file names for new items

- Make a "slug" from the name: lowercase letters, numbers, and `-`. Example: "Create User" becomes `create-user.yml`.
- If the file exists, add a number: `create-user-2.yml`.
- New `seq` = the highest `seq` in the folder + 1.

### 4.3 `collection` crate: safe save

Write to a temporary file in the same folder. Then rename it to the real name. If the application crashes during the write, the old file stays correct.

### 4.4 `collection` crate: keep unknown data (round-trip)

This is the most important rule for a tool that edits files that other tools also use:

> If Bruno writes a field that your application does not know, your application must keep that field when it saves.

The `#[serde(flatten)] other` field does this. Add a test for it (see section 6).

Known limit: YAML comments and the order of keys can change after a save. Write this in the README.

### 4.5 `engine` crate

```rust
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub duration: Duration,
    pub size_bytes: usize,
    pub headers: Vec<(String, String)>,
    pub cookies: Vec<CookieRow>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

pub fn send(request: &HttpDetails, base_dir: &Path) -> Result<Response, EngineError>;
```

Steps in `send`:

1. Parse the address. If it has no scheme, add `http://`.
2. Replace path parameters (`type: path`). Example: `/users/:id` with `id = 7` becomes `/users/7`.
3. Add enabled query parameters.
4. Add enabled headers.
5. Add authentication:
   - `basic`: `Authorization: Basic <base64(username:password)>`. Use `reqwest`'s `basic_auth`.
   - `bearer`: `Authorization: Bearer <token>`. Use `bearer_auth`.
   - `apikey` + `header`: add the header `key: value`.
   - `apikey` + `query`: add the query parameter `key=value`.
6. Add the body:
   - `json`: set `Content-Type: application/json` if the user did not set it. Check the JSON before you send. If it is not correct, show the error. Do not send.
   - `text`: `text/plain`. `xml`: `application/xml`.
   - `form-urlencoded`: use `reqwest`'s `form`.
   - `multipart-form`: use `reqwest::blocking::multipart::Form`. A file path that is relative starts at the collection folder (`base_dir`).
7. Start a timer (`Instant::now()`). Send. Read all bytes. Stop the timer.
8. Read the `Set-Cookie` headers with the `cookie` crate.

Errors (`EngineError`): bad address, file not found, connection refused, timeout, TLS error. Each error must have a clear message for the user.

### 4.6 `app` crate: screen layout

```
┌──────────────────────────────────────────────────────────────────┐
│ [Open collection] [New collection]                               │
├───────────────┬──────────────────────────────────────────────────┤
│ COLLECTION    │ [POST ▼] [https://api.example.com/users ] [Send] │
│ ▼ users       │ Params | Headers | Body | Auth          [Save ⌘S]│
│    create-user│ ┌──────────────────────────────────────────────┐ │
│    get-user   │ │ (editor for the selected tab)                │ │
│   health      │ └──────────────────────────────────────────────┘ │
│               │ 200 OK · 142 milliseconds · 3.2 kilobytes        │
│ [+ Folder]    │ Body | Headers | Cookies | Raw   [Save response] │
│ [+ Request]   │ ┌──────────────────────────────────────────────┐ │
│               │ │ { "id": 7, "name": "John Doe" }              │ │
│               │ └──────────────────────────────────────────────┘ │
└───────────────┴──────────────────────────────────────────────────┘
```

egui parts:

- Left: `egui::SidePanel` with `CollapsingHeader` for each folder.
- Center: `egui::CentralPanel`, with a vertical split between the request editor and the response.
- Tables (params, headers, form fields): `egui_extras::TableBuilder` with a check box (enabled), name, value, and a delete button.
- Body editor: `TextEdit::multiline` with a monospace font.
- Status color: green for 2xx, orange for 3xx and 4xx, red for 5xx and errors.

Application state:

```rust
struct App {
    collection: Option<Collection>,
    selected: Option<PathBuf>,
    edit: Option<RequestFile>,     // copy that the user edits
    dirty: bool,                   // unsaved changes
    in_flight: Option<Receiver<Result<Response, EngineError>>>,
    response: Option<Result<Response, EngineError>>,
    response_tab: ResponseTab,
    toasts: Vec<String>,           // short messages
}
```

Behavior:

- Show a dot (•) next to the request name when it has unsaved changes.
- `Command + S` saves. `Command + Enter` sends.
- If the user selects a different request with unsaved changes, ask "Save, Discard, or Cancel".
- Large responses: if the body is larger than 2 megabytes, do not format it. Show the raw view and the "Save response" button.

---

## 5. Schedule

Each row has one target that you can show. Do each target on its own `feature/*` branch (section 7.1). Merge it into `develop` when the target is done.

| No | Target | Learn first (The Rust Programming Language book) |
|---|---|---|
| 1 | Install Rust. Run `git init`. Create `main` and `develop` (section 7.1). Create the workspace and three crates. Open an empty egui window. | Chapters 1 to 3, 7 (packages, crates, modules) |
| 2 | `collection`: structs and `load_request`. Tests with 3 sample request files. Round-trip test and `Unsupported` tests (risks R2 and R7). | Chapters 5, 6 (structs, enums, `match`), 9 (errors) |
| 3 | `collection`: `load_collection` (walk folders, sort by `seq`). Show the tree in the side panel. Compare with a collection that Bruno makes. | Chapter 8 (`Vec`, `String`, `HashMap`) |
| 4 | `engine`: method, address, params, headers, authentication. Background thread and channel. First real request from the window. | Chapter 16 (threads, channels) |
| 5 | `engine`: all five body types. Mock server tests for each body type and each authentication type. | Chapter 11 (tests) |
| 6 | Response panel: status, time, size, formatted JSON with colors, headers, cookies, raw, save to file. | Chapter 4 again (ownership, borrowing) |
| 7 | Edit the request in the interface. Save to disk. Unsaved-changes dot. Round-trip test with real Bruno files. | Chapter 10 (traits, lifetimes) |
| 8 | Create collection, folder, and request. Slug file names. Keyboard shortcuts. | — |
| 9 | Error messages, "not supported" labels, large responses. Continuous integration. Fix all `clippy` warnings. | — |
| 10 | README, screenshots, GIF. Branch `release/1.0.0`, merge into `main` and `develop`, tag `v1.0.0`. | — |

### 5.1 If you are late: cut list (in this order)

1. Keyboard shortcuts.
2. Cookies tab (the headers tab still shows `Set-Cookie`).
3. JSON syntax colors (keep the indentation).
4. Create collection (keep create folder and create request).
5. Multipart file fields (keep multipart text fields).

---

## 6. Tests

### 6.1 `collection` crate

| Test | What it checks |
|---|---|
| `loads_each_body_type` | One fixture for each body type. Each loads into the correct `Body` variant. |
| `loads_each_auth_type` | `basic`, `bearer`, `apikey`, and `inherit` load without an error. |
| `unknown_auth_does_not_fail` | `type: oauth2` loads as `AuthField::Unsupported`. A save writes it back with no change. |
| `unknown_body_does_not_fail` | `type: graphql` and a list of bodies load as `BodyField::Unsupported`. A save writes them back with no change. |
| `round_trip_keeps_unknown_fields` | Load a file with `runtime`, `settings`, `docs`. Save. Load again. The fields are the same. |
| `tree_is_sorted_by_seq` | Requests come in `seq` order. |
| `bad_file_does_not_stop_load` | One broken `.yml` file goes to `errors`. The other files load. |
| `detects_bru_collection` | A folder with `bruno.json` gives the correct error. |
| `slug_and_duplicate_names` | "Create User" gives `create-user.yml`, then `create-user-2.yml`. |

### 6.2 `engine` crate (with `httpmock`)

| Test | What it checks |
|---|---|
| `sends_method_and_headers` | Method and enabled headers arrive. Disabled headers do not. |
| `query_and_path_params` | `/users/:id?limit=10` arrives correctly. |
| `basic_auth` / `bearer_auth` | Correct `Authorization` header. |
| `apikey_header` / `apikey_query` | Key in the header or in the query string. |
| `json_body` | Body and `Content-Type` arrive. |
| `invalid_json_is_not_sent` | Error before the request goes out. |
| `form_urlencoded_body` | Correct encoded body. |
| `multipart_text_and_file` | Both parts arrive. File path is relative to the collection folder. |
| `measures_time_and_size` | `size_bytes` is equal to the body length. |
| `connection_refused_error` | A clear error, not a crash. |

### 6.3 Fixtures

Put sample collections in `fixtures/`. Make at least one with Bruno, so you test real files from the real tool.

---

## 7. Git workflow, continuous integration, and README

### 7.1 Git workflow (git flow)

Branches:

| Branch | Starts from | Merges into | Purpose |
|---|---|---|---|
| `main` | — | — | Released versions only. Each merge gets a version tag. Never commit to it directly. |
| `develop` | `main` | — | The merge branch. All finished work comes here. |
| `feature/<name>` | `develop` | `develop` | One target of the schedule. Example: `feature/collection-model`. |
| `release/<version>` | `develop` | `main` and `develop` | Last fixes, version number, README. Example: `release/1.0.0`. |
| `hotfix/<version>` | `main` | `main` and `develop` | An urgent fix to a released version. Example: `hotfix/1.0.1`. |

Feature branches for the schedule:

| No | Branch |
|---|---|
| 1 | `feature/workspace-setup` |
| 2 | `feature/collection-model` |
| 3 | `feature/collection-tree` |
| 4 | `feature/engine-request` |
| 5 | `feature/engine-body` |
| 6 | `feature/response-panel` |
| 7 | `feature/edit-and-save` |
| 8 | `feature/create-items` |
| 9 | `feature/errors-and-ci` |
| 10 | `release/1.0.0` |

Rules:

- Set up in target 1: `git init -b main`, make the first commit, then `git switch -c develop`.
- Start each feature branch from the newest `develop`.
- Open a pull request into `develop` for each feature branch. Merge it only when CI is green.
- Use `git merge --no-ff`, so that each feature stays visible as one group in the history.
- Delete the feature branch after the merge.
- Put the tag `v1.0.0` on the merge commit in `main`.

Commit messages (Conventional Commits):

- Format: `<type>(<scope>): <summary>`. Use the imperative. Keep the summary at 72 characters or fewer.
- Types: `feat`, `fix`, `test`, `refactor`, `docs`, `ci`, `chore`.
- Scopes: `collection`, `engine`, `app`, `ci`, `docs`.
- Make one commit for each logical change. A test and the code that it tests go in the same commit.
- Examples:
  - `feat(collection): load request files into RequestFile`
  - `test(engine): check bearer auth header with mock server`
  - `fix(collection): keep unknown auth types on save`
  - `ci: run fmt, clippy, and tests on macOS`

### 7.2 `.github/workflows/ci.yml`

Run on each push to `main` and `develop`, and on each pull request, on `macos-latest`:

1. `cargo fmt --all -- --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test --all`

Use the `Swatinem/rust-cache` action to make builds faster. Add the status badge to the README.

### 7.3 README contents

1. Name and one sentence: what it is.
2. GIF (10 to 15 seconds): open a collection, select a request, send, see formatted JSON.
3. Screenshots: request editor, response panel, new request.
4. Features list (from section 1.1).
5. Not supported list (from section 1.2). Honest limits look professional.
6. **Security warning:** "Passwords and tokens are kept as plain text in the `.yml` files. Do not commit real secrets to Git."
7. How to build: `cargo run -p app --release`.
8. Architecture: the diagram from section 3.2 and one sentence for each crate.
9. Compatibility: "Tested with collections from Bruno version X."

Tools for the media: macOS screenshot (`Command + Shift + 5`) and Kap or a similar tool for the GIF.

---

## 8. Risks

| Number | Risk | What to do |
|---|---|---|
| R1 | The OpenCollection specification changes. | Write the specification version that you tested in the README. Keep unknown fields (section 4.4). |
| R2 | A `#[serde(tag = "type")]` enum fails on an unknown `type` value. | `BodyField` and `AuthField` have an `Unsupported(serde_json::Value)` variant (section 4.1). The save writes the original value back. Test it in target 2. |
| R3 | `serde-saphyr` output looks different from Bruno's output (quotes, order). | Accept it for version 1.0. Write it in the README. Bruno must still open the file: test this in target 7. |
| R4 | Rust ownership errors take a lot of time with egui state. | Keep one `App` struct. Clone the request when you send it to the thread. Do not share references between threads. |
| R5 | `{{variables}}` in real collections. | Version 1.0: detect `{{` and show a warning. Closed in version 1.1: Tern replaces variables (section 11.4). |
| R6 | The schedule is large for a new Rust developer. | Use the cut list (section 5.1). A smaller, finished, tested application is better for a portfolio than a large, broken one. |
| R7 | serde has known bugs when `#[serde(flatten)]` and `#[serde(untagged)]` are used together. Number and string values can change type, and error messages are less clear. | Write `round_trip_keeps_unknown_fields` in target 2, before other code depends on the model. If it fails, remove `flatten`: load the file as `serde_json::Value`, take out the known keys, and keep the rest in `other`. |

---

## 9. Definition of done

- [x] A collection that Bruno made opens without errors.
- [x] Each body type and each authentication type sends correctly (mock server tests pass).
- [ ] A request that the application edits and saves still opens in Bruno. Not checked: Bruno is not installed.
- [x] Unknown fields stay in the file after a save.
- [x] The application does not freeze during a request.
- [x] Continuous integration is green.
- [x] README has the GIF, screenshots, limits, and the security warning.
- [x] Each feature came into `develop` through a pull request with green CI.
- [x] `release/1.0.0` is merged into `main` and `develop`.
- [x] Version tag `v1.0.0` exists on `main`.

---

## 10. Ideas for version 2 (do not build now)

Version 1.1 (section 11) does environments, `{{variables}}` and `auth: inherit`. These ideas stay open:

- Secrets in the macOS keychain (`keyring` crate).
- Request history.
- A command-line runner that uses the same `engine` crate.
- Windows and Linux builds.

---

## 11. Version 1.1

Version 1.1 closes the five largest gaps between Tern and Bruno. Do the targets in the order of section 11.3. Finish, test and merge each target before the next target starts.

### 11.1 Scope changes

| Item | Version 1.0 | Version 1.1 |
|---|---|---|
| Environments and `{{variables}}` | Not supported. Sent as plain text. | Supported (target 1). |
| `auth: inherit` | Not supported. No auth is sent. | Supported for Basic, Bearer and API key (target 2). |
| Tabs, rename, delete | One request at a time. No rename or delete. | Tabs. Rename and delete in the tree (target 3). |
| Request `settings` | Kept, not used. | `timeout`, `followRedirects`, `maxRedirects` are used. All four keys can be edited (target 4). |
| Assertions | Kept, not used. | Common operators are checked. A simple runner (target 5). |

These items stay out of scope: scripts, GraphQL, gRPC, WebSocket, OAuth and the other authentication types, `.bru` files, Windows and Linux, a command-line interface, import and export. Tern loads files with these items and keeps them when it saves.

### 11.2 File format additions

Source: `opencollection-dev/opencollection`, `packages/oc-types/src`, and the YAML code of Bruno (`packages/bruno-filestore/src/formats/yml`).

| Data | Where |
|---|---|
| Environment | `<collection>/environments/*.yml`: `name`, `variables`. |
| Variable | `name`, `value`, `disabled`. A secret variable has `secret: true` and no `value`. |
| Variable value | A string, a typed value (`{ type, data }`), or a list of variants (`{ title, selected, value }`). |
| Collection variables and auth | `opencollection.yml`: `request.variables`, `request.auth`. |
| Folder variables and auth | `folder.yml`: `request.variables`, `request.auth`. |
| Request variables | Request file: `runtime.variables`. |
| Assertions | Request file: `runtime.assertions`: `expression`, `operator`, `value`, `disabled`. |
| Settings | Request file: `settings`: `encodeUrl`, `timeout`, `followRedirects`, `maxRedirects`. Each value can also be `inherit`. |

Example environment file:

```yaml
name: local
variables:
  - name: host
    value: http://127.0.0.1:8000
  - secret: true
    name: token
```

Example assertions (operators as Bruno writes them):

```yaml
runtime:
  assertions:
    - expression: res.status
      operator: eq
      value: "200"
    - expression: res.body.user.id
      operator: isDefined
```

### 11.3 Schedule

| No | Branch | Target |
|---|---|---|
| 0 | `feature/plan-1.1` | This section. |
| 1 | `feature/environments` | Environments and variables. |
| 2 | `feature/inherited-auth` | Inherited authentication. |
| 3 | `feature/tabs` | Tabs, rename and delete. |
| 4 | `feature/request-settings` | Request settings. |
| 5 | `feature/assertions-runner` | Assertions and the collection runner. |
| 6 | `release/1.1.0` | README, demo collection, version 1.1.0. Merge into `main` and `develop`. Tag `v1.1.0`. |

### 11.4 Target 1: environments and variables

Design:

- `collection`: new types `Variable`, `Environment`, `RequestDefaults` (the `request` section of the root file and of `folder.yml`) and `Runtime` (the `runtime` section of a request). Each type has an `other` map.
- `collection`: `load_collection` also loads `environments/*.yml`. A bad environment file goes to `errors`.
- `collection`: a folder item keeps its `RequestDefaults`.
- `collection`: `Collection::variables(path, environment, request)` gives the variables of one request. The order of precedence is the order of Bruno, highest first: request, folder (the nearest folder first), environment, collection. Disabled variables and variables with no value are not used.
- `engine`: a pure function `interpolate(http, variables)` replaces `{{name}}` in each string of the request (URL, parameters, headers, body, authentication). A value can contain other variables (at most 5 levels). An unknown name stays as `{{name}}`. `send` calls `interpolate`. The data that Tern saves does not change.
- `engine`: `missing_variables(http, variables)` gives the unknown names.
- `engine`: `send(http, base_dir, options)`. `Options` holds the variables and the timeout.
- `app`: an environment selector in the toolbar. "No environment" is a valid selection.
- `app`: a warning names the missing variables. A secret variable without a value is missing.

Cut: edit environment variables in the application. Tern has no safe place for secret values. Edit the environment files in Bruno or in a text editor.

Tests:

| Test | What it checks |
|---|---|
| `environment_round_trip` | An environment file loads and saves with no lost data. |
| `defaults_round_trip` | `request` in `folder.yml` and `opencollection.yml` keeps unknown fields. |
| `loads_environments` | The sample collection has the `local` environment. A bad file goes to `errors`. |
| `variable_precedence` | Request over folder over environment over collection. |
| `disabled_and_secret_variables` | They are not used. |
| `typed_and_variant_values` | A typed value gives `data`. A variant list gives the selected variant. |
| `interpolates_every_field` | URL, parameters, headers, each body type, each auth type. |
| `nested_variables` | `{{a}}` with the value `{{b}}`. A loop stops. |
| `missing_variable_stays` | `{{x}}` is sent as `{{x}}` and is in the missing list. |
| App tests | The selector lists the environments. The warning names the missing variables. A send uses the selected environment. |

### 11.5 Target 2: inherited authentication

Design:

- `collection`: `Collection::auth(path, request_auth)` gives the authentication and its source. For `inherit`, look at the folders above the request, the nearest first. Skip a folder with no auth or with `inherit`. The first other folder gives the auth. If there is none, use the collection auth. This is the rule of Bruno (`resolveInheritedAuth`).
- `app`: before a send, put the resolved auth into the request copy. Then target 1 replaces the variables in it.
- `app`: if the inherited type is not Basic, Bearer or API key, show a clear message and do not send.
- `app`: the Auth tab shows the source, for example "Inherited from folder Auth".

Tests: inherit from the nearest folder, skip folders, use the collection, no auth anywhere, unsupported inherited type, variables in inherited auth (mock server), the label in the Auth tab.

### 11.6 Target 3: tabs and tree actions

Design:

- `app`: a list of tabs. Each tab has its path, its edit copy, its editor tab, its response and its request in progress.
- `app`: a click in the tree opens the request in a tab, or shows the tab that is open. The "save, discard or cancel" dialog shows when the user closes a tab with unsaved changes.
- `collection`: `rename_item(path, name)` and `delete_item(path)`. Rename writes `info.name` and moves the file or the folder to the slug of the new name. A folder without `folder.yml` gets one.
- `app`: each tree item has a menu (secondary click) with "Rename" and "Delete". Delete asks for confirmation first.
- `app`: after a rename, the open tabs get the new path and name. After a delete, the tabs of the deleted items close.

Tests: open, switch and close tabs; close with each dialog choice; rename and delete of a request and of a folder in `collection` and in the app; tabs follow a rename and a delete; the round trip of a renamed file.

### 11.7 Target 4: request settings

Design:

- `collection`: a `Settings` type with `encodeUrl`, `timeout`, `followRedirects`, `maxRedirects` and an `other` map. A value can be a number or a boolean, or `inherit`. Tern keeps a value that it does not understand.
- `engine`: `Options` gets `follow_redirects` and `max_redirects`. The defaults are those of Bruno: follow, at most 5 redirects. `timeout` 0 or `inherit` gives the default of 30 seconds.
- `app`: a "Settings" tab in the request editor.
- `encodeUrl` is edited and kept, but not used: the URL parser of `reqwest` always encodes.

Tests: settings round trip, timeout from settings (mock server with a delay), no redirect, maximum redirects, the Settings tab.

### 11.8 Target 5: assertions and runner

Design:

- `collection`: an `Assertion` type in `Runtime`, with an `other` map.
- `engine`: `check(assertions, response, variables)` gives one result for each enabled assertion: passed, failed or not supported, with the real value.
- Left side: `res.status`, `res.body`, `res.body.<path>` (keys and `[index]`), `res.headers.<name>`.
- Operators: `eq`, `neq`, `contains`, `gt`, `gte`, `lt`, `lte`, `isDefined`. Other operators give "not supported".
- Right side: JSON when it parses (`200`, `true`, `"text"`), else a string. Variables are replaced first.
- `app`: a "Tests" tab in the response panel.
- `app`: a runner window. It runs the saved requests of a folder or of the collection in `seq` order on a background thread. A table shows name, status, time and assertion results. "Stop" ends the run after the current request.

Tests: each operator, each left side, a missing path, a disabled assertion, the Tests tab, a run of a folder (mock server), stop.

### 11.9 Definition of done (version 1.1)

- [x] All checks pass. All code except `main` and the native file dialogs has 100% coverage.
- [x] A Bruno collection with environments and inherited authentication opens, sends correctly and saves back with no lost data. Fixtures: `fixtures/collections/kumo` (a real collection from GitHub, MIT license) and `fixtures/collections/bruno-env` (written in the format of the Bruno YAML code, for the edge cases).
- [x] The README "Features" and "Not supported" lists are correct for version 1.1.
- [x] The demo collection uses an environment and variables.
- [x] `release/1.1.0` is merged into `main` and `develop`. Tag `v1.1.0` is on `main`.

Open items after version 1.1:

- Edit environments and secret values in Tern (cut from target 1).
- Check that Bruno opens files that Tern saves.

### 11.10 After version 1.1

- [x] The top bar shows the Tern logo (`crates/app/assets/icon.png`) at the left of the toolbar, on a light tile, so the black outline shows in dark mode. It has the alt text "Tern logo".
- [x] The README has a GIF of the main flow (section 7.3, item 2): select a request, select an environment, send, see formatted JSON.
- [x] The response panel keeps its default size while the first request is in flight. Before, it shrank to the spinner height.
- The GIF and the screenshot are rendered with the egui wgpu renderer through a temporary egui_kittest test, not with a screen capture. The `origin` IP address in the httpbin response is replaced with 203.0.113.7.
