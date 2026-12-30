const { Buffer } = require("buffer");

const RSA = "2a864886f70d010101";
const EC = "2a8648ce3d0201";

const CURVES = { "2a8648ce3d030107": "prime256v1", "2b81040022": "secp384r1", "2b81040023": "secp521r1" };

class KeyObject {
  constructor(type, data, asymmetricKeyType, namedCurve) {
    const asymmetricKeyDetails = namedCurve && { namedCurve };
    Object.assign(this, { type, data: Buffer.from(data).toString("base64"), asymmetricKeyType, asymmetricKeyDetails });
  }
}

const keyReader = (type) => (key) => {
  const text = String(key.key ?? key);
  const pem = text.match(/-----BEGIN ((?:RSA |EC )?(PRIVATE|PUBLIC) KEY)-----([^-]+)-----END \1-----/);
  if (!pem || pem[2].toLowerCase() !== type) throw new Error("The key is not valid.");
  const der = Buffer.from(pem[3], "base64").toString("hex");
  const has = (id) => der.includes(id);
  const kind = pem[1].startsWith("RSA") || has(RSA) ? "rsa" : pem[1].startsWith("EC") || has(EC) ? "ec" : "other";
  const curve = Object.keys(CURVES).find(has);
  return new KeyObject(type, text, kind, kind === "ec" ? CURVES[curve] ?? "unknown" : undefined);
};

module.exports = {
  KeyObject,
  createPrivateKey: keyReader("private"),
  createPublicKey: keyReader("public"),
  createSecretKey: (key) => new KeyObject("secret", key),
};
