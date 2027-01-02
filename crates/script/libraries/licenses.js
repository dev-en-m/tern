const { readdirSync, existsSync, readFileSync } = require("node:fs");
const { join } = require("node:path");

module.exports = (root, metafile) => {
  const inputs = Object.keys(metafile.inputs);
  const names = new Set(inputs.map((file) => file.match(/.*node_modules\/((?:@[^/]+\/)?[^/]+)/)?.[1]).filter(Boolean));
  return [...names].sort().map((name) => {
    const folder = join(root, "node_modules", name);
    const found = readdirSync(folder).find((entry) => /^licen[cs]e/i.test(entry));
    const file = found ? join(folder, found) : join(root, `${name}-LICENSE`);
    if (!existsSync(file) || !existsSync(join(folder, "package.json"))) throw new Error(`${name} has no license file.`);
    const { version } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
    return `${name} ${version}\n\n${readFileSync(file, "utf8").trim()}\n`;
  }).join(`\n${"-".repeat(72)}\n\n`);
};
