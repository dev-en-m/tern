const { Buffer } = require("buffer");

const safe = (text) => text.replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
const encode = (value) => safe(Buffer.from(value).toString("base64"));
const decode = (value) => Buffer.from(value, "base64").toString();
const textOf = (value) => (typeof value === "string" || Buffer.isBuffer(value) ? value : JSON.stringify(value));

module.exports = {
  sign({ header, payload, secret, encoding }) {
    const body = typeof payload === "string" ? Buffer.from(payload, encoding) : textOf(payload);
    const text = `${encode(JSON.stringify(header))}.${encode(body)}`;
    const signature = header.alg === "none" ? "" : native("sign", { alg: header.alg, key: secret.data, text });
    return `${text}.${signature}`;
  },
  verify(token, alg, key) {
    const [header, payload, signature] = token.split(".");
    if (alg === "none") return signature === "";
    return native("verify", { alg, key: key.data, text: `${header}.${payload}`, signature });
  },
  decode(token, options) {
    if (!/^[\w-]+\.[\w-]+\.[\w-]*$/.test(token)) return null;
    const [head, body, signature] = token.split(".");
    let header;
    try { header = JSON.parse(decode(head)); } catch { return null; }
    const payload = decode(body);
    return { header, payload: header.typ === "JWT" || options?.json ? JSON.parse(payload) : payload, signature };
  },
};
