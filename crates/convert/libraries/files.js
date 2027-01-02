const isUri = (ref) => /^[a-z][a-z\d+\-.]+:/i.test(ref);

const hasFile = (node, seen = new Set()) => {
  if (!node || typeof node !== "object" || seen.has(node)) return false;
  seen.add(node);
  return (typeof node.$ref === "string" && !node.$ref.startsWith("#")) || Object.values(node).some((value) => hasFile(value, seen));
};

const decode = (text) => {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
};

export const readFrom = (read) => (base, ref) => {
  const [path, text] = read(base, [ref, decode(ref)]);
  return { text, uri: path, key: path };
};

export const inlineFiles = (spec, source, read, parse, notes) => {
  if (!source || !hasFile(spec)) return spec;
  const documents = new Map([[source, spec]]);
  const targets = new Map();

  const open = (base, file) => {
    if (!file) return base;
    const { uri, text } = read(base, file);
    if (!documents.has(uri)) documents.set(uri, parse(text));
    return uri;
  };

  const find = (ref, base) => {
    const [file, pointer = ""] = ref.split("#");
    const path = open(base, file);
    const key = `${path}#${pointer}`;
    if (targets.has(key)) return targets.get(key);
    const steps = pointer.split("/").slice(1).map((step) => decode(step).replaceAll("~1", "/").replaceAll("~0", "~"));
    const found = steps.reduce((node, step) => node?.[step], documents.get(path));
    if (found === undefined) throw new Error("the place does not exist");
    return inline(found, path, key);
  };

  const inline = (node, path, key) => {
    if (!node || typeof node !== "object") return node;
    if (typeof node.$ref === "string") {
      const { $ref, ...more } = node;
      let target = {};
      try {
        if (isUri($ref)) throw new Error("Tern reads local files only");
        if (key) targets.set(key, target);
        target = find($ref, path);
      } catch (error) {
        notes.push(`${$ref} is not imported: ${error.message}.`);
      }
      const isObject = target && typeof target === "object" && !Array.isArray(target);
      const result = isObject && Object.keys(more).length ? { ...target, ...inline(more, path) } : target;
      if (key) targets.set(key, result);
      return result;
    }
    const copy = Array.isArray(node) ? [] : {};
    if (key) targets.set(key, copy);
    for (const [name, value] of Object.entries(node)) copy[name] = inline(value, path);
    return copy;
  };

  return inline(spec, source, `${source}#`);
};
