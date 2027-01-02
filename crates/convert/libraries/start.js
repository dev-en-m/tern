globalThis.warnings = [];
const warn = (...words) => warnings.push(words.join(" "));
globalThis.console = { log() {}, warn, error() {} };
globalThis.process = { env: {}, cwd: () => "/" };
globalThis.Intl = {};
globalThis.WritableStream = class {};
globalThis.TextEncoder = class {
  encode(text) {
    return Uint8Array.from(unescape(encodeURIComponent(text)), (letter) => letter.charCodeAt(0));
  }
};
globalThis.crypto = { getRandomValues: (list) => list.map(() => Math.random() * 256) };
