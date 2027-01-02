import argparse
import base64
import hashlib
import hmac
import http.server
import json
import pathlib
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import urllib.parse

RUNS = (
    [],
    ["--tags", "global", "--global-env", "shared", "--global-env-var", "replaced=yes"],
    ["--tags", "data", "--exclude-tags", "off", "--csv-file-path", "data.csv"],
    ["--tags", "data", "--tests-only", "--iteration-count", "2"],
)
HERE = pathlib.Path(__file__).resolve().parent
CLIENT_HEADERS = {
    "accept-encoding",
    "connection",
    "content-length",
    "host",
    "request-start-time",
    "transfer-encoding",
    "user-agent",
    "x-retry",
}
PASSWORD = "parity-secret"
CHALLENGE = 'Digest realm="parity", nonce="abc123", opaque="xyz"'
NT_HASH = bytes.fromhex("da831d53d80d2512443a71444155bf34")
SERVER_NONCE = b"8 bytes."
NTLM_INFO = struct.pack("<HH", 2, 12) + "Office".encode("utf-16-le") + bytes(4)
NTLM_CHALLENGE = b"NTLMSSP\0" + struct.pack(
    "<IHHII8s8xHHI", 2, 0, 0, 48, 0x00888205, SERVER_NONCE, len(NTLM_INFO), len(NTLM_INFO), 48
) + NTLM_INFO
DEFAULT_ACCEPT = {"*/*", "application/json, text/plain, */*"}
KNOWN = {
    "/url/query-encoded": "Tern encodes & in the value of a parameter. Bruno splits the parameter.",
    "/variables/levels": "Names differ in letter case. In Tern the nearest level wins. In Bruno the last spelling wins.",
    "/body/json-comment": "Only the spaces around a removed comment differ.",
    "/body/json-invalid": "Tern shows an error and does not send a JSON body that is not valid.",
    "/body/file-no-type": "Bruno sends an empty content type. Tern sends application/octet-stream.",
    "/body/json-empty": "Bruno sends a form content type with an empty JSON body.",
    "/graphql/script": "Bruno sends the variables as text after a script changes the body. Tern sends JSON.",
    "/auth/key-query": "The Bruno CLI drops an API key in the query when the URL has a variable.",
    "/scripts/action-broken": "Bruno writes the error of an action into the variable. Tern shows the error only.",
    "/variables/prompt-off": "Bruno skips a request when a disabled header has a prompt variable. Tern sends it.",
    "/cookies/merge": "Tern keeps the cookies of the Cookie header. The Bruno CLI merges them, and then replaces them.",
}


def checked_auth(method, name, value):
    digest = name == "authorization" and value.startswith("Digest ")
    if not digest and name != "x-wsse":
        return value
    parts = {key.lower(): quoted or plain for key, quoted, plain in re.findall(r'(\w+)=(?:"([^"]*)"|([^\s,]+))', value)}
    part = lambda key: parts.get(key, "")
    if digest:
        md5 = lambda *words: hashlib.md5(":".join(words).encode()).hexdigest()
        extra = [part("nc"), part("cnonce"), part("qop")] if "qop" in parts else []
        secret = md5(part("username"), part("realm"), PASSWORD)
        right = md5(secret, part("nonce"), *extra, md5(method, part("uri")))
        random = {"cnonce": parts.get("cnonce"), "response": right}
    else:
        text = hashlib.sha1((part("nonce") + part("created") + PASSWORD).encode()).hexdigest()
        right = base64.b64encode(text.encode()).decode()
        random = {"nonce": parts.get("nonce"), "created": parts.get("created"), "passworddigest": right}
    kept = {key: "RIGHT" if value and value == random.get(key) else value for key, value in parts.items()}
    return f"{value.split()[0]} {sorted(kept.items())}"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def hmac256(key, text):
    return hmac.new(key, text.encode(), hashlib.sha256).digest()


