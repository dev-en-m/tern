import jsyaml from "js-yaml";

const ENVIRONMENT = /^environments\/([^/]+)\.bru$/;

const BLOCK = /^((?:body|body:json|body:text|body:xml|body:sparql|body:graphql|body:graphql:vars|script:pre-request|script:post-response|tests|docs)[ \t]*\{(?:\r?\n)+)([^}][^]*?)(?=\r?\n\})/gm;
const MARK = "\ue000";

const restore = (value, texts) => {
  for (const [key, item] of Object.entries(value ?? {})) {
    if (texts.has(item)) value[key] = texts.get(item);
    else if (typeof item === "object") restore(item, texts);
  }
  return value;
};

const withoutBlocks = async (text, parse) => {
  if (text.includes(MARK)) return parse(text);
  const { outdentString } = require("./node_modules/@usebruno/lang/v2/src/utils.js");
  const texts = new Map();
  const short = text.replace(BLOCK, (block, start, content) => {
    if (content.length < 40) return block;
    const mark = `${MARK}${texts.size}`;
    texts.set(mark, outdentString(content));
    return `${start}  ${mark}`;
  });
  return restore(await parse(short), texts);
};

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
      const item = await withoutBlocks(text, bru.parseBruRequest);
      return yml.stringifyYmlItem({ ...item, settings: { encodeUrl: false, ...item.settings } });
    }
    const folder = await withoutBlocks(text, bru.parseBruCollection);
    return yml.stringifyYmlFolder({ ...folder, meta: { ...folder.meta, name: folder.meta?.name ?? path.split("/").at(-2) } });
  };
  for (const [path, text] of files) {
    try {
      if (path === "collection.bru") root = await withoutBlocks(text, bru.parseBruCollection);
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
