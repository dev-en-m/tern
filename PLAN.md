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
   - `json`: set `Content-Type: application/json` if the user did not set it. Remove `//` and `/* */` comments, as Bruno does (version 1.4.0). Check the JSON before you send. If it is not correct, show the error. Do not send.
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

After version 1.9, the README is a short introduction. The full features list, the full "Not supported" list, the command line options, the architecture and the known limits are in `docs/reference.md`. Each release updates that file.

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
- [ ] README has the GIF, screenshots, limits, and the security warning. The GIF is missing.
- [x] Each feature came into `develop` through a pull request with green CI.
- [x] `release/1.0.0` is merged into `main` and `develop`.
- [x] Version tag `v1.0.0` exists on `main`.

---

## 10. Ideas for version 2 (do not build now)

Version 1.1 (section 11) does environments, `{{variables}}` and `auth: inherit`. Version 1.2 (section 12) does secrets in the macOS keychain, scripts and OAuth 2. These ideas stay open:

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

- [x] The top bar shows the Tern logo (`crates/app/assets/icon.png`) at the left of the toolbar, on a light tile. It has the alt text "Tern logo".
- [x] The README has a GIF of the main flow (section 7.3, item 2): select a request, select an environment, send, see formatted JSON.

---

## 12. Version 1.2

Version 1.1 made Tern useful for collections without secrets or scripts. Version 1.2 makes Tern useful for typical real collections: a request gets a token with a secret or a script, keeps the token in a variable, and the next requests use it.

### 12.1 Scope changes

| Item | Version 1.1 | Version 1.2 |
|---|---|---|
| Secret variables | Shown as missing. | The value is in the macOS keychain (target 1). |
| Environment editing | Not supported. | An environment editor (target 1). |
| `{{process.env.NAME}}` | Missing. | Read from `.env` in the collection folder (target 2). |
| Dynamic variables (`{{$guid}}`) | Missing. | The variables that need no data set (target 2). |
| Runtime variables | Not supported. | Kept in memory for each open collection. Highest precedence (target 2). |
| Scripts | Kept, not run. | `before-request` and `after-response` scripts run at the collection, folder and request levels (target 3). |
| OAuth 2 | Kept, not sent. | Client credentials and password flows (target 4). |
| Folder and collection settings | Not used. | Used when a request setting is missing or `inherit`. `encodeUrl` is used (target 5). |

These items stay out of scope: GraphQL, gRPC, WebSocket, a command-line interface, Windows and Linux, import and export, test scripts (`type: tests`) and Chai tests, `runtime.actions`, Digest, NTLM, Amazon Web Services Signature 4, WSSE, OAuth 1, `.bru` collections, global environments, external secret providers and environment `extends`. Tern loads files with these items and keeps them when it saves.

### 12.2 File format additions

Sources: `opencollection-dev/opencollection`, `packages/oc-types/src` (files `common/variables.ts`, `common/scripts.ts`, `common/auth-oauth2.ts`, `common/request-defaults.ts`, `requests/http.ts`, `config/environments.ts`), and docs.usebruno.com (variables, secrets management, script flow, JavaScript reference).

| Data | Where |
|---|---|
| Secret variable | Environment file: `secret: true`, `name`, optional `disabled`. No `value` key. |
| Process environment | `<collection>/.env`. `KEY=value`, `#` comments, double quotes for values with `#` or new lines. Use `{{process.env.KEY}}`. |
| Dynamic variable | `{{$guid}}`, `{{$timestamp}}` (seconds) and others (section 12.5). |
| Request scripts | Request file: `runtime.scripts`: a list of `{ type, code }`. |
| Folder and collection scripts | `folder.yml` and `opencollection.yml`: `request.scripts`. |
| Script type | `before-request`, `after-response`. Tern keeps `tests` and `hooks`, and does not run them. |
| Script flow | `opencollection.yml`: `extensions.bruno.scripts.flow`: `sandwich` (default) or `sequential`. |
| Actions | Request file: `runtime.actions`. Kept, not run. |
| OAuth 2 | `auth: { type: oauth2, flow, accessTokenUrl, refreshTokenUrl, credentials, resourceOwner, scope, tokenConfig, settings }`. |
| OAuth 2 flows | `client_credentials`, `resource_owner_password_credentials` (Bruno calls it "password"), `authorization_code`, `implicit`. |
| OAuth 2 credentials | `credentials: { clientId, clientSecret, placement }`. `placement` is `basic_auth_header` or `body`. |
| OAuth 2 resource owner | `resourceOwner: { username, password }`. |
| OAuth 2 token | `tokenConfig: { placement: { header: <prefix> } }` or `{ query: <parameter name> }`. |
| OAuth 2 settings | `settings: { autoFetchToken, autoRefreshToken }`. |
| Folder and collection settings | `folder.yml` and `opencollection.yml`: `request.settings.http`: the same keys as the request `settings`. |

Example login request with a script:

```yaml
info:
  name: Login
  type: http
http:
  method: POST
  url: "{{baseUrl}}/login"
  body:
    type: json
    data: '{ "password": "{{password}}" }'
runtime:
  scripts:
    - type: after-response
      code: bru.setVar("token", res.getBody().token);
```

Example OAuth 2 authentication:

```yaml
auth:
  type: oauth2
  flow: client_credentials
  accessTokenUrl: "{{baseUrl}}/oauth/token"
  credentials:
    clientId: tern
    clientSecret: "{{clientSecret}}"
    placement: basic_auth_header
  tokenConfig:
    placement:
      header: Bearer
  settings:
    autoFetchToken: true
    autoRefreshToken: true
```

### 12.3 Schedule

