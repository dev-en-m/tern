<div align="center">

<img src="crates/app/assets/icon.svg" alt="Tern icon" width="112">

# Tern

**The API client that is only an API client.**

A native macOS app, written in Rust. Your requests are YAML files in your Git repository.<br>
No account. No cloud. No telemetry. No Electron.

[![CI](https://github.com/dev-en-m/tern/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/dev-en-m/tern/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platform: macOS](https://img.shields.io/badge/platform-macOS-lightgrey.svg)

[Try it](#try-it) · [From Postman](#you-use-postman) · [From Bruno](#you-use-bruno) · [Command line](#run-it-in-ci) · [Reference](docs/reference.md)

</div>

![Tern selects a request, selects the httpbin environment, sends the request, and shows the formatted JSON response](docs/demo.gif)

## Why Tern

- **Small and native.** The full app is 27 MB. It has no browser engine in it.
- **Your files stay yours.** A request is one readable `.yml` file. You can review it in a pull request, next to the code that it calls.
- **Private.** Tern has no server and no sign-in. It connects only to the addresses that your collections and settings use.
- **No lock-in.** The format is [OpenCollection](https://github.com/opencollection-dev/opencollection), an open specification. Export to Postman is one click.
- **Safe secrets.** Secret variables go into the macOS keychain, not into your repository.
- **One engine.** The app and the `tern` command run the same requests, scripts and tests.

This is a complete request, with a test:

```yaml
info:
  name: Create order
  type: http
http:
  method: POST
  url: "{{baseUrl}}/orders"
  body:
    type: json
    data: '{"sku": "tern-1"}'
runtime:
  scripts:
    - type: tests
      code: |-
        test("the order is created", () => {
          expect(res.status).to.equal(201);
        });
```

## Try it

You need a Mac and [Rust](https://rustup.rs/) (stable). There is no download yet, so you build the app. The first build takes a few minutes.

```sh
git clone https://github.com/dev-en-m/tern.git
cd tern
crates/app/bundle.sh
open target/release/Tern.app
```

1. Click **Open collection** and select the folder `examples/demo`.
2. Select the environment **httpbin** in the toolbar.
3. Select a request and press <kbd>⌘</kbd> <kbd>Enter</kbd>.

The demo has 17 requests to [httpbin.org](https://httpbin.org), with auth, scripts and tests. Its **Scripts** folder needs a secret: click **Edit secrets** and enter a value one time.

To keep the app, move `Tern.app` into **Applications**. It has no signature from Apple, so macOS blocks a copy that you download to another Mac.

## You use Postman

Bring your work with you. Export your collection from Postman, then select **New collection** → **Import files**. You can also use the terminal:

```sh
cargo install --path crates/cli
tern import postman --source shop.json --output ~/collections --env stage.json
```

Tern also translates your scripts:

```js
// Postman
pm.test("created", function () { pm.response.to.have.status(200); });

// Tern
test("created", function () { expect(res.getStatus()).to.equal(200); });
```

- Tern reads collections in format 2.0 and 2.1, and environments.
- A note names each part that Tern cannot import. You do not have to search for it.
- To go back, select **Export** → **Postman file**.

Tern also imports Insomnia, OpenAPI 3, Swagger 2, WSDL and cURL.

## You use Bruno

You do not have to move. Click **Open collection** on a YAML collection from Bruno 3.1 or later, and send.

- **The same files.** Tern and Bruno can work on the same folder. Tern keeps the fields that it does not know.
- **The same scripts.** `bru`, `req`, `res`, `test()` and `expect()` work in Tern, and so do assertions, workspaces and environments.
- **Tested against Bruno.** A [comparison test](parity/compare.py) sends more than 140 requests with Tern and with the Bruno CLI, and compares what arrives at the server. The known differences are in the [plan](PLAN.md).

Three things to know first:

- Tern works with YAML files. For an older `.bru` collection, **Open collection** makes a YAML copy in a new folder, and does not change the old one.
- Enter your secret values in Tern one time. The two apps use different stores.
- A save in Tern removes YAML comments.

## What you get

| | |
|---|---|
| **Requests** | JSON, XML, text, forms, multipart, files, GraphQL, server-sent events |
| **Auth** | OAuth 2 with PKCE, OAuth 1, Bearer, Basic, Digest, NTLM, API key, AWS Signature 4, Akamai EdgeGrid, WSSE |
| **Variables** | Environments, global environments, `.env`, prompts, and dynamic values such as `{{$guid}}` |
| **Scripts and tests** | JavaScript in a sandbox, Chai assertions, `async`, and `require()` for local files and common libraries |
| **Responses** | Colored JSON, search, image preview, cookies, timeline, history, saved examples |
| **Code** | Copy as cURL, or as code for 15 targets, for example Python, Go, Java, Swift and Rust |
| **Network** | HTTP and SOCKS proxy, client certificates, custom CA |
| **Runner** | Run a folder or a full collection, in the app or in the terminal |

The [reference](docs/reference.md#features) has the full list.

## Run it in CI

The same collection is also your API test suite:

```sh
tern run examples/demo --env httpbin --env-var password=demo --reporter-junit report.xml
```

```
Scripts/Use the token: 200 OK (1014 ms)
  ✓ res.status eq 200
  ✓ res.body.token contains ***-
  ✓ the server accepts the token

Requests: 17 passed, 0 failed, 0 skipped
Tests: 4 passed, 0 failed
```

The exit code is not 0 when a request gets no response, or when a script, an assertion or a test fails. A status such as 404 is not a failure, so add an assertion for it. `tern run` also has JSON and HTML reports, tags, CSV and JSON data files, and parallel iterations. It needs a macOS runner. See [all options](docs/reference.md#command-line).

## What Tern does not do

- It does not run on Windows or Linux.
- It does not support gRPC or WebSocket requests.
- It has no cloud sync and no team accounts. Use Git to share a collection.

See the [full list](docs/reference.md#not-supported) and the [known limits](docs/reference.md#known-limits).

> [!WARNING]
> Only variables that you mark as **Secret** go into the keychain. Other variables and the auth fields are plain text in the `.yml` files. Do not commit real secrets to Git. Open only collections that you trust, because their scripts run when you send. Read [Security](docs/reference.md#security).

## Contribute

Did an import fail, or does a request act differently from your current client? [Open an issue](https://github.com/dev-en-m/tern/issues) and add the file, without its secrets. If you like Tern, give it a star, so that other people can find it.

To change the code:

1. Start a `feature/<name>` branch from `develop`.
2. Write [Conventional Commits](https://www.conventionalcommits.org/), for example `feat(engine): add bearer auth`.
3. Run the checks:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all
   ```

4. Open a pull request into `develop`.

The [architecture](docs/reference.md#architecture) shows how the crates work together. The folders in `fixtures/` are test data, and some files in them are broken on purpose.

## License

[MIT](LICENSE). The app icon is the bird emoji (1F426) from [OpenMoji](https://openmoji.org), licensed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

Tern is an independent project. Postman and Bruno are names of their owners, and Tern has no connection to them.