def right_aws(method, target, headers, body, value):
    match = re.fullmatch(r"AWS4-HMAC-SHA256 Credential=[^/]+/(\S+), SignedHeaders=(\S+), Signature=(\w+)", value)
    if not match:
        return False
    scope, names, signature = match.groups()
    path, _, query = target.partition("?")
    service = scope.split("/")[2]
    if service != "s3":
        path = urllib.parse.quote(re.sub("/{2,}", "/", path), safe="/-_.~")
    quote = lambda text: urllib.parse.quote(text, safe="-_.~")
    pairs = sorted((quote(k), quote(v)) for k, v in urllib.parse.parse_qsl(query, keep_blank_values=True))
    lines = "".join(f"{name}:{' '.join(headers[name].split())}\n" for name in names.split(";"))
    parts = [method, path, "&".join(f"{k}={v}" for k, v in pairs), lines, names, sha256(body)]
    key = f"AWS4{PASSWORD}".encode()
    for part in scope.split("/"):
        key = hmac256(key, part)
    text = ["AWS4-HMAC-SHA256", headers["x-amz-date"], scope, sha256("\n".join(parts).encode())]
    return hmac256(key, "\n".join(text)).hex() == signature


def right_edgegrid(method, target, headers, body, value):
    start, _, signature = value.partition("signature=")
    time = re.search(r"timestamp=([^;]+)", start)
    if not time:
        return False
    encode = lambda data: base64.b64encode(data).decode()
    limit = 5 if target.endswith("-post") else 131072
    digest = encode(hashlib.sha256(body[:limit]).digest()) if method == "POST" and body else ""
    signed = f"x-one:{' '.join(headers['x-one'].split())}" if "x-one" in headers else ""
    text = "\t".join([method, "http", headers.get("host", ""), target, signed, digest, start])
    key = encode(hmac256(PASSWORD.encode(), time[1])).encode()
    return encode(hmac256(key, text)) == signature


def checked_ntlm(value):
    data = base64.b64decode(value.partition(" ")[2])
    if data[8:9] == b"\1":
        return "NTLM hello"
    parts = [data[start:start + size] for size, _, start in struct.iter_unpack("<HHI", data[12:44])]
    _, proof, domain, name = parts
    user = name.decode("utf-16-le").upper().encode("utf-16-le")
    key = hmac.new(NT_HASH, user + domain, "md5").digest()
    right = hmac.new(key, SERVER_NONCE + proof[16:], "md5").digest() == proof[:16]
    return f"NTLM {'RIGHT' if right else 'WRONG'} {domain.decode('utf-16-le')} {name.decode('utf-16-le')}"


def checked_signature(method, target, headers, body, value):
    if value.startswith("NTLM "):
        return checked_ntlm(value)
    fields = {name.lower(): text for name, text in headers}
    if value.startswith("AWS4-") and right_aws(method, target, fields, body, value):
        credential = re.search(r"Credential=([^/]+)/\d+/(\S+),", value)
        return f"AWS4 RIGHT {credential[1]} {credential[2]}"
    if value.startswith("EG1-") and right_edgegrid(method, target, fields, body, value):
        return "EG1 RIGHT " + re.sub(r"timestamp=.*", "", value)
    return value


def normalize(method, target, headers, body):
    text = body.decode("utf-8", "replace")
    kept = []
    for name, value in headers:
        name = name.lower()
        boundary = re.search(r"boundary=\"?([^\";]+)", value) if name == "content-type" else None
        if boundary:
            text = text.replace(boundary[1], "BOUNDARY")
            value = value.replace(boundary[1], "BOUNDARY")
        if value == "application/x-www-form-urlencoded":
            text = text.replace("+", "%20")
        value = checked_auth(method, name, value)
        if name == "authorization":
            value = checked_signature(method, target, headers, body, value)
        if name == "x-amz-date" and re.fullmatch(r"\d{8}T\d{6}Z", value):
            value = "TIME"
        if name == "cookie":
            value = "; ".join(sorted(value.split("; ")))
        if name not in CLIENT_HEADERS and not (name == "accept" and value in DEFAULT_ACCEPT):
            kept.append((name, value))
    return {
        "path": target.partition("?")[0],
        "method": method,
        "target": target,
        "headers": sorted(kept),
        "body": text,
    }


def differences(tern, bruno):
    found = {}
    tern_paths = [r["path"] for r in tern]
    bruno_paths = [r["path"] for r in bruno]
    for path in dict.fromkeys(tern_paths + bruno_paths):
        left = [r for r in tern if r["path"] == path]
        right = [r for r in bruno if r["path"] == path]
        if len(left) != len(right):
            if left and right:
                found[path] = [f"Tern sent it {len(left)} times, Bruno {len(right)} times"]
            else:
                found[path] = [f"only {'Tern' if left else 'Bruno'} sent it"]
            continue
        lines = [
            f"{field}: Tern {a[field]!r}, Bruno {b[field]!r}"
            for a, b in zip(left, right)
            for field in ("method", "target", "headers", "body")
            if a[field] != b[field]
        ]
        if lines:
            found[path] = lines
    if not found and tern_paths != bruno_paths:
        found["order"] = [f"Tern {tern_paths}, Bruno {bruno_paths}"]
    return found