| No | Branch | Target | Status |
|---|---|---|---|
| 0 | `feature/plan-1.2` | This section. `PLAN.md` is restored (it was removed in pull request #33). | Done |
| 1 | `feature/secrets` | Secret values and environment editing. | Done |
| 2 | `feature/variable-types` | Process environment, dynamic and runtime variables. | Done |
| 3 | `feature/scripts` | Scripts. | Done |
| 4 | `feature/oauth2` | OAuth 2. | Done. PKCE and the implicit flow are cut. |
| 5 | `feature/inherited-settings` | Folder and collection settings. | Done |
| 6 | `release/1.2.0` | README, demo collection, version 1.2.0. Merge into `main` and `develop`. Tag `v1.2.0`. | Done |

Cut list, in this order: the authorization code flow with PKCE, target 5, dynamic variables that need data sets, the runtime variables panel (keep the variables).

### 12.4 Target 1: secret values and environment editing

Design:

- `collection`: a trait `SecretStore` with `get`, `set` and `delete`. A `MemoryStore` for tests. The key of a secret is the collection folder (the full path), the environment name and the variable name.
- `app`: a `Keychain` type that uses the `keyring` crate (the macOS keychain). Service name: `Tern`. Account: `<collection folder>|<environment>|<variable>`. Only `main` creates it. The tests use `MemoryStore`.
- `collection`: `Variable` gets a `secret` field. `Environment` gets the path of its file (not saved in the file).
- `collection`: `save_environment(path, environment)` uses the same safe save as `save_request`. A secret variable is saved with no `value`, always.
- `collection`: `Collection::variables` gets the secret values from the `SecretStore`.
- `app`: an environment editor window. It opens from an "Edit environment" button next to the environment selector. Each row: enabled, name, value, secret, remove. "Add variable". A secret value shows as dots, with a "Show" button. "Save" writes the file and the keychain. Rename the environment is out of scope: the file name stays.
- `app`: when a variable becomes secret, its value goes to the keychain and leaves the file. When a secret becomes a normal variable, its value goes back into the file and leaves the keychain.
- `app`: the missing-variables warning names a secret with no value, and has an "Edit environment" button.

Tests:

| Test | What it checks |
|---|---|
| `secret_variable_round_trip` | `secret: true` with no value loads and saves with no lost data. |
| `memory_store_set_get_delete` | The test store works. |
| `secret_values_come_from_store` | `Collection::variables` uses the store for a secret variable. |
| `save_environment_never_writes_secret_values` | A secret with a value in memory is saved with no `value` key. |
| `save_environment_keeps_unknown_fields` | Round trip of an edited environment. |
| App tests | The editor adds, removes, renames, turns off and changes variables. A secret shows dots, and "Show" shows the value. Save writes the file and the store. Marking a variable secret moves the value to the store. The warning has an "Edit environment" button. |

### 12.5 Target 2: more variable types

Design:

- `collection`: `load_collection` reads `<collection>/.env` with the `dotenvy` parser into `Collection::process_env`. Bruno reads only the `.env` file at the root of the collection folder. Tern does the same. Tern never writes `.env` values to a file.
- `engine`: `{{process.env.NAME}}` and `{{process.env['NAME']}}` use the process environment. These variables are not in the precedence list.
- `engine`: dynamic variables. A new value for each use. Supported: `$guid`, `$randomUUID`, `$timestamp` (seconds), `$isoTimestamp`, `$randomInt` (0 to 1000), `$randomBoolean`, `$randomAlphaNumeric`, `$randomNanoId`, `$randomHexColor`, `$randomIP`, `$randomIPV4`, `$randomIPV6`, `$randomMACAddress`, `$randomSemver`, `$randomLatitude`, `$randomLongitude`, `$randomPassword`, `$randomBankAccount`, `$randomPrice`. The other Bruno dynamic variables need the faker.js data sets. They are not supported, and the missing-variables warning names them.
- `engine`: `interpolate` and `missing_variables` take a `Resolver` with the variables, the process environment and the dynamic variables.
- `app`: runtime variables. A map for each open collection, in memory only. They are first in the order of precedence, as in Bruno: runtime, request, folder, environment, collection.
- `app`: a "Runtime variables" panel lists the runtime variables, with a "Clear" button.

Tests:

| Test | What it checks |
|---|---|
| `loads_dot_env` | Quotes, comments and `export` lines. No `.env` file is not an error. |
| `process_env_variables` | Both notations. A missing name is in the missing list. |
| `dynamic_variables_have_the_right_format` | Each supported name. Two uses give two values. |
| `unsupported_dynamic_variable_is_missing` | `{{$randomFirstName}}` stays and is in the missing list. |
| `runtime_variables_come_first` | Runtime over request over folder over environment over collection. |
| App tests | The panel lists runtime variables. "Clear" removes them. |

### 12.6 Target 3: scripts

Design:

- JavaScript engine: decision in section 12.10.
- A new crate `crates/script`. It depends on `collection` and the JavaScript engine. It knows nothing about HTTP.
- `script::run(code, context) -> Result<(), ScriptError>`. The context has the request (method, URL, headers, body), the response (after the request), the runtime variables, the environment variables, the process environment and the console lines. The script changes the context. The caller uses the changes.
- Interface (a subset of Bruno):
  - `bru.getVar`, `bru.setVar`, `bru.getEnvVar`, `bru.setEnvVar`, `bru.getProcessEnv`.
  - `req.getUrl`, `req.setUrl`, `req.getMethod`, `req.setMethod`, `req.getHeader`, `req.setHeader`, `req.getBody`, `req.setBody`. Header names are not case-sensitive. `req.getBody` parses a JSON body. `req.setBody` with an object writes JSON.
  - `res.getStatus`, `res.getHeader`, `res.getHeaders`, `res.getBody`, `res.getResponseTime`, and the properties `res.status`, `res.headers`, `res.body`, `res.responseTime`. `res.getBody` parses a JSON body. Header names are lowercase.
  - `console.log`, `console.warn`, `console.error`.
- Isolation: no file system, no network, no timers, no modules. Each script has a time limit of 5 seconds (the interrupt handler of the engine). A script cannot crash Tern.
- Order of execution, from the Bruno documentation (script flow):
  - `before-request`: collection, then each folder from the outside in, then the request.
  - `after-response`, flow `sandwich` (the default): request, then each folder from the inside out, then the collection.
  - `after-response`, flow `sequential`: collection, then each folder from the outside in, then the request.
- The pipeline of a send: (1) resolve the variables, (2) run the `before-request` scripts on the request before interpolation, (3) interpolate with the variables, which now include the runtime variables that the scripts set, (4) send, (5) run the `after-response` scripts.
- A script error has the level (collection, folder name, or request), the script type, the line and the message. An error in a `before-request` script stops the send. The response panel shows the error.
- `bru.setEnvVar` decision: as in Bruno 4, the value is saved in the environment file of the selected environment. If the variable is secret, the value goes to the keychain, not to the file. A new variable is added as a normal variable. With no selected environment, `bru.setEnvVar` is an error.
- The response gets a "Console" tab with the console lines of all scripts of the send, with the level of each line.
- The runner runs the scripts. Runtime variables stay set between the requests of one run, so request chaining works.
- `tests` and `hooks` scripts and `runtime.actions` are kept in the file and not run.
- Fixture: `fixtures/collections/chain`. A login request sets `token` with a script. The next request uses `{{token}}`. The collection also has a secret variable and an OAuth 2 request (target 4).

Tests:

| Test | What it checks |
|---|---|
| `scripts_round_trip` | Scripts at all levels and the `flow` setting keep all data. |
| `bru_variables` | `getVar`, `setVar`, `getEnvVar`, `setEnvVar`, `getProcessEnv`. |
| `req_interface` | Each `req` function, also for a JSON body. |
| `res_interface` | Each `res` function and property, also for a JSON body. |
| `console_lines` | The three levels and the order. |
| `script_error_has_line` | A thrown error and a syntax error give the line and the message. |
| `endless_script_stops` | `while (true) {}` stops after the time limit. |
| `no_file_or_network_access` | `require`, `fetch` and `import` are not defined. |
| `sandwich_and_sequential_order` | The order of the levels for both flows. |
| `before_request_error_stops_send` | The mock server gets no request. |
| `set_env_var_saves_file_and_keychain` | A normal variable goes to the file. A secret goes to the store. |
| `chain_fixture` | Login, then the next request sends the token (window and runner, mock server). |

### 12.7 Target 4: OAuth 2

Design:

- `collection`: `Auth::Oauth2` with the keys of section 12.2. Each part has an `other` map.
- `engine`: `oauth2::fetch_token(auth, variables) -> Token`. A form `POST` to `accessTokenUrl` with `grant_type` `client_credentials` or `password`, and `scope`. The client credentials go in a Basic authentication header (`basic_auth_header`, the default) or in the body (`body`). A token has the access token, the refresh token and the time when it expires.
- `engine`: `oauth2::refresh_token(auth, token, variables)`. `grant_type=refresh_token`, to `refreshTokenUrl`, or to `accessTokenUrl` when it is empty.
- `engine`: the token goes in the header `Authorization: <prefix> <token>` (prefix `Bearer` if not set), or in the query parameter that `tokenConfig.placement.query` names.
- `app`: tokens are in memory for each collection. The key is the token address, the client identifier, the flow and the user name, after interpolation.
- `app`: before a send, if `autoFetchToken` is not false and there is no token, Tern gets a token. If the token has expired and `autoRefreshToken` is not false, Tern uses the refresh token, or gets a new token when there is no refresh token.
- `app`: the Auth tab shows the OAuth 2 fields and the token state: "No token", "Valid until <time>" or "Expired". Buttons: "Get token", "Clear token".
- OAuth 2 works with `auth: inherit` and with `{{variables}}` in all fields.
- The authorization code flow with PKCE and the implicit flow: first in the cut list. If they are cut, the Auth tab says "This OAuth 2 flow is not supported".

Tests:

| Test | What it checks |
|---|---|
| `oauth2_round_trip` | All flows and keys keep all data. |
| `client_credentials_token` | Basic header and body placement. Scope. Mock server. |
| `password_token` | User name and password in the form. |
| `token_placement` | Header with prefix, query parameter. |
| `refresh_token` | An expired token is refreshed. |
| `token_error` | A 401 from the token address shows the error, and Tern does not send the request. |
| App tests | Auto fetch before a send, inherited OAuth 2, the token state, "Get token" and "Clear token". |

### 12.8 Target 5: folder and collection settings

Design:

- `collection`: `RequestDefaults` gets `settings` (the `http` part of `request.settings`).
- `collection`: `Collection::settings(path, request_settings)` gives each setting and its source, with the same lookup as `Collection::auth`: the request, then the nearest folder, then the collection. A missing value and `inherit` go to the next level.
- `app`: the Settings tab shows the source of each value that the request does not set, for example "Inherited from folder Users".
- `engine`: `encodeUrl`. When it is true, the query parameter names and values are percent-encoded as a component (so `&`, `=` and `+` in a value stay part of the value). When it is false or missing, Tern sends the address as it is written. The address must still be a valid URL.

Tests:

| Test | What it checks |
|---|---|
| `settings_defaults_round_trip` | `request.settings` keeps all data. |
| `inherited_settings` | Request, folder, collection, `inherit`, and missing values. |
| `encode_url` | True and false give the expected address on the mock server. |
| App tests | The Settings tab shows the source. |

### 12.9 Definition of done (version 1.2)

- [x] This section has a status for each item.
- [x] All checks pass. All code except `main`, the native file dialogs and the keychain calls has 100% coverage.
- [x] The kumo collection still loads, sends and saves back with no change.
- [x] The `chain` fixture (a secret, a login script, request chaining and OAuth 2 client credentials) works in the window and in the runner, with a mock server.
- [x] The demo collection has at least one script and one secret.
- [x] The README "Features", "Not supported" and "Security" sections are correct for version 1.2.
- [x] `release/1.2.0` is merged into `main` and `develop`. Tag `v1.2.0` is on `main`.

### 12.10 Decisions

| Decision | Reason |
|---|---|
| Restore `PLAN.md` | Pull request #33 removed it. The version 1.2 handoff asks for section 12 in `PLAN.md`. |
| JavaScript engine: `rquickjs` 0.15 (QuickJS) | Measured on this Mac, a small program that runs a JSON loop 1,000 times. `rquickjs`: release build 9 s, binary 1.6 MB, run 0.19 s. `boa_engine` 0.22: release build 35 s, binary 12.9 MB, run 2.77 s. QuickJS has an interrupt handler for the time limit, and no file system or network functions unless the program adds them. It is a C library, but `cc` builds it with no other tools. |
| `bru.setEnvVar` saves to the environment file, secrets to the keychain | Bruno 4 saves all environment writes to disk. Tern must never write a secret value into a file. |
| Scripts run before interpolation | A `before-request` script can set a variable that the same request uses. `req.getUrl` gives the address with `{{variables}}`, as the Bruno documentation says. |
| Only the root `.env` file | The Bruno documentation names only the `.env` file at the root of the collection folder. |
| No faker.js data sets | They are large. The dynamic variables without data sets cover IDs, times and numbers. |
| OAuth 2 tokens only in memory | A token is a secret. Tern gets a new token after a restart. |
| OAuth 2 tokens in one store in `engine` | The window and the runner use the same tokens with no extra code. The limit: two open collections with the same token address, client identifier, flow and user name share a token. Give each collection its own store if Tern opens more than one window. |
| OAuth 2 flows that are not supported load as unsupported auth | The `flow` enum has only `client_credentials` and `resource_owner_password_credentials`. Other flows fail to parse as known auth, so Tern keeps them unchanged and does not send them. The Auth tab shows the message for an auth type that is not supported. |
| Token state labels: "Token: none", "Token: valid", "Token: expired" | The labels are short. The expiry time is not shown. |
| A failed refresh shows the error | Tern does not get a new token after a failed refresh. Select "Clear token", then "Get token". |
| `encodeUrl` false or missing sends the query as it is written | Version 1.1 always form-encoded the query parameters. Now `encodeUrl: true` percent-encodes each name and value, and other values keep `&`, `=` and `+` as they are. The URL parser still encodes spaces and other characters that are not valid in a URL. |
| Folder settings are boxed in `RequestDefaults` | Clippy found that the folder variant of the tree item became too large. |

## 13. Version 1.3

Goal: a Bruno collection with tests runs in Tern, in the window and in a terminal.

### 13.1 Scope

| Item | Version 1.2 | Version 1.3 |
|---|---|---|
| Assertions | 8 operators on status, body and headers. | All Bruno operators, and `res.responseTime` (target 1). |
| Test scripts | Kept, not run. | `test()` and Chai `expect()` (target 1). |
| Command line | None. | `tern run` with JUnit and JSON reports (target 2). |
| cURL | None. | Import a command, and "Copy as cURL" (target 3). |
| Proxy and certificates | Kept, not used. | Collection proxy, client certificates, custom CA certificate (target 4). |
| OAuth 2 authorization code | Kept, not sent. | With PKCE, in the system browser (target 5). |

These items stay out of scope: GraphQL, gRPC, WebSocket, Digest, NTLM, AWS Signature 4, WSSE, OAuth 1, the OAuth 2 implicit flow, `require`, `bru.runRequest`, `bru.sendRequest`, the cookie API, Postman, Insomnia and OpenAPI import, global environments, data files, parallel runs, mock servers, Git tools and `.bru` collections. Tern keeps these items in the file when it saves.

### 13.2 File formats

| Item | Format |
|---|---|
| Test script | `{ type: tests, code }` in `runtime.scripts` of a request, and in `request.scripts` of a folder or the collection. |
| Proxy | `config.proxy: { disabled, inherit, config }`. `inherit` is a boolean: use the system proxy. |
| Proxy connection | `config.proxy.config: { protocol, hostname, port, auth: { disabled, username, password }, bypassProxy }`. |
| PEM certificate | `config.clientCertificates[]: { domain, type: pem, certificateFilePath, privateKeyFilePath, passphrase, disabled }`. |
| PKCS 12 certificate | `config.clientCertificates[]: { domain, type: pkcs12, pkcs12FilePath, passphrase, disabled }`. |
| OAuth 2 authorization code | `flow: authorization_code`, with `authorizationUrl`, `callbackUrl`, `state`, `pkce: { disabled, method }`, and the keys of section 12.2. `method` is `S256` or `plain`. |

Environments can also have `clientCertificates`. Version 1.3 keeps that key and does not use it.

### 13.3 Schedule

| No | Branch | Target | Status |
|---|---|---|---|
| 0 | `feature/plan-1.3` | This section. | Done |
| 1 | `feature/tests` | Assertion operators and test scripts. | Done |
| 2 | `feature/cli` | The `runner` and `cli` crates. | Done |
| 3 | `feature/curl` | cURL import and copy. | Done |
| 4 | `feature/network` | Proxy and certificates. | Done |
| 5 | `feature/oauth2-code` | Authorization code with PKCE. | Done |
| 6 | `release/1.3.0` | README with new images, demo, version 1.3.0, tag `v1.3.0`. | Done |

Finish, test and merge each target before the next one starts.

Cut list, in this order: target 5, PKCS 12 certificates, the JSON report, "Copy as cURL".

### 13.4 Target 1: assertions and test scripts

Design:

- `script`: `check(assertions, context)` runs each left side as JavaScript in the sandbox and compares with Chai, as Bruno does. This replaces the comparison code in `engine`.
- An unknown operator gives "Not supported". A left side that reads a property of `undefined` gives `undefined`. Any other error fails the assertion.
- `collection`: `ScriptPlan` gets `tests`. Sandwich order: request, folders from the inside out, collection. Sequential order: collection, folders, request.
- `script`: `test(name, fn)`, `expect` and `assert` work in all scripts. A failed test does not stop the next test. An error outside `test()` is a script error.
- `script`: all scripts can use `await`. The engine runs the pending jobs before it reads the results, inside the time limit.
- `script`: Chai 4.5.0 is one file in `crates/script/vendor`. Tern loads it only when a script first uses `expect` or `assert`.
- Order after the response, as in Bruno: after-response scripts, assertions, test scripts. An error in one step does not stop the next step.
- `app`: the Tests tab and the runner show assertions and tests in one list.

Tests:

| Test | What it checks |
|---|---|
| `every_operator_passes`, `every_operator_fails` | Each operator, and values of the wrong type. |
| `test_script_order` | Sandwich and sequential order, with a folder in a folder. |
| `test_results` | Pass, fail with the Chai message, `async`, and an error outside `test()`. |
| `endless_async_test_stops` | The time limit also stops pending jobs. |
| App tests | The Tests tab and the runner count show both kinds. |

### 13.5 Target 2: command-line runner

Design:

- New crate `runner`: move `pipeline.rs` and the job code of `runner.rs` out of `app`. The result has the engine response, not the `ResponseView` of the window. `app` and `cli` use this crate.
- `unsupported_kind` (in `app.rs`) and `auth_name` (in `editor.rs`) move too, because the job code uses them. The results table stays in `app`.
- Do the move in its own commit, with no change in behavior.
- New crate `cli`, with the program `tern`: `tern run <collection> [folder or request]`.

| Flag | Meaning |
|---|---|
| `--env <name>` | The environment. An unknown name is an error. |
| `--env-var <NAME=value>` | Replaces one environment variable. Can be used more than once. |
| `--bail` | Stops after the first failure. |
| `--delay <ms>` | Waits between requests. |
| `--reporter-junit <file>` | Writes a JUnit report. |
| `--reporter-json <file>` | Writes a JSON report. |

- The flag names are those of `bru run`. A folder run always includes its subfolders, so there is no `-r` flag.
- Exit codes: 0 when all pass. 1 when a request, script, assertion or test fails. 2 when the arguments or the collection are not valid.
- JUnit: one `testsuite` for each request, and one `testcase` for each assertion and test. `classname` is the path in the collection, for example `Users/Get user`.
- Secrets come from the keychain on macOS, or from `--env-var` or `.env`.
- `bru.setEnvVar` changes the value for the run only. The command does not write into the collection.
- Reports and output never show the value of a secret variable. Tern replaces it with `***`.

Tests:

| Test | What it checks |
|---|---|
| `exit_codes` | 0, 1 and 2, with the built program and a mock server. |
| `junit_report` | The file is valid XML, with special characters in names and messages. |
| `chain_runs_in_the_terminal` | The `chain` fixture passes with `--env-var password=pw`. |
| `run_does_not_write` | The collection files are the same after the run. |
| `secrets_are_masked` | The value is not in the output or the reports. |

### 13.6 Target 3: cURL

Design:

- New module in `collection`: `from_curl(text) -> (HttpDetails, Vec<String>)`. The list has the flags that Tern ignored. Tern never runs the text as a command.
- Supported: `-X`, `-H`, `-d`, `--data-raw`, `--data-binary`, `--data-urlencode`, `-F`, `-u`, `-G`, `-b`, `--url`, `-L`, single and double quotes, `$'...'`, and lines that end with `\`.
- A JSON content type gives a JSON body. `-u` gives Basic auth.
- `app`: "Import cURL" in the menu of a folder asks for the text and the name. It shows the ignored flags. The "New request" dialog has the same button, because a collection can have no folders. The toolbar has no space for it.
- `app`: "Copy as cURL" next to Send. It uses the resolved values, but a secret variable stays as `{{name}}`, and Tern says so. A variable with no value and the OAuth 2 token (`{{access_token}}`) also stay. Scripts do not run.
- The copy is in `engine`, because it uses the URL and auth code of the send.

Tests:

| Test | What it checks |
|---|---|
| `curl_import` | Each flag, each quote style, more than one line, and a text that is not a cURL command. |
| `curl_round_trip` | Send, copy then import then send, and copy then run with the real `curl`, give the same request to the server, for each body type. |
| `curl_quotes` | A value with `'`, `$` and a line break stays one argument. |
| `curl_copy_keeps_secrets_out` | The copied text has `{{password}}`, not the value. |

### 13.7 Target 4: proxy and certificates

Design:

- `engine`: one function makes the HTTP client. Requests and OAuth 2 token requests both use it.
- Proxy: `disabled: true` uses no proxy. `inherit: true`, or no proxy key, uses the system proxy. Otherwise Tern uses `config.proxy.config`, with `bypassProxy`.
- Client certificate: the first enabled entry with a `domain` that matches the host. Relative paths start at the collection folder.
- `bypassProxy` uses the rules of Bruno: an exact host, or a leading `.` or `*` for all subdomains, with an optional port. The rules apply to each redirect also.
- A client certificate applies to `https` only. PKCS 12 files and encrypted keys give an error message.
- "Copy as cURL" does not include the proxy and the certificates.
- `{{variables}}` work in the proxy and certificate values, so a password can be a secret variable.
- Custom CA certificate and "Verify TLS certificates": in a new Preferences window, and as `--cacert` and `--insecure` in `tern run`. Tern saves the preferences in `~/Library/Application Support/Tern`, never in the collection.
- The window shows a warning while certificate checks are off.

Tests:

| Test | What it checks |
|---|---|
| `proxy_round_trip` | All keys and unknown keys stay in the file. |
| `proxy_is_used` | Direct, proxy with a password, and `bypassProxy`, with a mock server as the proxy. |
| `token_request_uses_the_proxy` | OAuth 2 uses the same client. |
| `client_certificate` | A local TLS server accepts the certificate and rejects a request without it. |
| `ca_certificate` | A server with a private CA fails without the CA certificate and works with it. |

### 13.8 Target 5: OAuth 2 authorization code

Design:

- "Get token" opens `authorizationUrl` in the system browser and waits on a local address for the callback. It stops after 3 minutes, or with "Cancel".
- `callbackUrl` must be an `http` address on `localhost` or `127.0.0.1` with a port. Tern listens on the loopback address only.
- `https://oauth.usebruno.com/callback` sends the user to the Bruno application, so Tern cannot use it. Tern shows a message that says which address to use.
- PKCE is on with `S256`, unless the file says something else. `state` comes from the file, or is random. Tern rejects a callback with the wrong `state`.
- `state` and the PKCE verifier come from the random generator of the operating system, not from `fastrand`.
- Tern opens only an `http` or `https` authorization URL, because a collection can contain any text.
- A client with no secret sends its `client_id` in the body (RFC 6749, section 4.1.3). The token request of this flow has no `scope`.
- Only "Get token" opens a browser. A send, the runner and `tern run` use the token in memory or its refresh token. With no token, they give an error.

Tests:

| Test | What it checks |
|---|---|
| `authorization_url` | All parameters, encoded. |
| `pkce_challenge` | The example of RFC 7636, appendix B. |
| `callback` | Success, wrong `state`, an `error` parameter, a timeout, and a port in use. |
| `send_does_not_open_a_browser` | A send and a run with no token give an error. |

### 13.9 Definition of done (version 1.3)

- [x] This section has a status for each item.
- [x] All checks pass. New code has 100% coverage, except `main`, native dialogs, keychain calls and the call that opens the browser.
- [x] kumo still loads, sends and saves back with no change. 23 of 26 requests send. Two need a file of the author. `Create folder` has a comment in its JSON body, which Tern 1.3.0 does not accept. Version 1.4.0 accepts it.
- [x] The demo has a test script. All demo requests pass in `tern run` and in the Bruno CLI after a Tern save.
- [x] The same assertions and tests give the same results in Tern and in the Bruno CLI.
- [x] The README sections and images are correct for version 1.3.
- [x] `release/1.3.0` is merged into `main` (by the owner) and `develop`. Tag `v1.3.0` is on `main`.

### 13.10 Decisions

| Decision | Reason |
|---|---|
| Assertions run as JavaScript | Bruno does the same. All operators and all left sides work, and the results are the same. A strict comparison is a change: in version 1.2, the text `"7"` was equal to the number `7`. |
| Two differences from Bruno | `res.headers.content-type` works without brackets, because version 1.2 supports it. A missing path gives `undefined`, not an error object. |
| Tests first, then the command line | A command-line run has little value without tests. |
| The real Chai library, not a copy of a part of it | Bruno says that all Chai `expect` syntax works. A partial copy fails on real collections. |
| A `runner` crate | The window and the command must give the same results, and the command must not need `egui`. |
| `tern run` does not write files | A CI run must not change the repository. This differs from `bru.setEnvVar` in the window. |
| A skipped request does not fail `tern run` | One GraphQL request must not block a collection in CI. When Tern skips all requests, the exit code is 1, because nothing was checked. |
| An unknown operator fails `tern run` | The assertion was not checked, so the run must not pass. |
| A file that does not load gives exit code 2 | Without this, a broken request file leaves the run with no sign in CI. |
| Connection errors do not show the URL | The URL can contain a secret in a percent-encoded form, which the mask does not find. |
| Text that looks like JSON gives a JSON body, with no content type in the command | Without a header, `curl` sends it as a form. Most people paste such a command for a JSON API. |
| Import never reads a file | `-d @file` shows as ignored. A pasted text must not read files. `-F name=@file` keeps the path only. |
| No PKCS 12 files and no encrypted keys | They need a second TLS library or a decryption library. One `openssl` command converts the file. |
| CA certificate and TLS checks are preferences | OpenCollection has no key for them, and a shared collection must not turn off TLS checks. |
| The system browser for OAuth 2 | The user sees the real address and uses the saved sign-in. Tern needs no web view. |

### 13.11 Check before the code

| Question | How to answer it | Target |
|---|---|---|
| Does `reqwest` read PKCS 12 files and encrypted PEM keys with the current TLS features? | No. Its rustls code reads only PEM files with a key that is not encrypted. Both formats are cut. The error message shows the `openssl` command that converts the file. | 4 |

Answers for target 1 (Bruno CLI 4.4.0, 81 assertions and 4 tests in both programs):

- The file uses the short names: `eq`, `neq`, `gt` and so on.
- `in` and `notIn` take `a, b` or `[a, b]`. `between` takes `min, max`. `length` takes a number. `matches` takes a pattern, with or without `/` at both ends.
- `isTruthy` and `isFalsy` accept only `true` and `false`.
- Chai loads in QuickJS. A script that uses it takes about 5 ms more (release build).

## 14. Version 1.4: environment manager

Status: done.

### 14.1 Goal

Create, rename, copy and delete environments in Tern. In version 1.3, a user must add the first environment file by hand or in Bruno.

### 14.2 Design

- `collection`: `create_environment`, `copy_environment`, `rename_environment` and `delete_environment`. Each function takes the collection folder and the path of the environment file.
- The file name is the environment name plus `.yml`, because the Bruno CLI finds an environment by its file name.
- A name is not valid when it is empty, starts or ends with a dot, or contains a control character or one of `/ \ : * ? " < > |`. Two environments cannot have the same name. Uppercase and lowercase letters are equal in this check, because the macOS file system does not see a difference.
- Secret values follow the environment. A copy gets a copy of each value. A rename writes the values under the new name first, changes the file, and then deletes the old values. A delete removes the values and the file.
- `app`: an "Environments" button in the toolbar. It shows when a collection is open, also when no environment is selected. It replaces "Edit environment". The environment list has a fixed width, so that a long name does not push the other buttons out of the window.
- `app`: one window. The left side has the list and the buttons "New environment", "Rename", "Copy" and "Delete". The right side is the variable editor.
- Delete asks for confirmation.
- While the variables have changes that are not saved, the left side is disabled. "Discard changes" goes back to the saved variables.
- A new environment becomes the selected environment when none is selected. A rename keeps the selection. A delete of the selected environment gives "No environment".

### 14.3 Out of scope

Global environments, environment `extends`, colors, and import or export of environments.

### 14.4 Definition of done

- [x] All checks pass, and the new code has 100% coverage.
- [x] The Bruno CLI runs a request with an environment that Tern created, and with one that Tern renamed.
- [x] A rename and a copy keep unknown fields and secret values. No secret value goes into a file.
- [x] The window fits in 800 points.
- [x] The README describes the manager.
- [x] `release/1.4.0` is merged into `main` (by the owner) and `develop`. Tag `v1.4.0` is on `main`.

## 15. Road to the features of Bruno

Status: 1.9 is done. 2.0 is in work. There is no release 1.4.1: its fixes are in 1.5.0. Reference: Bruno CLI 4.4.0 and docs.usebruno.com, read on 2026-12-28.

### 15.1 Goal and order

A collection that works in Bruno works in Tern with the same requests, the same results and the same files. The order of the versions is:

1. Correct: Tern sends the same request as Bruno, or shows a warning.
2. Complete editing: no need to open Bruno or a text editor to change a collection.
3. Complete HTTP: all auth types, body types and script functions.
4. Daily work: workspaces, history, import and export.
5. Other protocols.

### 15.2 Versions

| Version | Goal | Content |
|---|---|---|
| 1.4.1 | No wrong request | Headers of the collection and of folders. A warning for each part of a request that Tern does not use. |
| 1.5 | The same request as Bruno | Cookie store, actions, prompt variables, environment `extends`, client certificates of an environment, faker variables, PKCS 12, and a comparison test with the Bruno CLI. |
| 1.6 | Edit all in the window | Request tabs for variables, scripts, assertions, tests, docs and tags. Settings of a collection and a folder: headers, auth, variables, scripts, proxy, certificates. Duplicate and move items in the tree. Search in the tree and in the response. |
| 1.7 | All HTTP requests | GraphQL, server-sent events, `file` and `sparql` bodies, body variants. Digest, AWS Signature 4, NTLM, WSSE, OAuth 1, Akamai EdgeGrid, OAuth 2 implicit. |
| 1.8 | All scripts and runs | The full `bru`, `req` and `res` functions, `require` with the built-in libraries and local files, `jsonSchema` and `jsonBody`. CLI: tags, data files, iterations, parallel, dotenv file, HTML report. |
| 1.9 | Daily work | Workspaces with more than one collection, global environments, history, timeline, response examples, code generator, preview of HTML and images. Import: Postman, Insomnia, OpenAPI, WSDL. Export: OpenCollection, Postman. |
| 2.0 | Other protocols and systems | Conversion of `.bru` collections, WebSocket, gRPC, Windows and Linux. |

Each version gets its own section with a design before its code starts.

### 15.3 Not in the plan

| Bruno feature | Reason |
|---|---|
| License portal, SSO, SCIM, billing | They manage paid Bruno licenses. |
| Secret managers (Vault, AWS, Azure, Google, 1Password) | Part of the paid edition. Each one needs an account to test. |
| Git window | Tern files work with each Git tool. |
| AI, MCP server, Apps | Not needed to run a collection. |
| Mock servers, OpenAPI sync, generated HTML documentation | Separate tools, not part of the client. |
| VS Code extension, Backstage | Separate products. |

Read again on 2027-01-02, after version 1.9: the list stays as it is. Look at it again after version 2.0.

### 15.4 Version 1.4.1: inherited headers

Fault: Tern does not send `request.headers` of `opencollection.yml` and `folder.yml`, and shows no warning. Bruno sends them. A test with both programs on 2026-12-28 showed this.

Design:

- `collection`: `RequestDefaults` gets `headers`. `Collection::headers(path, request)` gives the enabled headers of the collection, the folders and the request. The nearest level replaces a header with the same name. Uppercase and lowercase letters are equal. A disabled header does not hide an inherited one. When one level has two headers with the same name, the last one wins. The Bruno CLI 4.4.0 does the same.
- `engine`: the authentication replaces a header with the same name. Before this, Tern sent both. A script can replace a bearer token with `req.setHeader`, as in Bruno.
- `runner`: `prepare` uses the merged headers, so that the window, the runner, `tern run` and "Copy as cURL" get them. Scripts see them in `req.getHeader`.
- `app`: the Headers tab shows the inherited headers, their source, and which ones the request replaces. They are read-only until version 1.6.
- Warning: the request editor and `tern run` name the parts that Tern does not use: actions, prompt variables, environment `extends`, and the client certificates of an environment.

The comparison test of version 1.5 found more wrong requests. Version 1.4.1 fixes them too:

- An unquoted YAML value in a form or multipart body, for example `name: off` or `value: 42`, removed the full body. Tern now reads it as text. It uses the YAML 1.2 rules for `yes`, `no`, `on` and `off`, as Bruno does.
- A body type or an auth type that Tern does not support gives the same warning as the other parts.
- A text part of a multipart body keeps its content type.
- A redirect does not send a `Referer` header.
- An OAuth 2 token request sends `Accept: application/json`.

| Test | What it checks |
|---|---|
| `inherited_headers` | Collection, two folder levels and request. The nearest level wins. |
| `inherited_headers_use_variables` | A header value with `{{name}}`. |
| `scripts_see_inherited_headers` | `req.getHeader` and `req.setHeader`. |
| `auth_replaces_a_header_with_the_same_name` | Basic, bearer and API key, in a send and in a cURL command. |
| `unused_parts_give_a_warning` | One warning for each part, in the window and in `tern run`. |

### 15.5 Version 1.5: the same request as Bruno

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/parity-test` | A collection with one request for each supported feature. A script runs it with Tern and with the Bruno CLI against a local server and compares what the server receives. It runs on this Mac, not in CI. | Done |
| 2 | `feature/cookies` | A cookie store for the window and for a run, `--disable-cookies`, and a window to see and delete cookies. | Done |
| 3 | `feature/actions` | `runtime.actions` of the type `set-variable`. | Done |
| 4 | `feature/prompt-variables` | `{{?Name}}` asks before a send. A run skips the request, as Bruno does. | Done |
| 5 | `feature/environment-extends` | `extends`. Not `clientCertificates` of an environment: Bruno does not read them, so Tern keeps the warning. | Done |
| 6 | `feature/faker` | The faker variables of Bruno. | Done |
| 7 | `feature/pkcs12` | PKCS 12 files and encrypted keys. | Done |

Target 1 comes first, because it finds faults like the one in section 15.4 for all later targets.

Target 1 is in `parity/`. `KNOWN` in `parity/compare.py` lists each difference that stays, with its reason. The script fails on a new difference, and on a known difference that no longer occurs. Each later target adds its requests to `parity/collection` and removes its line from `KNOWN`.

Design of target 2, cookies:

- `engine`: `Cookies` keeps the cookies of all responses in memory, also those of a redirect and of a 4xx or 5xx response. `Options::cookies` is `None` when cookies are off. `reqwest` and `cookie_store` select the cookies for a URL.
- A `Cookie` header of the request stays. Tern adds the stored cookies to it, and a stored cookie replaces one with the same name. Bruno does the same.
- One store for the window, for all requests and for the runner. One new store for each `tern run`. `--disable-cookies` turns it off.
- The "Cookies" button next to "Preferences" opens a list of the stored cookies. It can delete one cookie or all cookies. The preference "Store and send cookies" turns the store off.
- Tern does not write cookies to the disk, because they can contain a session. They are lost after a restart, as the OAuth 2 tokens are.
- Not in this target: add or change a cookie by hand, and `bru.cookies` (version 1.8). "Copy as cURL" does not contain the stored cookies.

| Test | What it checks |
|---|---|
| `cookies_are_sent_back` | Path, a second host, expiry, delete, and a redirect that sets a cookie. |
| `a_cookie_header_is_merged` | The header of the request and the stored cookies. |
| `disable_cookies` | The option of `tern run`. |
| `cookies_window` | Send, list, delete one, delete all, and the preference. |

Design of target 3, actions:

- `collection`: `Collection::actions(path, request)` gives the enabled `set-variable` actions with the phase `after-response` as pairs of a variable name and an expression. The order is collection, folders, request. The nearest level replaces an action for the same variable.
- `runner`: after a response, each action evaluates its expression and writes a runtime variable. The after-response scripts run next. An error in one action does not stop the others. The response shows the error.
- Bruno ignores the `scope` of the variable and always writes a runtime variable. Tern does the same.
- Tern shows the warning for an action with another type or phase, because Bruno does not run it either.
- An expression can use `res`, `req` and `bru`. The query `res('path')` comes in version 1.8 and shows an error until then.
- When an action fails, Bruno writes the error into the variable. Tern shows the error and does not change the variable.
- An editor for actions comes in version 1.6.

| Test | What it checks |
|---|---|
| `actions_merge_by_name` | Collection, folder, request, a disabled action, another phase. |
| `actions_set_runtime_variables` | The value in the next request, the order with scripts, an error in one action. |
| `unused_parts_are_named` | No warning for a supported action. |

Design of target 4, prompt variables:

- `engine`: `prompts(http, variables)` gives each name of `{{?Name}}` one time. It looks at the enabled parts of the request and at the variables that they use.
- `app`: "Send" opens a dialog with one field for each name. An empty field sends an empty text. "Cancel" does not send. Tern does not keep the values, and scripts cannot read them.
- `runner`: a run skips the request and shows the names. Bruno does the same. Bruno also skips a request when a variable that the request does not use has a prompt. Tern sends that request.
- "Copy as cURL" keeps `{{?Name}}` and names it in the notice.
- Not in this target: a prompt in the proxy or certificate settings.

| Test | What it checks |
|---|---|
| `prompts_are_named_once` | Two uses, a nested variable, a disabled header, no "missing variable" message. |
| `a_run_skips_a_request_with_a_prompt` | The skip and its reason. |
| `send_asks_for_prompt_variables` | Fields, cancel, send, an empty value. |

Design of target 5, environment `extends`:

- `collection`: `environment_chain(name)` gives the ancestors and the environment, and a warning when a parent is missing or the chain is a circle. The parts of the chain before the fault still apply. `resolved_environment(name)` merges the enabled variables. The nearest environment wins. A disabled variable does not hide the variable of the parent.
- The window, the runner and `tern run` use the resolved environment. The environment manager edits and saves only the variables of one file.
- `bru.setEnvVar` on a variable of the parent writes to the selected environment. It keeps the secret mark, so that a secret goes to the keychain and not to the file.
- A new name for an environment also changes the `extends` of its children.
- A control to select the parent comes in version 1.6. Until then the manager shows the parent as text.

| Test | What it checks |
|---|---|
| `extends_merges_the_chain` | Three levels, disabled variables, secrets of the parent. |
| `a_broken_chain_gives_a_warning` | A missing parent and a circle. |
| `rename_updates_the_children` | `extends` after a new name. |
| `a_script_keeps_an_inherited_secret` | No plain text in the file. |
| `run_uses_the_parent_environment` | `tern run`, with `--env-var` and the mask of a secret. |

Design of target 6, faker variables:

- `crates/engine/vendor/faker.json` has word lists and patterns from `@faker-js/faker` 9.9.0, the version that Bruno uses. A pattern such as `{first} {last}` uses other lists. Long lists contain a sample of the words.
- No new dependency. The `fake` crate has other names and other formats.
- A generated value is escaped in a JSON body, as in Bruno. For example, `{{$randomLoremParagraphs}}` contains line breaks.
- An IBAN is always German and has a valid check number. Bruno uses more countries.

| Test | What it checks |
|---|---|
| `all_dynamic_variables_of_bruno_have_a_value` | Each name of Bruno gives a text with no open pattern. |
| `data_set_variables_have_the_right_format` | Email, IBAN, phone number, sentence, dates. |
| `generated_text_is_escaped_in_a_json_body` | Line breaks in a JSON body. |

Design of target 7, PKCS 12 files and encrypted keys:

- `engine`: a client certificate of the type `pkcs12` reads `pkcs12FilePath` with `passphrase`. A `pem` entry with an encrypted key uses `passphrase` too. Both can contain variables.
- AWS-LC reads the files. Tern has it already for TLS, so there is no new package. The crates `p12-keystore` and `pkcs8` add 36 packages, some of them release candidates.
- The module `certificate.rs` has `unsafe` code. It frees each object of AWS-LC with one guard type. Version 1.7 adds a second module with `unsafe` code, `hash.rs`.
- A wrong passphrase gives an error with the file name. The error never contains the passphrase.

| Test | What it checks |
|---|---|
| `pkcs12_certificate` | Files with old and new encryption, a wrong passphrase, a file that is not valid, and a server that needs the certificate. |
| `encrypted_private_key` | PKCS 8 and the older PEM format, a wrong and a missing passphrase. |

### 15.6 Definition of done for each version

- The comparison test shows no difference that this plan does not record.
- kumo and the demo save back with no change.
- New code has 100% coverage, with the exceptions of section 13.9.
- The README lists the new features, and "Not supported" is correct.

| Version | Result |
|---|---|
| 1.5 | All four are complete. The comparison test sends 56 requests with each program and finds no new difference. |
| 1.6 | All four are complete. The comparison test finds no new difference. |
| 1.7 | All four are complete. The comparison test sends 90 requests with each program and finds no new difference. |
| 1.8 | All four are complete. The comparison test sends 139 requests with each program and finds no new difference. |
| 1.9 | All four are complete. The comparison test sends 143 requests with each program and finds no new difference. |
| 1.9.1 | Targets 1, 1b and 1c of 15.11: the conversion of `.bru` collections, and the corrections from the tests. The comparison test sends 144 requests with Tern and 143 with Bruno, and finds no new difference. |

- [x] `release/1.5.0` is merged into `main` (by the owner) and `develop`. Tag `v1.5.0` is on `main`.
- [x] `release/1.6.0` is merged into `main` (by the owner) and `develop`. Tag `v1.6.0` is on `main`.
- [x] `release/1.7.0` is merged into `main` (by the owner) and `develop`. Tag `v1.7.0` is on `main`.
- [x] `release/1.8.0` is merged into `main` (by the owner) and `develop`. Tag `v1.8.0` is on `main`.
- [x] `release/1.9.0` is merged into `main` (by the owner) and `develop`. Tag `v1.9.0` is on `main`.
- [x] `release/1.9.1` is merged into `main` (by the owner) and `develop`. Tag `v1.9.1` is on `main`.

### 15.7 Version 1.6: edit all in the window

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/request-tabs` | Request tabs for variables, scripts, assertions, tests and docs. Tags in the Settings tab. | Done |
| 2 | `feature/item-settings` | A settings window for the collection and for a folder: headers, auth, variables, scripts, tests, docs, tags and request settings. | Done |
| 3 | `feature/network-settings` | The proxy and the client certificates of the collection. A control for the parent of an environment. | Done |
| 4 | `feature/tree-edit` | Duplicate a request or a folder. Move it up, down, or into a different folder. | Done |
| 5 | `feature/search` | A filter for the tree, and a search in the response body. | Done |

Target 1 comes first, because target 2 uses the same editors.

The rules for all targets:

- Tern writes a file only after the user changes something and saves. To look at a tab does not mark a request as changed.
- Tern writes the same format as Bruno 4.4.0. The reference is `@usebruno/filestore`, in the folder `src/formats/yml`.
- Fields that Tern does not show stay in the file, for example `description`.

Design of target 1, request tabs:

- `app`: the module `details.rs` has one function for each part. Each function gets the data only, not the request, so target 2 can use it for a folder.
- Variables tab: the variables before the request (`runtime.variables`) and the variables after the response (`set-variable` actions). An action that Tern cannot run shows as text and stays in the file.
- `Variable::set_text` keeps the type of a typed value (`type` and `data`) and the other variants of a value list. The environment editor uses it too. Before, an edit there removed them.
- Scripts tab: one field for the script before the request, and one for the script after the response. Tests tab: one field. A file with more than one script of the same type shows one field for each. An empty field removes the script.
- Assertions tab: expression, operator and value. The value field shows only for an operator that uses a value.
- Docs tab: the Markdown text. Tern does not show it formatted. A `docs` object with `content` stays an object.
- Tags are in the Settings tab. A tag has no space at its start or end, and is in the list one time.

| Test | What it checks |
|---|---|
| `set_text_keeps_the_type_and_the_variants` | Typed values, value lists and simple values. |
| `variables_can_be_edited`, `actions_can_be_edited` | Add, change, disable, remove. An action that is not supported stays. |
| `scripts_can_be_edited`, `tests_can_be_edited` | A new script, a change, two scripts of one type, and an empty text. |
| `assertions_can_be_edited` | The value field for an operator with a value and without a value. |
| `docs_can_be_edited`, `tags_can_be_edited` | A text, an object, an empty text, and a tag that is in the list already. |
| `a_look_at_each_tab_changes_nothing` | No change in the request after a visit to each tab. |
| `edits_in_the_new_tabs_are_saved` | The window saves the file, and the file loads again with the change. |

Design of target 2, settings of a collection and a folder:

- The button "Settings" next to the name of the collection, and "Settings" in the menu of a folder, open one window. Tabs: Headers, Auth, Variables, Scripts, Tests, Docs and Settings. The Settings tab has the request settings, and for a folder also the tags.
- The window stops input to the rest of Tern, so a folder cannot be renamed or deleted during an edit. "Save settings" or Command+S writes the file and loads the collection again. "Discard changes" shows in place of "Close" when something changed.
- `collection`: `load_info` and `save_info` read and write `folder.yml` and `opencollection.yml`. A folder with no `folder.yml` gets one at the first save, with the name of the folder.
- "No auth" and "Inherit" have the same effect for a folder, as in Bruno: a request then uses the auth of the next level up. The collection has no "Inherit".
- New docs are an object with `content` and `type: text/markdown`, as Bruno writes them.

| Test | What it checks |
|---|---|
| `info_files_load_and_save` | A folder with and without `folder.yml`, the collection file, and fields that Tern does not know. |
| `each_tab_edits_the_file` | One change in each tab, for a folder and for the collection. |
| `a_look_at_each_settings_tab_changes_nothing` | The button "Close" stays after a visit to each tab. |
| `folder_settings_apply_to_requests` | A header from the window shows as inherited header of a request. |
| `command_s_saves_the_settings` | Command+S saves the window, not the request behind it. |

Design of target 3, proxy, certificates and parent environment:

- The settings window of the collection has two more tabs: Proxy and Certificates. A folder does not have them, because Bruno reads both only from `opencollection.yml`.
- Proxy: "System proxy" (`inherit: true`), "Custom proxy" (`inherit: false`) and "No proxy" (`disabled: true`). A change of the type keeps the address, as in Bruno. Tern writes all fields of `config`, because Bruno ignores a proxy without them.
- Certificates: domain, type (PEM or PKCS 12), paths and passphrase. A change of the type removes the paths of the old type.
- The password of the proxy and the passphrases are in the file as plain text, as in Bruno. A variable such as `{{process.env.NAME}}` keeps them out of the file.
- The environment editor has a list "Parent environment". It does not show an environment that would make a circle.

| Test | What it checks |
|---|---|
| `the_proxy_can_be_edited`, `a_proxy_port_can_be_a_variable` | Each type, each field, and a port that is not a number. |
| `certificates_can_be_edited` | Add, change the type, disable and remove. |
| `the_collection_has_a_proxy_and_certificates` | The window saves both, and a folder has no such tab. |
| `possible_parents_make_no_circle` | A parent, a child, a grandchild, and a circle of other environments. |
| `the_parent_can_be_changed` | Select a parent, remove it, and save the file. |

Design of target 4, duplicate and move:

- The menu of a request and of a folder has "Duplicate", "Move up", "Move down" and "Move to". "Move to" shows the collection and all folders, without the current folder and without the item itself. There is no drag with the mouse in this target.
- Duplicate makes a copy with the name "X copy" at the end of the same folder. A copy of a folder contains all its files. The copy comes from the saved file, not from unsaved changes.
- Move up and down change `seq`. When all items of a folder have different `seq` values, Tern writes only the two files that change places. If not, it numbers all items of the folder from 1.
- Move to puts the item at the end of the new folder. A file name that is in use gets a number, as for a new request.
- "At the end" is after the items that have a `seq`. An item with no `seq` always shows after them, as for a new request.
- Open tabs follow a move. Unsaved changes stay, and an open request does not show as changed because of a new `seq`.

| Test | What it checks |
|---|---|
| `a_request_can_be_duplicated`, `a_folder_can_be_duplicated` | Name, `seq`, unknown fields, files in subfolders, and an error with no half copy. |
| `items_change_places` | Two writes with good `seq` values, new numbers with missing ones, and no change at the ends. |
| `an_item_moves_to_a_folder` | A request, a folder, a file name in use, and a folder into itself. |
| `tabs_follow_a_move` | The path of open tabs, unsaved changes, and no false change mark. |
| `the_tree_menu_duplicates_and_moves` | Each menu item in the window. |

Design of target 5, filter and search:

- The field "Filter requests" above the tree shows the requests with the text in their name, method or URL. A folder shows when its name or one of its items matches. All folders are open during a filter, and get their earlier state back after it. Upper and lower case are the same.
- The Body and the Raw tab of a response have a search field, the number of matches, "Previous" and "Next". Command+F selects the field. Enter goes to the next match, and Shift+Enter to the previous one.
- Tern marks each match and scrolls to the current one. It stops at 1000 matches, because a mark on each letter of a large body is slow.
- The search in a response ignores the case of the letters A to Z only.
- Tern keeps the finished text layout of a response between redraws. It makes the layout again only after a change of the tab, the search, the colors or the fonts. Before, each redraw of a JSON body of 1.5 MB copied and compared all colored parts: 27 ms in a release build, now 0.6 ms.

| Test | What it checks |
|---|---|
| `find_ignores_the_case_and_has_a_limit`, `matches_split_the_colored_parts` | The positions of the matches and the marks over JSON colors. |
| `a_response_can_be_searched` | The number of matches, next and previous, Enter, no match, and the change to the Raw tab. |
| `the_search_scrolls_to_the_match` | A match at the end of a long body. |
| `a_layout_is_made_again_only_after_a_change` | No new layout without a change, and a new one after each type of change. |
| `the_tree_can_be_filtered` | Name, method, URL, folder name, no match, and the state of a closed folder. |

### 15.8 Version 1.7: all HTTP requests

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/body-types` | `file` and `sparql` bodies, body variants, and form bodies with no entries. | Done |
| 2 | `feature/graphql` | GraphQL requests: query, variables, send, run and copy as cURL. | Done |
| 3 | `feature/digest-wsse` | Digest and WSSE auth. | Done |
| 4 | `feature/signed-auth` | AWS Signature 4 and Akamai EdgeGrid. | Done |
| 5 | `feature/oauth1` | OAuth 1. | Done |
| 6 | `feature/ntlm` | NTLM. | Done |
| 7 | `feature/streams` | Server-sent events, and the OAuth 2 implicit flow. | Done |

The bodies come first, because Tern sends these requests without their body. GraphQL is next, because Tern skips such requests. The design of each target is written before its code starts.

The rules for all targets:

- The Bruno CLI 4.4.0 is the reference. Each new part gets requests in `parity/collection`.
- A new auth type works on a request, a folder and the collection, in the window and in `tern run`.
- "Copy as cURL" supports the new part, or shows that it is not in the command.

Design of target 1, body types:

- `collection`: `Body::Sparql` and `Body::File`. A file body is a list of files with `filePath`, `contentType` and `selected`. Tern sends the first selected file.
- The content type of the file replaces a `Content-Type` header of the request, as in Bruno. When the content type is empty, Tern uses the header, or else `application/octet-stream`. Bruno sends an empty header then.
- A file that does not exist gives an error, as for a multipart form. Bruno sends the request with no body.
- With no selected file, the request has an empty body and the type `application/octet-stream`, as in Bruno.
- Bruno writes a form or a file body with no entries without `data`. Tern reads and writes the same. Before, Tern showed such a body as not supported.
- Body variants are a list of bodies with a title. They are in the OpenCollection types 0.16.1. Tern sends the selected one, or the first one when none is selected. Bruno 4.4.0 does not read them and sends no body.
- `app`: the types "SPARQL" and "File" in the Body tab. For variants, a list selects the variant, and the editor below changes it. Tern does not create, rename or delete variants.

| Test | What it checks |
|---|---|
| `file_and_sparql_bodies_load_and_save`, `an_empty_form_has_no_data` | The YAML format, unknown fields, and a body with no `data`. |
| `variants_give_the_selected_body` | A selected variant, no selected variant, an empty list, and an unknown body in the list. |
| `file_body`, `sparql_body` | The bytes, each rule for the content type, no selected file, and a missing file. |
| `curl_round_trip` | The command for both types sends the same request. |
| `a_file_body_can_be_edited`, `variants_can_be_edited` | Add, select and remove a file. Select and change a variant. A look at the tab changes nothing. |

Design of target 2, GraphQL:

- `collection`: a file with `info.type: graphql` has its request in `graphql`, not in `http`. The fields are the same, but the body has `query` and `variables` and no `type`. `RequestFile::request` gives the request for both types. The method is POST when the file has none.
- `engine`: the body is JSON with `query` and `variables`. The type is `application/json`, but a `Content-Type` header of the request wins. Comments in the variables are removed. Empty variables are `{}`. Variables that are not valid JSON give an error, and Tern sends nothing.
- A script gets the body as `{query, variables}`, with the variables as text, as in Bruno. When a script changes the body and keeps both as text, Tern sends the variables as JSON. Bruno sends them as text then, and a server does not accept that.
- `app`: the Body tab has two fields, "Query" and "Variables". The tree shows "GQL" in place of the method, as Bruno does. The dialog "New request" can make a GraphQL request.
- Not in this target: the schema of a server, and completion of names in the query.

| Test | What it checks |
|---|---|
| `graphql_requests_load_and_save` | The YAML format, unknown fields, variants, no body, no method, and an empty body. |
| `graphql_body` | The JSON, comments, empty variables, a `Content-Type` header, and variables that are not valid. |
| `a_script_can_change_a_graphql_body` | A changed query, and a body with other fields. |
| `curl_round_trip` | The command sends the same request. |
| `graphql_can_be_edited`, `a_new_graphql_request` | Both fields, a look that changes nothing, save, send, and the tree. |
| `runs_every_request_in_order`, `tern run` | A GraphQL request in a run. gRPC is still skipped. |

Design of target 3, Digest and WSSE:

- Digest: Tern sends the request without auth. When the server answers 401 with a Digest challenge, Tern sends the request a second time with the answer. The response time is the time of both.
- Tern supports MD5, SHA-256 and their `-sess` types, with `qop=auth` and without `qop`. Bruno supports only MD5. With another challenge, Tern shows the 401 response.
- Tern does not answer when the request has its own `Authorization` header, as in Bruno, or when the user name is empty.
- After a redirect, Tern answers only a GET request, and only on the same server. The answer never goes to a different server.
- WSSE: the header `X-WSSE` with user name, digest, nonce and time. The digest is the Base64 text of the hexadecimal SHA-1 value, as in Bruno. The WSSE specification uses the bytes of the SHA-1 value.
- Tern replaces variables in the WSSE password first. The Bruno CLI calculates the digest from the text `{{name}}`, so its header is wrong with a variable.
- "Copy as cURL" writes `--digest`, and the import reads it. A WSSE header is valid for a short time only, so it is not in the command, and Tern shows that.
- `engine`: AWS-LC calculates the hash values, because it is there already. The module `hash.rs` has one `unsafe` call. NTLM needs the same function.

| Test | What it checks |
|---|---|
| `the_examples_of_the_standards` | The examples of RFC 2617 and RFC 7616, and a `-sess` type. |
| `challenges_that_tern_cannot_answer` | Another scheme, another algorithm, `auth-int` only, missing fields, broken text. |
| `digest_sends_the_request_again` | The body comes two times, own header, empty user name, wrong password. |
| `digest_after_a_redirect` | The same server, a different server, and a POST request. |
| `wsse_header` | The parts of the header, a variable in the password, and an own header. |
| `digest_and_wsse_can_be_edited`, `digest_in_a_curl_command` | The Auth tab, inherited auth, copy and import. |

Design of target 4, AWS Signature 4 and Akamai EdgeGrid:

- `engine`: the module `signed.rs` signs the finished request, so the signature is for the bytes that Tern sends. It replaces an own `Authorization` header.
- AWS: when the service or the region is empty, Tern reads it from the host name, as Bruno does. The default region is `us-east-1`. S3 requests also get `X-Amz-Content-Sha256`.
- AWS: when there is no profile and a key is empty, Tern sends the request without a signature, as Bruno does.
- AWS profiles: Tern reads the keys from `~/.aws/credentials` and `~/.aws/config`, or from the files that `AWS_SHARED_CREDENTIALS_FILE` and `AWS_CONFIG_FILE` name. A profile without keys gives an error. Bruno sends the request without a signature. Profiles that use a role, SSO or another program are not supported.
- EdgeGrid: the same fields as Bruno. When a token or the secret is empty, Tern shows an error and sends nothing, as Bruno does.
- A signature is valid for one address only, so Tern does not follow a redirect of a signed request. It shows the redirect response. This also keeps the session token on the first server. Bruno signs again on the same server.
- "Copy as cURL" writes `--aws-sigv4`, and the import reads it. An EdgeGrid signature and the keys of a profile are not in the command, and Tern shows that.

| Test | What it checks |
|---|---|
| `aws_signatures_of_the_reference_library` | Signatures from `aws4`, the library that Bruno uses: path, query, body, token, S3 and a port. |
| `edgegrid_signatures_of_akamai` | The test data of Akamai: query, body, body limit, signed headers and base URL. |
| `service_and_region_come_from_the_host` | The host names of AWS. |
| `aws_signs_the_request`, `edgegrid_signs_the_request` | The headers on the server, a multipart body, an own header, and errors. |
| `aws_without_keys_sends_no_signature`, `aws_reads_the_keys_of_a_profile` | Missing keys, both files, and a profile without keys. |
| `a_signed_request_follows_no_redirect` | The redirect response. |
| `signed_auth_can_be_edited`, `aws_in_a_curl_command` | The Auth tab, copy and import. |

Design of target 5, OAuth 1:

- `engine`: the module `oauth1.rs` signs the finished request with the rules of RFC 5849, as Bruno does. It supports HMAC and RSA with SHA-1, SHA-256 and SHA-512, and PLAINTEXT.
- The parameters go into the header, the query or the body. Tern does not change the text of the query or the form that the user wrote.
- The parameters can go only into a form body or an empty body. With another body, Tern shows an error. Bruno removes the body of the user and sends only the parameters.
- The private key is a PEM text or a file. A path starts at the collection folder. AWS-LC signs, in the module `certificate.rs`, because `aws-lc-rs` has no RSA signature with SHA-1.
- Tern does not follow a redirect, as for the other signatures.
- A signature is valid for one nonce, so "Copy as cURL" does not contain it, and Tern shows that.
- Bruno has no window for the sign-in steps of OAuth 1. The fields callback URL and verifier are there for requests that the user makes for these steps.

| Test | What it checks |
|---|---|
| `oauth1_signatures_of_the_reference_library`, `oauth1_parameters_in_the_query_and_the_body` | Results of the Bruno library: each HMAC type, PLAINTEXT, the realm, the body hash, and each place. |
| `rsa_signatures_agree_with_openssl`, `oauth1_signs_with_a_private_key` | Each RSA type, a key as text and as a file, and errors. |
| `oauth1_makes_its_own_nonce_and_time`, `oauth1_adds_parameters_to_the_body` | The request on the server, an own header, and a body that is not a form. |
| `oauth1_can_be_edited`, `oauth1_is_not_in_a_curl_command` | The Auth tab and the message after a copy. |

Design of target 6, NTLM:

- Tern sends the request without NTLM. When the server answers 401 and offers `NTLM`, Tern sends the request two more times: with the first message, and with the answer to the challenge. Bruno does the same.
- The server knows the user by the connection. Tern reads each response to its end, so all requests use one connection, and it uses HTTP/1.1.
- `engine`: the module `ntlm.rs` makes the messages. It supports only NTLMv2. Bruno also has the old type, but its result is wrong. AWS-LC has the hash functions MD4 and MD5.
- Tern does not send the name of the computer. Bruno sends it.
- Tern uses the time of the server when the challenge has one.
- After a redirect, the rules of Digest apply: a GET request, and only the same server. Tern then signs in again for the new address.
- Tern does not sign in when the user name is empty. A wrong password gives the 401 response after one try.
- "Copy as cURL" writes `--ntlm`, and the import reads it. The domain is a part of the user name there.

| Test | What it checks |
|---|---|
| `the_ntlm_example_of_microsoft` | The NTLMv2 example of the Microsoft document MS-NLMP. |
| `the_time_of_the_server_is_used`, `broken_challenges` | The parts of the challenge, and data that is not valid. |
| `ntlm_answers_on_one_connection` | The order, the body, an own header, and 100 more requests on a server that checks the connection. |
| `ntlm_stops_after_a_wrong_login`, `ntlm_signs_in_again_after_a_redirect` | A wrong password, a broken challenge, an empty user name, and a redirect. |
| `ntlm_can_be_edited`, `ntlm_in_a_curl_command` | The Auth tab, copy and import, and curl on the same test server. |

Design of target 7, event streams and the OAuth 2 implicit flow:

- A response with the type `text/event-stream` is a stream. The collection file has no field for it.
- `engine`: the module `live.rs` reads the stream in a thread. `Options.live` shares the response with the window and has the stop flag.
- The window shows the last 64 KB of the text while the stream runs. **Stop** or a closed tab ends the stream. After the end, the scripts and the tests run on the full text.
- In the window, the timeout applies only until the headers arrive. A quiet stream does not end.
- `tern run` and the run window have no **Stop** for a stream. There, Tern ends a stream after the timeout of the request and keeps the text, so a run does not wait without end.
- When the connection breaks, Tern keeps the text that arrived and shows no error.
- After **Stop**, a quiet connection can stay open until the timeout passes one more time. Then the thread ends.
- Tern shows the events as text. It has no table of events.
- The implicit flow sends `response_type=token` and no PKCE. There is no token request.
- The token is in the fragment of the callback URL, and a browser does not send the fragment. The callback page has a small script that removes the fragment from the address and sends it to Tern on the local port.
- The flow gives no refresh token. A send with an expired token shows the message for **Get token**.
- The key of a stored token now contains the authorization URL, because this flow has no token URL.

| Test | What it checks |
|---|---|
| `a_live_stream_shows_each_event_and_stops` | Each event, a pause longer than the timeout, the stop, and the closed connection. |
| `a_stream_without_a_window_ends_after_the_timeout`, `a_stream_keeps_its_text_when_the_server_ends_it` | The end by the timeout, by the server, and by a broken connection. |
| `an_event_stream_shows_its_text_and_can_be_stopped`, `a_closed_tab_stops_its_event_stream` | The response panel and the closed tab. |
| `implicit_flow`, `implicit_flow_expires_and_fails` | The address, both callback requests, an expired token, and errors. |
| `auth_oauth2_implicit_fields`, `get_token_with_the_implicit_flow` | The Auth tab and **Get token**. |

### 15.9 Version 1.8: all scripts and runs

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/script-functions` | The other functions of `req` and `res`, `res('path')`, `headerList`, `bru.interpolate`, `bru.sleep`, and information about the request and the collection. | Done |
| 2 | `feature/script-variables` | Variables keep their type. Check, list and delete variables of each level. Collection variables. | Done |
| 3 | `feature/script-flow` | `bru.runner`: skip, stop and next request. `req.onFail`, `getTestResults` and `getAssertionResults`. | Done |
| 4 | `feature/script-requests` | `bru.sendRequest`, `bru.runRequest`, and the cookie functions. | Done |
| 5 | `feature/script-modules` | `require` with the libraries of Bruno and with local files, `Buffer`, `jsonSchema` and `jsonBody`. | Done |
| 6 | `feature/run-options` | `tern run`: tags, only requests with tests, data files, iterations, and an environment file. | Done |
| 7 | `feature/run-reports` | `tern run`: HTML report, parallel iterations, and options that remove headers and bodies from the reports. | Done |

The owner added one more item, `feature/app-bundle`, between target 1 and target 2 (done): the release build has no debug symbols (`strip = true`), and `crates/app/bundle.sh` makes `Tern.app`. The program is 22.8 MB in place of 28.6 MB. The script uses only macOS tools, and it checks the property list and the signature. A signature from Apple needs a paid developer account, so it is not a part of this item.

The functions come first, because the next targets use them. The design of each target is written before its code starts. The Bruno CLI 4.4.0 with its safe sandbox is the reference.

These functions are not in 1.8: global environments (1.9), `bru.visualize` (1.9, with the previews), and `bru.grpc` (2.0).

Design of target 1, script functions:

- `script`: the file `functions.js` contains the new functions. `Context.info` gives them the names, the tags, the auth type and the variables of each level.
- `req`: host, path, query, auth type, all headers, delete a header, timeout, maximum number of redirects, name, tags, path parameters, and `disableParsingResponseJson`. A header name has no letter case in Tern. In Bruno it has one.
- `res`: status text, URL, size, `setBody`, and `res('path')` with the query rules of Bruno: `a.b`, `..name`, `[0]`, and `[?]` with a filter.
- `res.setBody` changes the body for the later scripts and tests. The window shows the body of the server. `res('path')` reads the new body. In Bruno it reads the old one.
- `..name` ignores `null` in a list. Bruno stops with an error.
- `req.getAuthMode()` gives `basic` for Basic auth. The Bruno CLI gives `none`.
- `res.getHeader("set-cookie")` is a list, as in Bruno.
- `headerList` has the functions of Bruno. It contains only enabled headers.
- `bru.getVar` and the similar functions replace `{{name}}` in the value, as Bruno does. `engine` does this, so dynamic variables work.
- The name of a variable can contain only letters, digits, `-`, `_` and `.`. Another name gives an error, as in Bruno.
- `bru.sleep` does not count for the time limit of 5 seconds. All waits of one script together can take 60 seconds at most.
- `req.setTimeout(0)` keeps the timeout of the request. In Bruno it turns the timeout off.
- `req.getExecutionMode()` gives `standalone` for a send in the window, `runner` in the run window, and `cli` in `tern run`.
- `req.deleteHeader` removes only headers of the collection, the folders and the request. It does not remove a header that the HTTP library adds.
- `res.getDataBuffer` needs `Buffer`, so it comes with target 5.

| Test | What it checks |
|---|---|
| `request_functions`, `request_header_functions` | Each new function of `req`, and the changes in the request. |
| `response_functions`, `the_body_query_of_bruno` | Each new function of `res`, and the query rules. |
| `header_lists` | Read and write functions, and the read-only list of the response. |
| `information_and_variable_levels`, `interpolation`, `variable_names_are_checked` | The new functions of `bru`. |
| `sleep_does_not_count_for_the_time_limit` | The wait, the time limit after it, and the limit for all waits. |
| `a_broken_character_does_not_stop_the_script` | A half Unicode character in a variable. Before, it stopped the thread with a crash. |
| `scripts_change_headers_timeout_and_redirects` | The sent request, the timeout and the redirects. |

Design of target 2, script variables:

- `collection`: `Scopes` holds the variables of each level with their type. `Scopes::texts` is the only place that merges the levels. `Changes` holds what a script sets and deletes, for runtime, environment and collection variables.
- A variable of a file with `type: number`, `boolean` or `object` has this type in a script. If the data does not fit the type, the value is text, as in Bruno. In a request, an object is JSON without spaces.
- `bru.getVar("n") + 1` gives 6 for the number 5. Before, it gave `"51"`. A script that compares such a value with text can need a change.
- `has`, `set`, `delete`, `getAll` and `deleteAll` exist for runtime, environment and collection variables. Folder and request variables are read-only, as in Bruno.
- A deleted variable uncovers the variable with the same name at a lower level.
- A set with the same value is not a change, so it does not write a file.
- The window writes changes of environment and collection variables into their files, with the type. `tern run` keeps them for the run only. The Bruno CLI writes them into the files.
- A disabled variable stays in the file. A script adds a new variable next to it, as in Bruno.
- A secret variable keeps its value in the keychain as text, so its type is lost after a restart.
- A delete of a variable of the parent environment is not saved, because only the selected environment changes.

| Test | What it checks |
|---|---|
| `bru_variables`, `variables_are_checked_listed_and_deleted` | The type of each value, and the new functions of each level. |
| `typed_values_have_their_type`, `changes_go_into_the_list_of_variables` | Reading and writing of typed values in the files. |
| `collection_variables_are_saved`, `later_changes_replace_earlier_changes` | The collection file, and the order of changes. |
| `changed_and_deleted_variables_carry_to_the_next_request` | A run of two requests. |
| `scripts_change_and_delete_variables_of_each_level` | The window: both files, the list of runtime variables, and an error on save. |
| `scripts/variables`, `variables-use`, `variables-gone` | Comparison with the Bruno CLI. |

Design of target 3, script flow:

- `bru.runner.skipRequest()` in a `before-request` script: Tern does not send the request. The scripts of the other levels still run, as in Bruno. The run counts the request as skipped, but a failed test in it still fails the run.
- `bru.runner.stopExecution()` ends the run after the request.
- `bru.runner.setNextRequest(name)` and `bru.setNextRequest(name)` select the next request of the run by its name. `null` ends the run. An unknown name gives a warning, and the run goes on with the request after it.
- After 10,000 jumps the run stops with a warning, and `tern run` fails.
- One function in `runner` selects the next request, for the run window and for `tern run`. A send in the window ignores the next request and the stop.
- `req.onFail(callback)`: the callback gets the error when the server gives no response. The callback can use the variables of its script, so Tern keeps this script open until the response arrives. In Bruno, `onFail` works only in the sandbox that is not safe.
- `bru.getTestResults()` gives a summary and the results of the tests of the same phase. `bru.getAssertionResults()` gives the assertions, in a `tests` script. Test results do not contain `actual` and `expected`.
- `bru.runner.iterationIndex`, `totalIterations` and `iterationData` come with target 6.

| Test | What it checks |
|---|---|
| `scripts_control_the_run` (script and command) | The new functions, and the order of the requests in a run. |
| `a_script_selects_the_next_request` | The next request, an unknown name, the end of the run, and the limit of jumps. |
| `a_skipped_request_is_not_sent`, `a_failed_test_of_a_skipped_request_fails_the_run` | A skipped request and its tests. |
| `a_fail_function_keeps_its_script`, `a_failed_send_calls_the_last_fail_function` | `req.onFail`, its variables, and an error in the function. |
| `scripts_read_test_and_assertion_results`, `tests_read_the_assertion_results` | The results in a script. |
| `scripts_select_the_next_request` | The run window. |
| `flow/*` | Comparison with the Bruno CLI. |

Design of target 4, requests from scripts:

- `script` has one host function. `runner` answers it: it sends the request, runs the request of the collection, or changes the cookies. The time of these calls does not count for the time limit of the script.
- `bru.sendRequest(options, callback)` takes the options of Axios that Bruno documents: `url`, `baseURL`, `method`, `params`, `headers`, `data`, `auth`, `timeout`, `maxRedirects` and `validateStatus`. A status outside 200 to 299 is an error. The request uses the proxy, the certificates and the timeout of the current request, but not the stored cookies.
- `bru.runRequest(path)` runs the saved request with its scripts. The variables of both requests are the same. An unknown path is an error. In Bruno the promise gives an empty object.
- The tests and the assertions of such a request are not in the results of the run, as in Bruno.
- Scripts can run a request inside a request at most 5 levels deep. This stops a request that runs itself.
- `bru.cookies` and `bru.cookies.jar()` have the functions of Bruno. They use the cookies of the window or of the run. With cookies off, the changes apply only to the scripts of one request.
- Tern stores a cookie for an IP address. Bruno ignores it. The cookies of `jar()` do not have the internal fields of Bruno, for example `creation`.

| Test | What it checks |
|---|---|
| `scripts_send_requests`, `a_script_sends_its_own_requests` | The options, the answer, the errors, redirects, and the callback. |
| `scripts_run_other_requests`, `a_script_runs_requests_of_the_collection` | The answer, the variables, and the console lines. |
| `a_request_that_cannot_run_is_an_error`, `a_request_that_runs_itself_stops` | An unknown path, a prompt variable, and the limit of 5 levels. |
| `scripts_use_cookies`, `scripts_change_cookies`, `a_cookie_of_a_script_is_sent` | Each cookie function, the rules for domain and path, and the sent request. |
| `a_request_does_not_count_for_the_time_limit` | The time limit of the script. |
| `requests/*` | Comparison with the Bruno CLI. |

Design of target 5, modules in scripts:

- `require(name)` gives the libraries of the safe sandbox of Bruno, in the same versions: `ajv`, `ajv-formats`, `atob`, `axios`, `btoa`, `buffer`, `chai`, `crypto-js`, `jsonwebtoken`, `moment`, `nanoid`, `path`, `tv4` and `uuid`. The global names are also the same, for example `Buffer`, `moment`, `jwt` and `crypto`.
- The libraries are one file in the program, `crates/script/vendor/libraries.js`. `crates/script/libraries` has the build script (`bun install && bun run build`). A script loads the file only when it uses a library.
- `require("./file")` loads a JavaScript or JSON file of the collection. In a script the path starts at the collection folder, and in a file it starts at the folder of that file. A file outside the collection is an error, also through a link.
- Each file runs one time in a script. Two files can load each other. In Bruno this does not end.
- `jsonwebtoken` signs with HMAC, RSA, RSA-PSS and ECDSA. `engine` makes the signatures. An encrypted key, and a certificate or a private key as the key for `verify`, are not supported.
- `axios` sends in the same way as `bru.sendRequest`, with the proxy and the certificates of the collection.
- `expect` has `json`, `jsonBody` and `jsonSchema` (Draft-07), as in Bruno.
- `res.getDataBuffer()` gives the bytes of the response. In Bruno it works only in the sandbox that is not safe.
- `ajv` needs a stack of 1 MB. The threads that run scripts have a stack of 16 MB, because a script can run a request in a request.
- The line number of an error is now the line in the script when a function of Tern gives the error.

| Test | What it checks |
|---|---|
| `scripts_load_libraries` | Each library and each global name. |
| `scripts_load_files_of_the_collection` | Paths, JSON, files that load each other, links, and errors. |
| `scripts_make_tokens`, `keys_sign_and_verify`, `a_secret_signs_and_verifies` | Tokens, and the signature of each algorithm. |
| `axios_sends_with_the_host`, `scripts_read_the_bytes_of_the_response`, `json_checks` | `axios`, `getDataBuffer`, and the JSON checks. |
| `modules/*` | Comparison with the Bruno CLI. |

Design of target 6, run options:

- `--tags <a,b>` runs only the requests with one of these tags. `--exclude-tags <a,b>` skips the requests with one of these tags. A request also has the tags of its folders, as in Bruno.
- `--tests-only` runs only the requests with an active assertion, or with a call of `test()` in a script of the request.
- `--iteration-count <n>` runs the requests more than one time. `--csv-file-path <file>` and `--json-file-path <file>` run one iteration for each row of the file. The names of the options are the same as in Bruno.
- The values of a row are variables. They win over all other variables, as in Bruno. Values of a CSV file are text, and values of a JSON file keep their type.
- `bru.runner.iterationIndex`, `bru.runner.totalIterations` and `bru.runner.iterationData` (`get`, `set`, `has`, `unset`, `stringify`) work in the scripts.
- `--env-file <file>` uses an environment file that is not in the collection. The Bruno CLI has no option for a dotenv file, so this option replaces the dotenv file of the first plan. Tern already reads `.env` in the collection folder.
- With `--env` also, the variables of the selected environment win. Tern ignores `extends` in the file. The path of each file option starts at the current folder.
- Runtime variables and cookies stay between iterations, as in Bruno. Changes of `iterationData` end with the iteration.
- A failure with `--bail`, `bru.runner.stopExecution()` and the limit of jumps end all iterations. With two or more iterations, each name in the output and in the reports starts with, for example, `[1/2]`.
- A selection with no requests, a data file with no rows, and two data files are errors (exit code 2).
- The keys of a row are in alphabetical order. `bru.runner.totalIterations` is always a number. In Bruno the keys have the order of the file, and the number is a text with `--iteration-count`.
- The run window has one iteration and no data file.

| Test | What it checks |
|---|---|
| `tags_and_tests_select_the_requests`, `items_have_their_tags`, `calls_of_test_are_found`, `requests_with_checks_are_found` | The selection of the requests. |
| `a_data_file_repeats_the_run`, `scripts_use_the_iteration` | Rows, labels, the iteration functions, and the end of a run. |
| `an_environment_file_gives_variables` | The file alone, with `--env`, and with a secret. |
| `options_with_a_wrong_value` | The errors. |
| `data/*` | Comparison with the Bruno CLI, with a data file, tags, and `--tests-only`. |

Design of target 7, run reports:

- `--reporter-html <file>` writes one HTML file with no script and no link to other files. It shows the totals, and for each request the tests, the error, the sent request and the response. A switch shows only the failed requests.
- The JSON report gets `request` (method, URL, headers, body) and `response` (status, headers, body, size) for each request. The JUnit report does not change.
- `engine` records the request that it sends, after variables, scripts and auth. After a login with Digest or NTLM, this is the last request. Cookies that the HTTP library adds are not in it.
- A multipart body is a list of its fields. A body that is not UTF-8 text is replaced by its size.
- `Mask` hides the values of secret variables, also in their URL-encoded form. The values of login headers, for example `Authorization` and `Cookie`, are always hidden. The list is the same as in Bruno.
- `--reporter-skip-all-headers`, `--reporter-skip-headers <a,b>`, `--reporter-skip-request-body`, `--reporter-skip-response-body` and `--reporter-skip-body` remove these parts from the JSON and HTML reports. The names are the same as in Bruno. In Bruno the header names have spaces between them, not commas.
- `--parallel` runs the iterations at the same time, 16 at most. Bruno has no limit.
- Each parallel iteration has its own runtime variables, changed variables and cookies. In Bruno the iterations share them, so one iteration can change the values of another one.
- The output of a request is written in one piece. The reports have the order of the iterations.
- A failure with `--bail`, `bru.runner.stopExecution()` and the limit of jumps stop all parallel iterations. A request that is already sent finishes. Bruno aborts it.

| Test | What it checks |
|---|---|
| `the_sent_request_is_recorded` | The recorded request, with auth, with a multipart body, and without an answer. |
| `reports_contain_the_messages` | Both reports, the hidden values, and a body that is not text. |
| `reports_leave_out_parts` | Each option that removes headers or bodies. |
| `parallel_iterations_run_at_the_same_time` | Two requests that wait for each other, separate variables and cookies, and the order. |
| `a_failure_stops_parallel_iterations` | `--bail`, and the limit of 16. |

### 15.10 Version 1.9: daily work

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/global-environments` | Global environments of a workspace: in the window, in `tern run` and in scripts. | Done |
| 2 | `feature/workspaces` | Workspaces: create and open a `workspace.yml`, and more than one collection in the window. | Done |
| 3 | `feature/history` | Request history, a timeline with the sent request of each response, and the last collections after a restart. | Done |
| 4 | `feature/examples` | Response examples: show, save and delete them. | Done |
| 5 | `feature/code-generator` | Code for a request in other languages. | Done |
| 6 | `feature/preview` | Preview of images and HTML, and `bru.visualize`. | Done |
| 7 | `feature/import-collections` | Import of Postman and Insomnia collections. | Done |
| 8 | `feature/import-specifications` | Import of OpenAPI and WSDL. | Done |
| 9 | `feature/export` | Export to one OpenCollection file and to Postman. | Done |

The design of each target is written before its code starts. The Bruno CLI 4.4.0 and the packages in it are the reference.

Design of target 1, global environments:

- A workspace is a folder with the file `workspace.yml`. Its global environments are in `environments/*.yml`, in the same format as the environments of a collection, with `extends` and secret variables.
- `collection`: `load_collection` finds the workspace in the collection folder or in the nearest parent folder, as the Bruno CLI does. `Collection.workspace` holds the environments and the name of the selected one. `Collection::scopes` adds its variables, so the window, the runner, `tern run` and "Copy as cURL" get them with no other change.
- Global variables have the lowest precedence. A collection variable with the same name wins, as in Bruno.
- Scripts: `bru.getGlobalEnvVar`, `setGlobalEnvVar`, `hasGlobalEnvVar`, `deleteGlobalEnvVar`, `getAllGlobalEnvVars` and `deleteAllGlobalEnvVars`. A set with no selected global environment is an error, as for `bru.setEnvVar`. Bruno keeps the value for the run.
- `getAllGlobalEnvVars` in the Bruno CLI also gives its internal name `__name__`. Tern does not.
- The window has a second selector for the global environment when the collection is in a workspace. The environment manager switches between the two lists. Changes of scripts go into the file of the global environment.
- `tern run`: `--global-env <name>`, `--global-env-var <NAME=value>` and `--workspace-path <folder>`, with the names of Bruno. The values of secret variables are hidden in the output and in the reports. The command does not write files. Bruno writes the changes of scripts into them.
- A broken file in the workspace shows in the window. It stops `tern run` only together with `--global-env`.

| Test | What it checks |
|---|---|
| `a_collection_finds_its_workspace` | The nearest parent folder, precedence, `extends`, secret values, and broken files. |
| `scripts_use_global_variables` | Each function, and the error without a global environment. |
| `global_environments_in_a_run` | The three options, hidden values, and the errors. |
| `global_environments_in_the_window` | The selector, the manager, and a change by a script. |
| `variables/global` | Comparison with the Bruno CLI. |

Design of target 2, workspaces:

- The window can have more than one collection open. One of them is active: the tree, the tabs and the environment selector belong to it. A list above the tree selects the active collection.
- Each collection keeps its tabs, responses, environment, runtime variables, filter and run when another collection is active. A request or a run that is in work goes on. Its result appears when the collection is active again. A run stops when its collection closes. The cookies and the preferences are the same for all collections, as in Bruno.
- **Open collection** adds a collection. Before, it replaced the open one. When the collection is open already, Tern makes it active and reads its files again. Tabs with unsaved changes stay.
- **Open collection** on a folder with `workspace.yml` opens all collections of the workspace. The dialog of **New collection** can also make a workspace: a folder with `workspace.yml`, `collections` and `environments`, as in Bruno.
- When a workspace is open, Tern adds each opened or new collection to `workspace.yml`. New collections go into the folder `collections`. **Remove from workspace** removes the entry. The files of the collection stay.
- `workspace.yml` has the format of Bruno. A path is relative to the workspace when it needs two `..` at most, and absolute if not. Unknown fields stay in the file, for example `specs`, `docs` and `remote`.
- All collections of a workspace use its global environments, also when their folder is outside the workspace.
- To close a workspace, to open another one, and to close a collection, there must be no unsaved change in them. Tern shows a message and does nothing if there is one.
- Tern does not download a collection with `remote`, and does not change the order of the list.

| Test | What it checks |
|---|---|
| `a_workspace_file_lists_its_collections` | Reading, adding and removing entries, paths, unknown fields, and a new workspace. |
| `collections_stay_open` | The list, the state of each collection, and closing. |
| `a_run_goes_on_in_the_background` | A run and its changes, while another collection is active. |
| `a_workspace_opens_its_collections` | Open, add, create, remove, a missing folder, and the global environment. |
| `unsaved_changes_keep_a_workspace_open` | The message, and that nothing closes. |

Design of target 3, history and timeline:

- An exchange is one request that Tern sent, together with its response or its error. `runner::Outcome.exchanges` holds the exchanges of one send: the request, and each `bru.sendRequest` and `bru.runRequest` of its scripts. The source of an exchange is the request, a script before it, or a script after it.
- The **Timeline** tab of the response shows the exchanges of the request, the newest first. Each one shows the sent method, URL, headers and body, and the status, time, size, headers and body of the response. When a send fails, the timeline shows below the error.
- **History** opens a window with the exchanges of the active collection, also those of a run. A button opens the request in a tab. **Clear history** removes all entries, and the timeline with them.
- Each collection keeps its last 200 exchanges, with 64 KB of each body at most. They stay in memory only, because headers and bodies hold secret values. Bruno does not document if its history stays after a restart.
- A request that Tern did not send has no entry. Token requests of OAuth 2, single redirects, and the times of DNS and TLS are not in the timeline.
- After a restart, Tern opens the last workspace or the last collections, with the selected environments. The list is in `session.json`, next to `preferences.json`. Open request tabs do not come back. A folder that does not exist shows a message, and Tern removes it from the list.

| Test | What it checks |
|---|---|
| `exchanges_hold_the_requests_of_scripts` | The order, the source, a failed send, and the limit of the body. |
| `the_timeline_shows_each_send` | The tab, the sent request, a failed send, and a rename. |
| `the_history_shows_all_requests_of_a_collection` | A run, the button for the request, clearing, and the limit. |
| `the_last_collections_open_again` | Collections, environments, a workspace, a missing folder, and errors. |

Design of target 4, response examples:

- An example is a saved request together with a response. It is an entry of `examples` in the file of the request, in the format of OpenCollection: `name`, `description`, `request` (`url`, `method`, `headers`, `params`, `body`) and `response` (`status`, `statusText`, `headers`, `body` with `type` and `data`).
- **Examples** next to **History** opens a window with the examples of the active request. It shows the request and the response of each one. Bruno shows them in the tree. The window keeps the tree short.
- **Save as example** in the response asks for a name and adds an example. The request part is the text of the editor, so `{{variables}}` stay as names and their secret values do not go into the file. The response part can hold secret values, so the dialog says that the file keeps the headers and the body.
- **Add example** makes an example from the request with no send, with the status 200 and an empty body.
- An example can be changed (name, description, status and body of the response), duplicated and deleted. A header of the response can be removed, for example a cookie. **Use in request** copies the request part into the editor. Bruno has **Try**, which sends it from a temporary tab.
- Each of these changes is a change of the request. **Save** writes the file, and closing the tab asks first.
- The type of the body comes from the content type: JSON, XML, HTML or text. A binary response and a body of more than 2 MB cannot be an example.
- Only HTTP requests have examples. The YAML reader of Bruno drops the examples of a GraphQL request. Unknown fields of an example stay in the file.

| Test | What it checks |
|---|---|
| `examples_stay_the_same_after_a_save` | Reading and writing, unknown fields, and an example that Bruno wrote. |
| `a_response_becomes_an_example` | The name, the parts, the body types, variables, and a binary response. |
| `examples_can_be_changed` | Add, change, duplicate, delete, use in the request, and Save. |

Design of target 5, code for a request:

- **Code** next to **Examples** opens a window with the code of the active request, a list of languages, and **Copy code**. The window keeps the request of the click, so dynamic variables do not change while it is open. Click **Code** again after a change.
- Languages: JavaScript (fetch), Node.js (axios), Python (requests, http.client), Go, Java, Kotlin (OkHttp), C#, PHP (cURL), Ruby, Rust (reqwest), Swift, PowerShell, HTTPie and Wget. **Copy as cURL** stays as it is. Tern keeps the last selected language until it closes.
- Bruno uses the library httpsnippet, with 39 variants. A test of version 3.0.10 showed wrong code: in JavaScript a quote in a JSON body loses its escape, in PHP `true` becomes `null`, and files are only text. So `engine` has its own templates: one for each language, with one function for a correct text in that language.
- The values are the ones of **Copy as cURL**: variables have their values, and secret variables, missing variables and the OAuth 2 token stay as `{{name}}`. Scripts do not run.
- Basic, Bearer and API key authentication are in the code. For Digest, NTLM, WSSE, AWS, EdgeGrid and OAuth 1 the window says that the code does not have them.
- A multipart body without files is in the code as text with a fixed boundary. For a request with a file, the window says to use **Copy as cURL**.
- Headers with the same name become one header, because many languages keep them in a map.

| Test | What it checks |
|---|---|
| `code_sends_the_same_request` | Python and Ruby run the code, and the server gets the same method, path, headers and body, with quotes, `$`, `#{}` and Unicode. |
| `each_language_has_correct_text` | The code of each language, with a body and without one. |
| `code_keeps_secret_names` | `{{name}}` in a URL, a header, a body and Basic authentication. |
| `the_code_window_shows_and_copies_code` | The button, the languages, the messages and the clipboard. |

Design of target 6, preview:

- The Body tab shows an image in place of text: PNG, JPEG, GIF (the first picture), WebP and ICO. The size in pixels is above it. The first bytes of the body select the format, and the content type must not name another type. An image of more than 16384 pixels on a side, or that needs more than 256 MB, shows an error. The Raw tab and **Save response** stay as they are.
- egui cannot draw HTML. A web view would add a second window system to Tern. So **Open in browser** writes the page to a file in the temporary folder of the user and opens it in the default browser. There is one file, and the next page replaces it. The button shows for HTML and SVG.
- The page is in a frame with the attribute `sandbox="allow-scripts"`. Its scripts run, but they cannot read files or cookies of the browser, and they cannot open other windows. Relative links use the address of the response.
- `bru.visualize` is a part of this target. It was not in the plan (section 15.3) because a run does not need it, but the preview makes it small, and the import of Postman collections (target 7) needs it for `pm.visualizer.set`.
- `bru.visualize("table", ...)` with the provider `ag-grid` or `react-table` shows a table in the new tab **Visualize** of the response. Tern draws it with its own table: no filters, no sorting, no cell functions, and 500 rows at most. `bru.visualize("html", ...)` with `content`, or with a Handlebars `template` and `data`, shows a button that opens the page in the browser. `bru.clearVisualizations()` removes all.
- Handlebars 4.7.10, the version of Bruno, is in the library file of the scripts. Only the safe options work without `dangerouslyAllowAllOptions`, as in Bruno.
- `tern run` and a run in the window ignore the visualizations. PDF, audio and video have no preview. Save the response to open them.

| Test | What it checks |
|---|---|
| `an_image_shows_in_the_body` | The formats, a large image, a broken image, and text that looks like an image. |
| `a_page_opens_in_the_browser` | The file, the frame, the address, and the error for the file. |
| `scripts_make_visualizations` | Tables, HTML, templates, options, the errors, and clearing. |
| `visualizations_show_in_the_response` | The tab, a table, columns, the limit, and a wrong table. |

Design of target 7, import of Postman and Insomnia:

- The converters are the ones of Bruno: `@usebruno/converters` 0.26.0 (MIT license), with its translation of Postman scripts. They run in QuickJS, without access to files or to the network. So the result is the same as in Bruno. Targets 8 and 9 use the same package.
- New crate `convert`: `convert(text)` finds the type of the file and returns the collection, the environments and a list of notes. `crates/convert/libraries` builds `vendor/converters.js`. The parts that the import does not need are not in the file.
- Types: Postman collections 2.0 and 2.1, Postman environments, Insomnia exports of version 4 (JSON) and version 5 (YAML).
- The notes name the parts that are not in the result: script functions and packages that Tern does not have, and the parts of an Insomnia file that the converter of Bruno drops. Bruno drops these parts of Insomnia without a message.
- The bundle uses the source files of the converters, and the authentication writer of `@usebruno/filestore` 0.15.0, as the Bruno CLI does. The authentication writer of the converters loses `akamai-edgegrid`.
- The translation of one script needs about 20 ms. So the window converts in the background, with **Cancel**. A conversion stops after 5 minutes, or when it needs more than 512 MB of memory.
- `collection`: the module `bundle.rs` writes a collection in one document as a folder with one file for each request. File names follow the rules of Tern. When a file cannot be written, Tern deletes the new folder.
- A file name has 60 letters at most, because the name of a Postman request can be a long URL. The names `folder.yml`, `opencollection.yml` and `environments` are not used for an item, because Tern does not read them as items.
- The window: **Import files** in the dialog of **New collection**. It takes more than one file. Collections come first. The environments then go into the active collection. The values of secret variables go into the keychain.
- `tern import postman|insomnia --source <file> --output <folder>`, with `--collection-name` and `--env` of the Bruno CLI. The content of the file selects the converter. The command does not write the values of secret variables, as in Bruno. It does not read a URL.

| Test | What it checks |
|---|---|
| `postman_collections`, `postman_environments`, `insomnia_exports` | The result and the notes for each type. |
| `files_that_are_not_valid` | Other files, and the time limit. |
| `a_document_becomes_a_folder` | Files, names, order, environments, secret values, and no folder after an error. |
| `files_are_imported_in_the_window` | The button, more than one file, a workspace, the notes, and the errors. |
| `an_import_runs_in_the_terminal` | The options, the errors, and a run of the imported requests against a test server. |

Design of target 8, import of OpenAPI and WSDL:

- The same button, **Import files**, and the same command, `tern import`, read OpenAPI 3.0 and 3.1, Swagger 2.0 (JSON or YAML), and WSDL. The converters are the ones of Bruno, in the same bundle. Each server of an OpenAPI file becomes an environment with `baseUrl`.
- A specification can have more than one file. An OpenAPI file points to other files with `$ref`, and a WSDL file to schemas with `schemaLocation`. Tern reads files in the folder of the specification, and `.xsd` and `.wsdl` files in all local folders, as Bruno does. The limit is 10 MB for each file. It reads no URL.
- A note names each file that Tern did not read. That part of the specification is then empty.
- A date in a YAML file stays a text. Bruno writes `{}` for it in an example.
- Bruno uses a package to follow `$ref`. It needs the class `URL`, which QuickJS does not have. Tern has its own module, `files.js`, for it.
- `tern import openapi` has the options `--group-by tags|path`, `--auth-placement request|collection` and `--request-name-source summary|operationId|description|path` of the Bruno CLI. The window uses the first value of each option.

| Test | What it checks |
|---|---|
| `openapi_files`, `swagger_files`, `wsdl_files` | The requests, the environments, the options, and the notes. |
| `a_specification_can_have_more_files` | Files in the folder, files that point to files, circles, and the files that Tern does not read. |
| `an_import_runs_in_the_terminal` | The options, and a run of the imported requests. |

Design of target 9, export:

- **Export** next to **Settings** of the collection has two entries: **OpenCollection file** and **Postman file**. The Bruno CLI has no export, so `tern` has none.
- Tern exports the saved files. A note tells when an open tab has unsaved changes, and names each file that Tern cannot read.
- `bundle.rs` makes one document of the folder, in the format of the Bruno export: `bundled: true`, the requests in `items`, the environments in `config.environments`, and each `.js` file as an item of type `script`. Unknown fields stay. Bruno drops them.
- The values of secret variables are not in the file. The values of `.env` are not in the file. Files that a request sends, certificates and global environments are also not in the file.
- **Import files** and `tern import` also read an OpenCollection file. So an export can go back into a folder. The name of a script file cannot point outside the folder.
- An OpenCollection file cannot go into a folder of a collection, because Tern and Bruno would read it as a request.
- The Postman export uses the converters of Bruno, in the same bundle: collection format 2.1, with the scripts translated to `pm`. It runs in the background, with **Cancel**.
- Postman has no place for some parts, and Bruno drops them without a message. The notes name them: gRPC and WebSocket requests, script files, environments, headers and variables of folders, headers of the collection, variables, actions and assertions of requests, WSSE, files as a body, and script functions that Postman does not have.
- The build corrects three errors of the converter. A disabled query parameter becomes active in Postman. A URL with `https://` in its query becomes empty. `res.body` becomes `pm.response.body`, which Postman does not have.
- The names of the folders on the disk are not in the file, as in Bruno. So a path in `require()` can be wrong after an import.

| Test | What it checks |
|---|---|
| `a_folder_becomes_a_document` | Order, folders, script files, unknown fields, no secret values, and the same files after an import. |
| `opencollection_files` | The import of one file, and a file that is only a part of a collection. |
| `a_collection_for_postman` | Requests, scripts, parameters, URLs, and the notes. |
| `a_collection_is_exported_in_the_window` | The two entries, the notes, unsaved changes, **Cancel**, and the errors. |

### 15.11 Version 2.0: other protocols and systems

| No | Branch | Target | Status |
|---|---|---|---|
| 1 | `feature/convert-bru` | Convert a `.bru` collection to an OpenCollection folder. | Done |
| 1b | `feature/real-bru` | Correct the faults that large public `.bru` collections show. | Done |
| 1c | `feature/full-test` | Test the full application as a user does it, and correct the faults. | Done |
| 2 | `feature/websocket` | WebSocket requests: connect, send messages, and show the messages. | Open |
| 3 | `feature/grpc` | gRPC: unary calls, `.proto` files, server reflection, metadata and authentication. | Open |
| 4 | `feature/grpc-streams` | gRPC: client, server and bidirectional streams, and the scripts of a call. | Open |
| 5 | `feature/platforms` | Windows and Linux: build, tests and packages. | Open |

The design of each target is written before its code starts. Targets 2 to 5 have only their decisions here. The Bruno CLI 4.4.0, the packages in it, and docs.usebruno.com, read on 2027-01-02, are the reference.

Design of target 1, conversion of `.bru` collections:

- Tern does not read and write `.bru` files in place. Bruno marks the format as deprecated, supports it until January 2028, and has **Migrate to YML** in its app. A second format would be in each part of Tern that reads or writes a file.
- **Open collection** on a folder with `bruno.json` asks: **Convert to YAML** or **Cancel**. The user selects the folder for the new collection, and Tern opens it. `tern import bru --source <folder> --output <folder>` does the same.
- Bruno removes the old files. Tern makes a new folder and does not change the old one, so nothing is lost after an error.
- The converter is the one of Bruno: `@usebruno/filestore` 0.15.0, with its `.bru` parser `@usebruno/lang` 0.42.0. `crates/convert/libraries` has both packages already. The parser adds 0.3 MB to the bundle. It starts only for a `.bru` folder.
- Each `.bru` file becomes a `.yml` file with the same name in the same folder. `bruno.json` and `collection.bru` become `opencollection.yml`. The old format of the proxy in `bruno.json` becomes the new one. Bruno loses it.
- Tern copies all other files, for example `.js` files, certificates, files of a body and `.env`, because requests point to them. It does not copy `.git` and `node_modules`. It does not copy the entries of `ignore`, links to folders, and `.yml` files, because Bruno and Tern would read them as requests. A note names these. Folders keep their names, so the paths in scripts stay correct.
- A `.bru` file has the names of secret variables and no values. A note says that the values must be set again. A note names each file that has an error, and the other files are converted.
- A `.bru` request without the setting `encodeUrl` sends its URL without encoding. The YAML writer of Bruno makes `true` from it, which changes the request. Tern writes `false`.
- A note names the files that contain the name of a `.bru` file, for example in `bru.runRequest`. Tern does not change scripts.
- Measured in QuickJS: the parser needs 0.9 s to start and 7.5 ms for each file. So 1,000 requests need about 8 s, in the background, with **Cancel**.
- Measured with the 112 files of `parity/collection`: after YAML, `.bru` and YAML again, 98 files are the same. In 10 files, only empty or default values are new. 2 files lose spaces at the start of a header value, because `.bru` cannot hold them. In 2 files only the order is different, because `.bru` writes disabled entries last.

| Test | What it checks |
|---|---|
| `a_bru_folder_is_converted` | Requests, folders, environments, other files, ignored folders, and no change in the old folder. |
| `broken_bru_folders` | The errors for a folder without `bruno.json`, or with a broken one. |
| `a_bru_collection_opens_in_the_window` | The question, the new folder, **Cancel**, and the notes. |
| `an_import_runs_in_the_terminal` | `tern import bru`, and a run of the converted requests. |

Decisions for target 2, WebSocket:

- Library: `tungstenite`. It works without an async runtime, as the rest of Tern.
- The request has a URL, headers, authentication, and a list of messages (text, JSON or XML). The response shows the messages in both directions with their times. **Connect**, **Disconnect** and **Send message** control the connection.
- Subprotocols come from the header `Sec-WebSocket-Protocol`. Timeout, keep alive, certificates and the proxy use the settings that exist.
- A run does not send WebSocket requests. The Bruno CLI has no WebSocket client.

Decisions for targets 3 and 4, gRPC:

- Libraries: `tonic` for the calls, `prost-reflect` for messages without generated code, and `protox` for `.proto` files. `tokio` is in the program already, through `reqwest`. The runtime stays in the thread of the call.
- The methods come from server reflection, or from the `.proto` files and import paths in `config.protobuf` and in the request.
- Messages are JSON. Metadata and Basic, Bearer and API key authentication are as in Bruno.
- The scripts have four moments: before the start of the call, before a message, after a message, and after the end.
- A run skips gRPC requests, and the output says so. Bruno does the same. Now, a run shows them as an error.

Decisions for target 5, Windows and Linux:

- Places that are only for macOS: the folder for the preferences, `bundle.sh`, the store for secret values, and tests that use `/usr/bin/openssl`, `sh` and Unix file permissions.
- The tests must run in CI on `windows-latest` and `ubuntu-latest`. The agent cannot change `.github/workflows`, so the owner adds the two systems.
- The target starts only when CI runs on the three systems. Without a test on the system, a build is not a supported system.

Findings for target 1b, from a test with public collections (CyberArk, Stripe, Readwise, and the test collections of Bruno). Bruno CLI 4.4.0 sent the `.bru` files and Tern sent the converted files, to a local server:

| No | Fault in Tern | Correction |
|---|---|---|
| 1 | An environment value `200_3` without quotes became `2003`. | `_` is not part of a number. This is a rule of YAML 1.2. |
| 2 | `007` became `7.0`, and `1e3` became `1000.0`. | `7` and `1000`, as in Bruno. |
| 3 | A number of 23 digits without quotes stopped the run. | It is text, with all its digits. Bruno rounds it. |
| 4 | A JSON body that is not valid was not sent. | Tern sends the text as it is, and writes a warning in the console. Bruno sends one quoted text, which a server cannot use. |
| 5 | A multipart body with a `Content-Type` header of the user had two headers. | One header, with the boundary. The header `application/x-www-form-urlencoded` makes a form of text fields. Other types become `multipart/form-data`. |
| 6 | A `.bru` file of 690 KB was not converted. | The converter takes the text blocks out before the parser runs, and puts them back after it. |
| 7 | 549 files needed 43 s. | 6 s, by the same change. |
| 8 | The order was by `seq`, with folders and requests together and capitals first. | The order of Bruno: folders first, then requests. Names without case. **Move up** and **Move down** change places in the same group. |
| 9 | White space at the end of a JSON body, and the line of a removed comment, stayed. | Tern removes them. |
| 10 | The query `?name` became `?name=`. | Tern keeps `?name`. |

Differences that stay: a path parameter without a value is empty in Tern, and stays `:name` in Bruno. A multipart body with the header `application/json` is a JSON list in Bruno.

Findings of the full test (target 1c, branch `feature/full-test`). The test sent 212 unusual requests and scripts with Tern and with the Bruno CLI 4.4.0, imported 274 public files, saved and exported all their requests, used public sign-in and TLS test servers, and used the window with large and broken responses:

| No | Fault in Tern | Correction |
|---|---|---|
| 1 | A JSON response of about 10 MB stopped `tern run` with a crash when the request had a script or a test. The window lost the response. | The memory limit of a script is 64 MB plus 32 times the size of the bodies. A full memory is a script error. |
| 2 | Responses with `gzip`, `deflate` or `br` were not readable. | Tern accepts and reads the three formats. |
| 3 | The character set of a response was ignored. | Tern uses the `charset` of the content type, and a byte order mark. |
| 4 | A header value with other characters than ASCII, or with a line end, stopped the request. | Latin-1 as in Bruno, UTF-8 for other characters. Line ends are removed. |
| 5 | A header row without a name stopped the request. | The row is ignored. |
| 6 | Multipart names such as `prénom` were sent as `name*=`, which most servers do not read. | The name is sent as UTF-8, as browsers and Bruno do. |
| 7 | The path parameter in `Users(':id')` was not replaced. | It is replaced, by the rules of Bruno for OData. |
| 8 | A status text such as `200 Fine` became `200 OK`. | Tern shows the text of the server. |
| 9 | `bru.setGlobalEnvVar` without a selected global environment stopped the request. | The value is for the current request, and for the next requests of a run. Tern does not save it. |
| 10 | Scripts had no `setTimeout` and `clearTimeout`. | They have both. Tern waits for the timers, 60 seconds at most in total. |
| 11 | `console.log` stopped the script for a BigInt or a circular object. `undefined` was empty and an error was `{}`. | It shows all values. |
| 12 | **Save** wrote over a file that another program changed, for example after `git pull`. | Tern does not save, and says why. After **Open collection** on the same folder, the next save writes the file. |

Differences that stay: Tern does not send `Authorization` to another host after a redirect. Too many redirects and a missing body file are errors. `auth-int` of Digest is not supported. `bru.setVar` with a circular object is an error.
