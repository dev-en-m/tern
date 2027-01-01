const { join } = require("node:path");
const licenses = require("../../script/libraries/licenses.js");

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
