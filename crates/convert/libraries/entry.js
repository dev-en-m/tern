import "./start.js";
import { brunoToOpenCollection, insomniaToBruno, openApiToBruno, postmanToBruno, postmanToBrunoEnvironment, wsdlToBruno } from "./node_modules/@usebruno/converters/src/index.js";
import jsyaml from "js-yaml";
import { fromBru } from "./bru.js";
import { dedupeImportedSecrets } from "./node_modules/@usebruno/common/src/utils";
import { inlineFiles, readFrom } from "./files.js";
import { insomniaNotes } from "./insomnia.js";
import { toPostman } from "./to-postman.js";

const MODULES = ["ajv", "ajv-formats", "atob", "axios", "btoa", "buffer", "chai", "crypto-js", "jsonwebtoken", "moment", "nanoid", "path", "tv4", "uuid"];

const schema = jsyaml.JSON_SCHEMA.extend({ implicit: [jsyaml.types.merge] });
const withoutZero = (key, value) => (key === "status" && value === 0 ? undefined : value);

const parse = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return jsyaml.load(text, { schema });
  }
};

const bundle = (collection, notes) => {
  const document = brunoToOpenCollection(collection);
  const environments = document.config?.environments ?? [];
  delete document.config;
  return { collection: document, environments, notes };
};

const postman = async (file) => {
  const { collection, issues, scriptTranslationReport } = await postmanToBruno(file);
  const { safeMode, devMode, needsInstall, unsupported } = collection.packageReport;
  const packages = [safeMode, devMode, needsInstall, unsupported].flat().filter((name) => !MODULES.includes(name));
  const calls = Object.keys(scriptTranslationReport.untranslatedApis);
  const notes = issues.map(({ path, message }) => `${path}: ${message}`);
  notes.push(...new Set(warnings.filter((text) => text.startsWith("Unexpected auth.type")).map((text) => `The authentication ${text.split(" ")[2]} is not imported.`)));
  if (calls.length) notes.push(`The scripts use functions that are not translated: ${calls.join(", ")}.`);
  if (packages.length) notes.push(`The scripts use packages that Tern does not have: ${packages.join(", ")}.`);
  return bundle(collection, notes);
};

const environment = (file) => {
  const { name, variables } = postmanToBrunoEnvironment(file);
  const list = dedupeImportedSecrets(variables).map(({ name, value, enabled, secret }) => ({
    ...(secret && { secret }),
    name,
    value: typeof value === "string" ? value : JSON.stringify(value),
    ...(!enabled && { disabled: true }),
  }));
  return { collection: null, environments: [{ name: String(name ?? "Environment"), variables: list }], notes: [] };
};

const insomnia = (file) => {
  const notes = insomniaNotes(file);
  const type = file.type?.replace(/^spec\./, "collection.");
  return bundle(insomniaToBruno(type ? { ...file, type } : file), notes);
};

const opencollection = (document) => {
  if (!document.items && !document.bundled) {
    throw new Error("The file is a part of a collection. Use Open collection for its folder.");
  }
  const environments = (document.config?.environments ?? []).map((environment) => ({ ...environment, name: String(environment.name ?? "Environment") }));
  delete document.config?.environments;
  if (!Object.keys(document.config ?? {}).length) delete document.config;
  return { collection: document, environments, notes: [] };
};

const SECURITY = ["apiKey", "basic", "http", "oauth2"];

const openapi = (file, { source, options, read }) => {
  const notes = [];
  const spec = inlineFiles(file, source, read, parse, notes);
  const schemes = Object.entries(spec.components?.securitySchemes ?? spec.securityDefinitions ?? {});
  for (const [name, { type }] of schemes) {
    if (!SECURITY.includes(type)) notes.push(`The authentication ${name} (${type}) is not imported.`);
  }
  return bundle(openApiToBruno(spec, options), [...new Set(notes)]);
};

const wsdl = async (text, { source, read }) => {
  const collection = await wsdlToBruno(text, { uri: source, resolve: read });
  const notes = warnings.filter((warning) => warning.startsWith("WSDL import: "));
  return bundle(collection, notes.map((note) => note.slice(13)));
};

globalThis.convert = async (text, source, options, reader) => {
  if (options === "postman") return JSON.stringify(toPostman(JSON.parse(text)));
  if (options === "bru") return JSON.stringify(await fromBru(...JSON.parse(text)));
  const place = { source, options: options ? JSON.parse(options) : {}, read: readFrom(reader) };
  if (/^\s*</.test(text)) return JSON.stringify(await wsdl(text, place));
  let file;
  try {
    file = parse(text);
  } catch {
    file = null;
  }
  const info = (file?.collection ?? file)?.info;
  let result;
  if (info?._postman_id || /postman/.test(info?.schema)) result = await postman(file);
  else if (Array.isArray(file?.values)) result = environment(file);
  else if (Array.isArray(file?.resources) || /^(collection|spec)\.insomnia\.rest\/5/.test(file?.type)) result = insomnia(file);
  else if (file?.opencollection) return JSON.stringify(opencollection(file));
  else if (file?.openapi || file?.swagger) result = openapi(file, place);
  else throw new Error("The file is not an OpenCollection, Postman, Insomnia, OpenAPI or WSDL file.");
  return JSON.stringify(result, withoutZero);
};
