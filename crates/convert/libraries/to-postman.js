import { brunoToPostman, openCollectionToBruno } from "./node_modules/@usebruno/converters/src/index.js";

const NAMES = 10;
const OTHER = { grpc: "gRPC request", script: "script file", websocket: "WebSocket request" };
const CALL = /(?<![\w$.])(?:bru(?:\.\w+)+|re[qs]\.(?:get|set|delete|disable|on)[A-Z]\w*)/g;

const lostParts = (document) => {
  const lost = {};
  const add = (what, name) => (lost[what] ??= new Set()).add(name);
  const common = (owner, name) => {
    if (owner?.actions?.length) add("actions of", name);
    if (owner?.auth?.type === "wsse") add("WSSE authentication of", name);
  };
  const walk = (items) => {
    for (const item of items ?? []) {
      const name = item.info?.name ?? "Untitled";
      const details = item.http ?? item.graphql;
      if (item.info?.type === "folder") {
        if (item.request?.headers?.length) add("headers of", name);
        if (item.request?.variables?.length) add("variables of", name);
        if (item.docs) add("documentation of", name);
        common(item.request, name);
        walk(item.items);
      } else if (details) {
        const body = Array.isArray(details.body) ? details.body.find(({ selected }) => selected) ?? details.body[0] : details.body;
        const type = body?.body?.type ?? body?.type;
        if (type === "file" || type === "sparql") add(`body (${type}) of`, name);
        if (details.body?.length > 1) add("other bodies of", name);
        if (item.runtime?.variables?.length) add("variables of", name);
        if (item.runtime?.assertions?.length) add("assertions of", name);
        common(details, name);
        common(item.runtime, name);
      } else {
        add(OTHER[item.info?.type] ?? "item", name);
      }
    }
  };
  if (document.request?.headers?.length) add("headers of", "the collection");
  common(document.request, "the collection");
  walk(document.items);
  for (const { name } of document.config?.environments ?? []) add("environment", name);
  return Object.entries(lost).map(([what, names]) => {
    const list = [...names];
    const more = list.length > NAMES ? ` and ${list.length - NAMES} more` : "";
    return `Not in the file: ${what} ${list.slice(0, NAMES).join(", ")}${more}.`;
  });
};

const withoutLists = (items) => {
  for (const item of items) {
    if (item.type === "folder") withoutLists(item.items ?? []);
    else delete item.items;
  }
};

const scripts = (item) => [
  ...(item.event ?? []).map(({ script }) => script.exec.join("\n")),
  ...(item.item ?? []).flatMap(scripts),
];

export const toPostman = (document) => {
  const notes = lostParts(document);
  const collection = openCollectionToBruno(document);
  withoutLists(collection.items);
  const file = brunoToPostman(collection);
  const calls = new Set(scripts(file).flatMap((code) => code.match(CALL) ?? []));
  const failed = warnings.filter((text) => text.startsWith("Error in Bruno to Postman translation")).length;
  if (failed) notes.push(`Scripts with a syntax error, which are not translated: ${failed}.`);
  if (calls.size) notes.push(`The scripts use functions that Postman does not have: ${[...calls].join(", ")}.`);
  return { file: JSON.stringify(file, null, 2), notes };
};
