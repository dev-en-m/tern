<img src="crates/app/assets/icon.svg" alt="Tern icon" width="96">

# Tern

[![CI](https://github.com/dev-en-m/tern/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/dev-en-m/tern/actions/workflows/ci.yml)

A small macOS desktop HTTP client for [OpenCollection](https://github.com/opencollection-dev/opencollection) YAML collections, the default file format of [Bruno](https://www.usebruno.com/) 3.1 and later. Written in Rust with [egui](https://github.com/emilk/egui).

![Tern selects a request, selects the httpbin environment, sends the request, and shows the formatted JSON response](docs/demo.gif)

![Tern with the demo collection open: the request tree, the params editor, and a formatted JSON response, with the httpbin environment selected and three request tabs open](docs/screenshot.png)

## Features

- Open a collection folder. Folders and requests show as a tree, in `seq` order.
- Keep more than one collection open. A list above the tree selects the active one. Each collection keeps its tabs, environment, runtime variables, and run. **Open collection** on a folder that is open already reads its files again.
- Workspaces: **Open collection** on a folder with a `workspace.yml` opens all its collections. **New collection** can also create a workspace. While a workspace is open, Tern adds each opened or new collection to `workspace.yml`. **Remove from workspace** keeps the files of the collection. The format is the one of Bruno.
- Create collections, folders, and requests. File names are slugs of the name (`Create User` → `create-user.yml`).
- Edit method, URL, query and path parameters, and headers. Each parameter and header can be disabled.
- Bodies: JSON (checked before it is sent), text, XML, SPARQL, form URL-encoded, multipart (text and files), and a file. When a request has a list of body variants, the Body tab selects the one to send.
- GraphQL requests: a query and its variables. Select "GraphQL request" in the **New request** dialog.
- Authentication: Basic, Digest, NTLM, WSSE, AWS Signature 4, Akamai EdgeGrid, OAuth 1, Bearer, API key (in a header or in the query string), and OAuth 2.
- OAuth 1: HMAC, RSA and PLAINTEXT signatures, in the header, the query or a form body. Tern signs with a token that you have. It does not do the sign-in steps that give a token.
- AWS Signature 4: enter the keys, or the name of a profile in `~/.aws/credentials` or `~/.aws/config`. Tern does not follow a redirect of a request that has an AWS, EdgeGrid or OAuth 1 signature. It shows the redirect response.
- OAuth 2 with the authorization code flow (with PKCE), the client credentials flow, the password flow, and the implicit flow. Tern gets a token before a send when it has none, and refreshes an expired token. The Auth tab shows the token state, with **Get token** and **Clear token**. Tokens stay in memory until Tern closes.
- OAuth 2 authorization code and implicit: **Get token** opens the system browser and waits up to 3 minutes for the sign-in. The callback URL must be a local address with a port, for example `http://localhost:9876/callback`. Register the same URL with the provider. A send and a run use the token or refresh it, but they never open a browser. The implicit flow has no refresh, so select **Get token** again when the token expires.
- Server-sent events: when the response has the type `text/event-stream`, the window shows the text while it arrives. **Stop** ends the stream, and the scripts and tests then run. A run ends each stream after the timeout of the request and keeps the text.
- `auth: inherit`: the request uses the auth of the nearest folder that has one, else the auth of the collection. The Auth tab shows the source.
- Inherited headers: a request gets the headers of the collection and of its folders. The nearest level wins. The Headers tab shows each inherited header with its source.
- Environments from `environments/*.yml`, and an environment selector. "No environment" is a valid selection.
- Environment manager: **Environments** in the toolbar. Create, rename, copy, and delete environments. Add, change, disable, and remove variables, and mark a variable as secret.
- Global environments: when a parent folder of the collection has a `workspace.yml`, the toolbar has a second selector for the environments in `environments/*.yml` of the workspace. The environment manager edits both lists.
- Secret variables: Tern keeps their values in the macOS keychain, not in the `.yml` file.
- `{{variables}}` in the URL, parameters, headers, body, and authentication. The order of precedence is the order of Bruno: runtime, request, folder, environment, collection, global environment. A warning names the variables that have no value.
- Process environment variables from the `.env` file at the root of the collection, as `{{process.env.NAME}}`.
- Dynamic variables, for example `{{$guid}}`, `{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`, and `{{$randomFirstName}}`. All variables of Bruno have a value. The word lists come from [Faker](https://fakerjs.dev/) (MIT license).
- Runtime variables: scripts set them, and they stay until Tern closes. The **Runtime variables** panel shows them and can clear them.
- Scripts: `before-request` and `after-response` scripts at the collection, folder, and request level, in the Bruno order (sandwich or sequential). Scripts can use `await`, `bru.getVar`, `bru.setVar`, `bru.getEnvVar`, `bru.setEnvVar`, `bru.setCollectionVar`, `bru.getProcessEnv`, `bru.interpolate`, `bru.sleep`, `req`, `res`, and `console`. `req` and `res` have the functions of Bruno, for example `req.getPath()`, `req.deleteHeader()`, `req.setTimeout()`, `res.getSize()`, and `res('orders.items.id')`. Variables keep their type, for example a number. Scripts can also check, list, and delete them, for example with `bru.hasVar()`, `bru.getAllEnvVars()`, and `bru.deleteCollectionVar()`. `bru.getGlobalEnvVar()` and the similar functions use the global environment. In a run, `bru.runner.skipRequest()`, `bru.runner.stopExecution()`, and `bru.runner.setNextRequest()` control the order of the requests. `req.onFail()` runs a function when the server gives no response. `bru.sendRequest()` sends a request, `bru.runRequest()` runs a request of the collection, and `bru.cookies` reads and changes the cookies. The output shows in the Console tab of the response.
- Editors for all parts of a request: variables, "after the response" variables, scripts, assertions, tests, docs (Markdown text), and tags.
- Settings of a collection and of a folder: headers, auth, variables, scripts, tests, docs, and request settings. Use the **Settings** button next to the name of the collection, or **Settings** in the menu of a folder.
- Proxy and client certificates: change them in the settings of the collection.
- Request settings in a Settings tab: timeout, follow redirects, maximum number of redirects, and "Encode URL". A request without a value uses the value of the nearest folder, then of the collection. The tab shows the source of each inherited value.
- Cookie store: Tern keeps the cookies of each response and sends them back. The "Cookies" button shows and deletes them.
- Filter for the request tree, and a search in the response (<kbd>⌘</kbd> <kbd>F</kbd>).
- Response: status, time, size, formatted JSON with colors, headers, cookies, raw response, and "Save response".
- Timeline: a tab of the response with each send of the request. It shows the sent method, URL, headers and body, and the response. It also shows the requests that the scripts send. When a send fails, the timeline shows below the error.
- Preview: the Body tab shows PNG, JPEG, GIF, WebP and ICO images. **Open in browser** opens an HTML or SVG response in the default browser. Its scripts run in a sandbox, without access to files or to the cookies of the browser.
- Visualizations: `bru.visualize()` shows a table in the **Visualize** tab, or opens HTML or a Handlebars template in the browser.
- Import: **New collection** → **Import files** reads OpenCollection files, Postman collections (2.0 and 2.1), Postman environments, Insomnia exports (version 4 and 5), OpenAPI 3.0 and 3.1, Swagger 2.0, and WSDL. Postman scripts are translated to the functions of Bruno. The converters are the ones of [Bruno](https://github.com/usebruno/bruno) (MIT license). A note names each part that is not imported.
- `.bru` collections: **Open collection** asks to convert the collection to YAML. Tern makes a new folder and does not change the old one. Files keep their names. Notes name the files that were not converted, and the secret variables that need a value.
- Export: **Export**, next to the name of the collection, makes one file of it: an **OpenCollection file**, or a **Postman file** (format 2.1, with the scripts translated to the functions of Postman). Bruno and Tern can import both. A note names each part that is not in the file.
- Examples: **Save as example** in the response saves the request and the response in the file of the request, in the format of Bruno. **Examples** next to **History** shows, changes, duplicates and deletes them, and copies the request of an example into the editor. The window can also make an example without a send.
- History: the **History** button shows the last 200 sent requests of the active collection, also those of a run. **Open request** opens the request in a tab.
- After a restart, Tern opens the last workspace or the last collections, with the selected environments.
- Tabs: each request opens in its own tab, with its own edit copy, unsaved-changes dot (•), and response. When you close a tab with unsaved changes, Tern asks: save, discard, or cancel.
- Duplicate, move, rename and delete requests and folders: secondary-click an item in the tree. Rename changes the name and the file name. Delete asks for confirmation first. Open tabs follow a rename, a move or a delete.
- Parent environments (`extends`): an environment also uses the variables of its parent, and the nearest value wins. Select the parent in the environment manager.
- Prompt variables: `{{?Name}}` asks for a value before each send. Tern does not keep the value. A run skips such a request.
- Actions from Bruno ("Post response" variables): each `set-variable` action writes a runtime variable from an expression, for example `res.body.token`. An error in an action shows in the response.
- Assertions from `runtime.assertions`, with all operators of Bruno. The left side is a JavaScript expression, for example `res.status`, `res.responseTime`, `res.body.items[0].id`, `res.body.items.length`, or `res.headers.content-type`.
- Test scripts (`type: tests`) at the collection, folder, and request level, with `test()`, and `expect` and `assert` from [Chai](https://www.chaijs.com/) 4.5. Tests can be `async`. Other scripts can also use `test()`.
- Modules in scripts: `require()` loads a file of the collection, or `ajv`, `ajv-formats`, `atob`, `axios`, `btoa`, `buffer`, `chai`, `crypto-js`, `jsonwebtoken`, `moment`, `nanoid`, `path`, `tv4` and `uuid`. `expect` also has `json`, `jsonBody` and `jsonSchema`.
- The Tests tab of the response shows the results of the assertions and the tests.
- Runner: **Run collection** in the toolbar, or **Run folder** in the menu of a folder. Tern sends the saved requests in `seq` order on a background thread and shows a table with name, status, time, and test results. Scripts run, and runtime variables carry to the next request. **Stop** ends the run after the current request.
- Import cURL: in the **New request** dialog or in the menu of a folder. Paste a command, and Tern makes a request from it. Tern never runs the text and never reads a file from it (`-d @file`). The dialog lists the options that Tern ignores.
- **Copy as cURL**, next to **Send**: copies the request with the values of the variables. Secret variables, variables with no value, and the OAuth 2 token stay as `{{name}}`. Scripts do not run, so a change from a `before-request` script is not in the command. The proxy, the certificates, a WSSE header, an EdgeGrid or OAuth 1 signature, and the keys of an AWS profile are not in the command.
- **Code**, next to **Examples**: shows the request as code for JavaScript, Node.js, Python, Go, Java, Kotlin, C#, PHP, Ruby, Rust, Swift, PowerShell, HTTPie or Wget, with **Copy code**. Secret variables, variables with no value, and the OAuth 2 token stay as `{{name}}`. Scripts do not run. The code has no Digest, NTLM, WSSE, AWS, EdgeGrid or OAuth 1 authentication, and no files.
- Command line: `tern run` sends the saved requests in the terminal or in CI, with JUnit, JSON and HTML reports. It can select requests by tag, repeat a run with a data file, and run the iterations in parallel. See [Command line](#command-line).
- Keyboard: <kbd>⌘</kbd> <kbd>S</kbd> saves, <kbd>⌘</kbd> <kbd>Enter</kbd> sends.
- Proxy: from `config.proxy` in `opencollection.yml` (HTTP, HTTPS, and SOCKS, with a password and `bypassProxy`), or the system proxy. OAuth 2 token requests use it also.
- Client certificates: from `config.clientCertificates`, as PEM files or a PKCS 12 file (`.p12`, `.pfx`). `passphrase` opens an encrypted key or a PKCS 12 file. Paths start at the collection folder.
- Preferences (<kbd>⌘</kbd> <kbd>,</kbd>): a custom CA certificate, and a switch for the TLS certificate checks. Another switch turns the cookie store off. Tern keeps the preferences in `~/Library/Application Support/Tern`, not in the collection. The window shows a warning while the checks are off.
- Saves are atomic, and fields that Tern does not know stay in the file.
- Requests run on a background thread, so the window does not freeze.

## Not supported

Tern opens files with these items without an error and keeps them when it saves. The window shows a "not supported" message.

- Secret values that Bruno keeps. Bruno and Tern use different stores, so enter each secret value in Tern one time.
- External secret providers.
- Inherited auth of a type that Tern does not support. Tern shows a message and does not send the request.
- The callback address of Bruno (`https://oauth.usebruno.com/callback`), because it opens Bruno. Use a local address.
- NTLM with extended protection (channel binding), and Kerberos.
- AWS profiles that use a role, SSO, or another program for the keys.
- The Node.js modules, for example `require("fs")`, and npm packages that are not in the list above. A script that uses them shows an error.
- The client certificates of an environment, and actions with a type or phase other than `set-variable` after the response. The window and `tern run` show a warning when a request has one of them.
- Examples of binary responses, of responses with more than 2 MB, and of GraphQL requests.
- The preview of PDF, audio and video. Save the response to open them.
- Filters, sorting and cell functions in the tables of `bru.visualize()`.
- Import of a URL. Download the file first. A specification can point to other local files, but not to URLs.
- Import of these parts of an Insomnia export: authentication other than Basic and Bearer, scripts, template tags, files of a body, and the settings of a folder.
- Export of these parts to Postman: environments, gRPC and WebSocket requests, script files, headers and variables of folders, headers of the collection, and the variables, actions and assertions of requests. Postman has no place for them in a collection file.
- The names of the folders on the disk are not in an exported file. After an import, look at the paths that scripts load with `require()`.
- Workspace entries with a `remote` whose folder does not exist: Tern does not download them.
- gRPC and WebSocket requests, and the schema of a GraphQL server.
- Editing of `.bru` files. Tern converts a `.bru` collection to YAML in a new folder.
- Windows and Linux.

## Security

> [!WARNING]
> Tern keeps the values of variables that are not secret, the auth fields, the password of the proxy, and the passphrases of certificates, as plain text in the `.yml` files, as Bruno does. Do not commit real secrets to Git.

- Mark a variable as **Secret** in the environment editor. Tern keeps its value in the macOS keychain (service `Tern`) and removes the value from the file.
- In the window, `bru.setCollectionVar` and `bru.deleteCollectionVar` change `opencollection.yml`.
- `bru.setEnvVar` on a secret variable writes the value to the keychain, never to the file.
- Cookies stay in memory only. They are lost when you close Tern. The "Cookies" button next to "Preferences" shows and deletes them.
- The history and the timeline show headers and bodies with their secret values. They stay in memory only, with 64 KB of each body at most. **Clear history** removes them.
- An exported file has no values of secret variables and no values of `.env`. It has all other text of the collection, for example a token in the auth fields or in an example. Look at the file before you share it.
- An import reads other files only for a specification: files in its folder, and `.xsd` and `.wsdl` files in other folders.
- An import does not run the scripts of a file. They run when you send a request. Look at the scripts of a collection from another person before you send its requests.
- **Open in browser** writes the page to the file `tern-preview.html` in the temporary folder of your user. The next page replaces it.
- An example keeps the headers and the body of a response as plain text in the `.yml` file. They can hold secret values. Remove them, for example a `set-cookie` header, before you save the request.
- OAuth 2 tokens stay in memory only. Tern gets a new token after a restart.
- Scripts run in an embedded JavaScript engine (QuickJS) with no direct access to the file system or the network. Through Tern, a script can load files of the collection, send requests to any address, and read and change the cookies. A script stops after 5 seconds, without the time of `bru.sleep` and of its requests, and can use at most 64 MB of memory.
- A script can read and change the request, the variables, and the environment. Open only collections that you trust.

## Build

You need [Rust](https://rustup.rs/) (stable) on macOS.

```sh
cargo run -p app --release
```

To make an app for the Applications folder:

```sh
crates/app/bundle.sh
```

The script writes `target/release/Tern.app` (about 23 MB). Move it into **Applications**. The app has a local signature only, not one from Apple. It opens on the Mac that built it, but macOS blocks a downloaded copy on another Mac.

To try it, click **Open collection** and select the folder `examples/demo`. Then select the environment **httpbin** in the toolbar. The demo has 17 ready requests to [httpbin.org](https://httpbin.org): query and path params, headers, five body types, Basic, Bearer, and API key auth, cookies, a 404, and an HTML page.

The **Scripts** folder shows a secret and two scripts. **Log in with a secret** sends the secret variable `password`: click **Edit secrets** and enter a value one time. Its script sets the runtime variable `token`. **Use the token** adds the token in a header with a script, and checks the response with two assertions and a test.

## Command line

`tern run` sends the requests of a collection, a folder, or one request, in the same order as the window. It needs no window.

```sh
cargo install --path crates/cli
tern run examples/demo --env httpbin --env-var password=demo
tern run examples/demo scripts --env httpbin --reporter-junit report.xml
```

| Option | Meaning |
|---|---|
| `--env <name>` | Use this environment. |
| `--env-file <file>` | Use the environment in this file. It can be outside the collection. With `--env` also, the variables of `--env` win. |
| `--env-var <NAME=value>` | Replace one environment variable. Can be used more than once. |
| `--global-env <name>` | Use this global environment of the workspace. Tern looks for `workspace.yml` in the parent folders of the collection. |
| `--global-env-var <NAME=value>` | Replace one global variable. Can be used more than once. |
| `--workspace-path <folder>` | Use the workspace in this folder. |
| `--tags <a,b>` | Run only the requests with one of these tags. A request also has the tags of its folders. |
| `--exclude-tags <a,b>` | Do not run the requests with one of these tags. |
| `--tests-only` | Run only the requests with a test or an active assertion. |
| `--iteration-count <n>` | Run the requests this number of times. |
| `--csv-file-path <file>` | Run the requests one time for each row. The columns are variables, and `bru.runner.iterationData` gives them to scripts. |
| `--json-file-path <file>` | The same, with a JSON list of objects. |
| `--parallel` | Run the iterations at the same time, 16 at most. Each iteration has its own variables and cookies. |
| `--bail` | Stop after the first failure. |
| `--delay <ms>` | Wait between requests. |
| `--cacert <file>` | Trust the CA certificates in this PEM file. |
| `--insecure` | Do not check TLS certificates. |
| `--disable-cookies` | Do not store and send cookies between the requests of the run. |
| `--reporter-junit <file>` | Write a JUnit report. |
| `--reporter-json <file>` | Write a JSON report, with the requests and the responses. |
| `--reporter-html <file>` | Write an HTML report, with the requests and the responses. |
| `--reporter-skip-all-headers` | Leave the headers out of the JSON and HTML reports. |
| `--reporter-skip-headers <a,b>` | Leave these headers out. |
| `--reporter-skip-request-body`, `--reporter-skip-response-body` | Leave the request bodies or the response bodies out. |
| `--reporter-skip-body` | Leave all bodies out. |

| Exit code | Meaning |
|---|---|
| 0 | All requests, scripts, assertions, and tests pass. |
| 1 | One of them fails, or Tern supports none of the requests. |
| 2 | The arguments or the collection are not valid. |

- The reports hide the values of secret variables and of login headers, for example `Authorization` and `Cookie`. Other secret data in a body or a URL, for example a new token in a response, stays visible. Use the `--reporter-skip` options for such requests.
- An HTTP status such as 404 is not a failure. Add an assertion to check the status.
- Tern skips the requests that it does not support, for example gRPC. They do not fail the run.
- The command cannot sign in with a browser. A request with the OAuth 2 authorization code flow or implicit flow fails.
- The command never writes into the collection. `bru.setEnvVar`, `bru.setGlobalEnvVar` and `bru.setCollectionVar` change the value for the run only.
- The value of a secret variable comes from `--env-var` or `--global-env-var`, or from the macOS keychain. macOS can ask for permission the first time.
- The output and the reports show `***` in place of the value of a secret variable. Mark the variable as secret in the environment. In the output, Tern does not hide other values.

`tern import` makes a collection from a `.bru` folder, or from an OpenCollection, Postman, Insomnia, OpenAPI, Swagger or WSDL file. It writes the same content as `bru import`, which does not read `.bru` folders and OpenCollection files. It does not write the values of secret variables.

```sh
tern import postman --source shop.json --output ~/collections --env stage.json
tern import openapi --source api.yml --output ~/collections --group-by path
tern import bru --source ~/old/shop --output ~/collections
```

| Option | Meaning |
|---|---|
| `--source <file or folder>` | Import this file, or this folder with `bruno.json`. |
| `--output <folder>` | Create the folder of the collection in this folder. |
| `--collection-name <name>` | Use this name for the collection. |
| `--env <file>` | Import this Postman environment too. Can be used more than once. |
| `--group-by <tags or path>` | Make the folders from the tags or from the paths (OpenAPI). The default is `tags`. |
| `--auth-placement <request or collection>` | Write the authentication to each request or to the collection (OpenAPI). The default is `request`. |
| `--request-name-source <field>` | Name the requests after `summary`, `operationId`, `description` or `path` (OpenAPI). The default is `summary`. |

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
| `crates/engine` | Builds and sends one request with the blocking `reqwest` client. No async runtime. Dynamic variables and OAuth 2 tokens. |
| `crates/script` | Runs scripts, tests, and assertions with QuickJS (`rquickjs`), with a time limit and a memory limit. Includes Chai (MIT license). |
| `crates/runner` | Runs one request with its scripts and tests, or a list of requests. The window and the command line use it. |
| `crates/convert` | Converts `.bru` folders, imports OpenCollection, Postman, Insomnia, OpenAPI and WSDL files, and exports to Postman. The converters of Bruno (MIT license) run in QuickJS. `bun build.js` in `crates/convert/libraries` builds them. |
| `crates/cli` | The `tern` command. |
| `crates/app` | The `egui` desktop application. Tested with `egui_kittest`. |

## Compatibility

- OpenCollection specification version `1.0.0`.
- Tested with collections in the format of Bruno 3.1 and later, including two public collections from GitHub. One of them (`fixtures/collections/kumo`, 26 requests, MIT license) has an environment and inherited bearer auth. It loads and saves back with no change. All its requests send, except two that need a file of the author.

## Known limits

- YAML comments are not kept after a save. The order of keys can change, and strings can get different quotes.
- In the URL, the query string is replaced by the query parameters when the request has any.
- When "Encode URL" is off or not set, Tern sends the query parameters as they are written. Only characters that are not valid in a URL, for example spaces, are encoded.
- Tern removes comments from a JSON body before it sends the body, and keeps them in the file. After that, the JSON must be valid: Tern does not send a body with a comma after the last item.
- When a request has two enabled headers with the same name, Tern sends only the last one, as Bruno does. The authentication replaces a header with the same name.
- A setting that no level sets gives the default: 30 seconds, follow up to 5 redirects.
- Scripts run before Tern replaces the `{{variables}}`. `req.getUrl()` gives the URL with the `{{variables}}`.
- "Copy as cURL" does not contain the stored cookies.
- OAuth 2 tokens are shared by all open requests with the same authorization URL, token URL, client ID, flow, and user name.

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
