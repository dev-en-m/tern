import jsyaml from "js-yaml";

const ENVIRONMENT = /^environments\/([^/]+)\.bru$/;

const withNewProxy = (config) => {
  const { proxy } = config;
  if (!proxy || "inherit" in proxy || !("enabled" in proxy)) return config;
  const { enabled, auth = {}, ...rest } = proxy;
  return {
    ...config,
    proxy: {
      inherit: enabled === "global",
      ...(enabled === false && { disabled: true }),
      config: { ...rest, auth: { username: auth.username, password: auth.password, disabled: !auth.enabled } },
    },
  };
};

export const fromBru = async (config, files) => {
  const bru = require("./node_modules/@usebruno/filestore/src/formats/bru/index.ts");
  const yml = require("./node_modules/@usebruno/filestore/src/formats/yml/index.ts");
  const notes = [];
  const secrets = [];
  const results = [];
  let root = {};
  const convert = async (path, text) => {
    const environment = path.match(ENVIRONMENT)?.[1];
    if (environment) {
      const json = { ...await bru.parseBruEnvironment(text), name: environment };
      secrets.push(...json.variables.filter(({ secret }) => secret).map(({ name }) => `${environment}: ${name}`));
      return yml.stringifyYmlEnvironment(json);
    }
    if (!path.endsWith("/folder.bru")) {
      const item = bru.parseBruRequest(text);
      return yml.stringifyYmlItem({ ...item, settings: { encodeUrl: false, ...item.settings } });
    }
    const folder = await bru.parseBruCollection(text);
    return yml.stringifyYmlFolder({ ...folder, meta: { ...folder.meta, name: folder.meta?.name ?? path.split("/").at(-2) } });
  };
  for (const [path, text] of files) {
    try {
      if (path === "collection.bru") root = await bru.parseBruCollection(text);
      else results.push([path.replace(/((^|\/)opencollection)?\.bru$/, (_, name) => `${name ? `${name}-2` : ""}.yml`), await convert(path, text)]);
    } catch (error) {
      const lines = String(error?.message ?? error).trim().split("\n");
      notes.push(`Not converted: ${path}: ${[...new Set([lines[0], lines.at(-1)])].join(" ")}`);
    }
  }
  const named = files.filter(([, text]) => /\w\.bru\b/.test(text)).map(([path]) => path);
  if (named.length) notes.push(`These files contain the name of a .bru file. Change it to .yml: ${named.join(", ")}.`);
  if (secrets.length) notes.push(`Set the values of these secret variables again: ${secrets.join(", ")}.`);
  const collection = jsyaml.load(yml.stringifyYmlCollection(root, withNewProxy(config)));
  return { collection, environments: [], files: results, notes };
};
