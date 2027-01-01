const { readdirSync, existsSync, readFileSync } = require("node:fs");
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

const inputs = Object.keys(built.metafile.inputs);
const names = new Set(inputs.map((file) => file.match(/node_modules\/((?:@[^/]+\/)?[^/]+)/)?.[1]).filter(Boolean));
const licenses = [...names].sort().map((name) => {
  const folder = join(import.meta.dir, "node_modules", name);
  const file = readdirSync(folder).find((entry) => /^licen[cs]e/i.test(entry));
  if (!file || !existsSync(join(folder, "package.json"))) throw new Error(`${name} has no license file.`);
  const { version } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
  return `${name} ${version}\n\n${readFileSync(join(folder, file), "utf8").trim()}\n`;
});
await Bun.write(join(vendor, "libraries-LICENSE"), licenses.join(`\n${"-".repeat(72)}\n\n`));
console.log(`${names.size} packages, ${code.length} characters`);
