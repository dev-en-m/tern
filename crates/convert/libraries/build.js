const { basename, join } = require("node:path");
const licenses = require("../../script/libraries/licenses.js");

const fixes = {
  "bruno-to-postman-translator.js": [["'res.body': 'pm.response.body'", "'res.body': 'pm.response.json()'"]],
  "bruno-to-postman.js": [
    [
      `.filter((param) => param.type === 'query')
    .map(({ name, value, description }) => ({ key: name, value, description }))`,
      `.filter((param) => param.type === 'query')
    .map(({ name, value, description, enabled }) => ({ key: name, value, description, ...(enabled === false && { disabled: true }) }))`,
    ],
    ["url.split(urlRegexPatterns.protocolAndRestSeparator)", "url.split(urlRegexPatterns.queryStringSeparator)[0].split(urlRegexPatterns.protocolAndRestSeparator)"],
    ["return {};\n  }\n\n  // Construct query params.", "}\n\n  // Construct query params."],
  ],
};
const fix = (file, code) => fixes[file].reduce((code, [from, to]) => {
  if (code.split(from).length !== 2) throw new Error(`Not found one time: ${from}`);
  return code.replace(from, () => to);
}, code);

const empty = /^(node:)?(assert|crypto|os|timers|flow-parser|xmlbuilder|.*postman-translator-worker.*)$/;
const built = await Bun.build({
  entrypoints: [join(import.meta.dir, "entry.js")],
  target: "browser",
  format: "iife",
  minify: true,
  plugins: [{
    name: "small",
    setup(build) {
      build.onResolve({ filter: /^(node:)?path$/ }, () => ({ path: join(import.meta.dir, "node_modules/path-browserify/index.js") }));
      build.onResolve({ filter: /^(node:)?events$/ }, () => ({ path: join(import.meta.dir, "node_modules/events/events.js") }));
      build.onResolve({ filter: /^@usebruno\/common\/utils$/ }, () => ({ path: join(import.meta.dir, "node_modules/@usebruno/common/src/utils/index.ts") }));
      build.onResolve({ filter: /^@usebruno\/common$/ }, () => ({ path: join(import.meta.dir, "common.ts") }));
      build.onResolve({ filter: /^\.\/auth$/ }, ({ importer }) => (
        importer.includes("converters/src/opencollection") ? { path: join(import.meta.dir, "auth.ts") } : undefined
      ));
      build.onResolve({ filter: empty }, () => ({ path: "empty", namespace: "empty" }));
      build.onLoad({ filter: /bruno-to-postman(-translator)?\.js$/ }, async ({ path }) => ({ contents: fix(basename(path), await Bun.file(path).text()), loader: "js" }));
      build.onLoad({ filter: /.*/, namespace: "empty" }, () => ({ contents: "module.exports = { ok() {} };", loader: "js" }));
    },
  }],
  metafile: true,
});
if (!built.success) throw new AggregateError(built.logs);
const code = await built.outputs[0].text();
const vendor = join(import.meta.dir, "../vendor");
await Bun.write(join(vendor, "converters.js"), code);
await Bun.write(join(vendor, "converters-LICENSE"), licenses(import.meta.dir, built.metafile));
console.log(`${code.length} characters`);
