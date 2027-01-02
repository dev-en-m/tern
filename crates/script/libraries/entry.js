const { Buffer } = require("buffer");

const LETTERS = "useandom-26T198340PX75pxJACKVERYMINDBUSHWOLF_GQZbfghjklqvwyzrict";

const withCallback = (run) => (first, key, options, callback) => {
  const done = typeof options === "function" ? options : callback;
  const settings = typeof options === "function" || options === null ? undefined : options;
  if (typeof done !== "function") return run(first, key, settings);
  let result;
  try {
    result = run(first, key, settings);
  } catch (error) {
    done(error, undefined);
    return undefined;
  }
  done(null, result);
  return undefined;
};

module.exports = {
  ajv: () => require("ajv"),
  "ajv-formats": () => require("ajv-formats"),
  atob: () => (text) => Buffer.from(String(text), "base64").toString("binary"),
  btoa: () => (text) => Buffer.from(String(text), "binary").toString("base64"),
  buffer: () => ({ Buffer }),
  "crypto-js": () => require("crypto-js"),
  handlebars: () => require("handlebars/dist/cjs/handlebars").default,
  jsonwebtoken: () => {
    const jwt = require("jsonwebtoken");
    return { ...jwt, sign: withCallback(jwt.sign), verify: withCallback(jwt.verify) };
  },
  moment: () => require("moment"),
  nanoid: () => ({
    nanoid: () => native("random", { size: 21 }).map((byte) => LETTERS[byte & 63]).join(""),
  }),
  path: () => require("path-browserify"),
  tv4: () => require("tv4"),
  uuid: () => require("uuid"),
};
