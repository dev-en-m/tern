const AUTH = ["", "none", "basic", "bearer"];
const BODIES = ["application/json", "application/x-www-form-urlencoded", "multipart/form-data", "text/plain", "text/xml", "application/xml", "application/graphql"];

const filled = (value) => value && Object.keys(value).length > 0;

const lostParts = (item, isFolder) => {
  const { authentication = {}, body = {}, scripts = {} } = item;
  const auth = authentication.type ?? "";
  const mime = (body.mimeType ?? "").split(";")[0];
  const parts = {
    [`the authentication ${auth}`]: isFolder ? !AUTH.slice(0, 2).includes(auth) : !AUTH.includes(auth),
    "the scripts": item.preRequestScript || item.afterResponseScript || scripts.preRequest || scripts.afterResponse,
    "the headers": isFolder && filled(item.headers),
    "the variables": isFolder && filled(item.environment),
    "the files of the body": body.fileName || body.params?.some((param) => param.type === "file"),
    [`the body ${mime}`]: body.text && !BODIES.includes(mime) && body.mimeType !== "",
  };
  return Object.keys(parts).filter((name) => parts[name]);
};

export const insomniaNotes = (file) => {
  const notes = [];
  const look = (item, path, isFolder, isRequest) => {
    if (!isFolder && !isRequest) {
      notes.push(`${path}: Only HTTP and GraphQL requests are imported.`);
      return;
    }
    const lost = lostParts(item, isFolder);
    if (lost.length) notes.push(`${path}: Not imported: ${lost.join(", ")}.`);
    if (/\{%.*%\}/.test(JSON.stringify({ ...item, children: [] }))) notes.push(`${path}: Template tags ({% ... %}) have no function.`);
  };
  const walk = (items, parent) => items.filter(Boolean).forEach((item) => {
    const path = [...parent, item.name ?? "Untitled"];
    look(item, path.join(" / "), Array.isArray(item.children), item.method && item.url);
    walk(item.children ?? [], path);
  });
  if (Array.isArray(file.collection)) walk(file.collection, []);
  const resources = file.resources ?? [];
  const spaces = resources.filter((item) => item._type === "workspace");
  if (spaces.length > 1) notes.push(`The file has ${spaces.length} collections. Only ${spaces[0].name} is imported.`);
  const children = (id, parent) => resources.filter((item) => item.parentId === id).forEach((item) => {
    const isFolder = item._type === "request_group";
    if (!isFolder && !/request$/.test(item._type)) return;
    const path = [...parent, item.name];
    look(item, path.join(" / "), isFolder, item._type === "request");
    if (isFolder) children(item._id, path);
  });
  if (spaces.length) children(spaces[0]._id, []);
  return notes;
};
