const { join } = require("node:path");

const local = { crypto: "crypto.js", jws: "jws.js" };
const built = await Bun.build({
  entrypoints: [join(import.meta.dir, "entry.js")],
  target: "browser",
  external: ["source-map"],
  format: "cjs",
  minify: { whitespace: true, identifiers: true },
  plugins: [{
    name: "local",
    setup(build) {
      build.onResolve({ filter: /^(crypto|jws)$/ }, ({ path }) => ({ path: join(import.meta.dir, local[path]) }));
      build.onResolve({ filter: /^buffer$/ }, () => ({ path: join(import.meta.dir, "node_modules/buffer/index.js") }));
    },
  }],
  metafile: true,
});
if (!built.success) throw new AggregateError(built.logs);
const code = await built.outputs[0].text();
const start = 'const process = { version: "v20.0.0", env: {}, cwd: () => cwd };\nconst module = { exports: {} };\nconst exports = module.exports;\n';
const vendor = join(import.meta.dir, "../vendor");
await Bun.write(join(vendor, "libraries.js"), `(function (native, cwd) {\n${start}${code}\nreturn module.exports;\n})`);

const licenses = require("./licenses.js");
await Bun.write(join(vendor, "libraries-LICENSE"), licenses(import.meta.dir, built.metafile));
console.log(`${code.length} characters`);