def verdict(found, known):
    new = {path: lines for path, lines in found.items() if path not in known}
    return new, [path for path in known if path not in found]


class Server:
    def __enter__(self):
        self.log = log = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                log.append(normalize(self.command, self.path, list(self.headers.items()), body))
                path = log[-1]["path"]
                data = {"path": path, "token": "from-response"}
                if path.endswith("/token"):
                    data = {"access_token": "parity-token", "token_type": "Bearer", "expires_in": 3600}
                stream = path.endswith("/stream")
                payload = b"event: a\ndata: 1\n\ndata: 2\n\n" if stream else json.dumps(data).encode()
                asks = "/digest" in path and "Authorization" not in self.headers
                hello = log[-1]["headers"][:1] == [("authorization", "NTLM hello")]
                login = "/ntlm" in path and (hello or "Authorization" not in self.headers)
                self.send_response(401 if asks or login else 302 if path.endswith("/start") else 200)
                if login:
                    code = f" {base64.b64encode(NTLM_CHALLENGE).decode()}" if hello else ""
                    self.send_header("WWW-Authenticate", f"NTLM{code}")
                if asks:
                    qop = "" if path.endswith("-no-qop") else ', qop="auth"'
                    self.send_header("WWW-Authenticate", CHALLENGE + qop)
                if path.endswith("/start"):
                    self.send_header("Location", path.replace("/start", "/end"))
                if path.startswith("/cookies/set"):
                    self.send_header("Set-Cookie", "parity=yes; Path=/")
                    self.send_header("Set-Cookie", "deep=1; Path=/cookies/deep; Secure")
                self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(payload)

            do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do_HEAD = do_OPTIONS = reply

            def log_message(self, *args):
                pass

        self.http = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.http.server_address[1]
        threading.Thread(target=self.http.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *args):
        self.http.shutdown()
        self.http.server_close()

    def take(self):
        taken = self.log[:]
        self.log.clear()
        return taken


def main(words):
    parser = argparse.ArgumentParser(description="Compare the requests of Tern and the Bruno CLI.")
    parser.add_argument("--tern", default=str(HERE.parent / "target/debug/tern"))
    parser.add_argument("--bru", default="npx --yes @usebruno/cli@4.4.0")
    args = parser.parse_args(words)
    logs = []
    with Server() as server, tempfile.TemporaryDirectory() as folder:
        key = pathlib.Path(folder, "key.pem")
        subprocess.run(["openssl", "genrsa", "-out", key, "2048"], check=True, capture_output=True)
        base = ["--env", "local", "--env-var", f"baseUrl=http://127.0.0.1:{server.port}", "--env-var", f"keyFile={key}"]
        base += ["--env-var", f"localUrl=http://localhost:{server.port}"]
        for name, command in (
            ("tern", [*shlex.split(args.tern), "run", ".", *base]),
            ("bruno", [*shlex.split(args.bru), "run", "-r", *base]),
        ):
            for index, options in enumerate(RUNS):
                place = pathlib.Path(folder, f"{name}-{index}")
                copy = place / "collection"
                shutil.copytree(HERE / "workspace", place)
                shutil.copytree(HERE / "collection", copy)
                shutil.copy(HERE / "data.csv", copy)
                done = subprocess.run(
                    [*command, *options],
                    cwd=copy,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    timeout=120,
                )
            logs.append(server.take())
            if not logs[-1]:
                print(f"{command[0]} sent nothing, code {done.returncode}:\n{done.stdout}")
                return 1
    found = differences(*logs)
    new, closed = verdict(found, KNOWN)
    for path in found:
        if path in KNOWN:
            print(f"known {path}: {KNOWN[path]}")
    for path, lines in new.items():
        print("\n  ".join([f"DIFFERENT {path}", *lines]))
    for path in closed:
        print(f"CLOSED {path}: remove it from KNOWN")
    print(f"{len(logs[0])} requests from Tern, {len(logs[1])} from Bruno, {len(new)} new differences")
    return 1 if new or closed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
