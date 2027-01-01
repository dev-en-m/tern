import "./start.js";
import { brunoToOpenCollection, insomniaToBruno, postmanToBruno, postmanToBrunoEnvironment } from "./node_modules/@usebruno/converters/src/index.js";
import jsyaml from "js-yaml";
import { dedupeImportedSecrets } from "./node_modules/@usebruno/common/src/utils";
import { insomniaNotes } from "./insomnia.js";

const MODULES = ["ajv", "ajv-formats", "atob", "axios", "btoa", "buffer", "chai", "crypto-js", "jsonwebtoken", "moment", "nanoid", "path", "tv4", "uuid"];

const parse = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return jsyaml.load(text, { schema: jsyaml.JSON_SCHEMA });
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

globalThis.convert = async (text) => {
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
  else throw new Error("The file is not a Postman collection, a Postman environment or an Insomnia export.");
  return JSON.stringify(result);
};
