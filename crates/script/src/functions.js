{
  const sleep = __sleep;
  const fill = __fill;
  const ask = __ask;
  delete globalThis.__sleep;
  const answer = __native;
  const librarySource = __libraries;
  delete globalThis.__ask;
  delete globalThis.__native;
  delete globalThis.__libraries;
  delete globalThis.__fill;
  const info = __s.info;

  const scopes = __s.scopes;
  scopes.global ??= {};
  const copy = (value) => {
    const text = JSON.stringify(value);
    return text === undefined ? undefined : JSON.parse(text);
  };

  const variables = () => {
    const all = {};
    for (const name in scopes.process) all[`process.env.${name}`] = scopes.process[name];
    for (const level of ["global", "collection", "environment", "folder", "request", "runtime", "iteration", "prompts"]) {
      Object.assign(all, scopes[level]);
    }
    for (const name in all) all[name] = __text(all[name]);
    return JSON.stringify(all);
  };
  const caller = (ask) => (call, input) => {
    const text = JSON.stringify(input, (_, v) => (typeof v === "string" ? v.toWellFormed() : v));
    const { value, error } = JSON.parse(ask(call, text));
    if (error !== undefined) throw new Error(error);
    return value;
  };
  const host = caller(ask);
  const native = caller(answer);
  const interpolate = (value) => {
    if (!value) return value;
    if (typeof value === "object") return JSON.parse(fill(JSON.stringify(value), variables()));
    return typeof value === "string" ? fill(value, variables()) : value;
  };
  const own = (object, name) => (object && Object.hasOwn(object, name) ? object[name] : undefined);

  const minify = (kind, change) => (value) => {
    if (value === null || value === undefined) throw new Error("Failed to minify");
    try {
      return change(value);
    } catch (e) {
      throw new Error(`Failed to minify ${kind}: ${e.message}`);
    }
  };
  Object.assign(bru, {
    interpolate,
    getProcessEnv: (n) => own(scopes.process, n),
    getEnvName: () => info.environment ?? undefined,
    getCollectionName: () => info.collection,
    cwd: () => info.folder,
    isSafeMode: () => true,
    sleep: async (ms) => {
      if (!sleep(Math.min(Number(ms) || 0, 1e9))) throw new Error("The script waits longer than 60 seconds.");
    },
    utils: {
      minifyJson: minify("JSON", (v) => (typeof v === "string" ? v.trim() && JSON.stringify(JSON.parse(v)) : JSON.stringify(v))),
      minifyXml: minify("XML", (v) => v.trim().replace(/>\s+</g, "><")),
    },
  });
  const readable = { GlobalEnv: "global", Env: "environment", Collection: "collection", Folder: "folder", Request: "request" };
  for (const level in readable) {
    bru[`get${level}Var`] = (n) => interpolate(own(scopes[readable[level]], n));
  }
  bru.getVar = (n) => { __name(n); return interpolate(own(scopes.runtime, n)); };

  const writers = {};
  const writable = { "": "runtime", GlobalEnv: "global", Env: "environment", Collection: "collection" };
  for (const level in writable) {
    const values = scopes[writable[level]];
    const changes = __s.changes[writable[level]];
    const has = (n) => Boolean(values) && Object.hasOwn(values, n);
    const remove = (n) => {
      if (!has(n)) return;
      delete values[n];
      changes[n] = [];
    };
    bru[`has${level}Var`] = has;
    bru[`set${level}Var`] = (n, value) => {
      __name(n);
      if (!values) throw new Error("No environment is selected.");
      const next = copy(value);
      if (has(n) && JSON.stringify(values[n]) === JSON.stringify(next)) return;
      values[n] = next;
      changes[n] = next === undefined ? [] : [next];
    };
    writers[writable[level]] = { set: bru[`set${level}Var`], remove };
    bru[`delete${level}Var`] = remove;
    bru[`deleteAll${level}Vars`] = () => Object.keys(values ?? {}).forEach(remove);
    bru[`getAll${level}Vars`] = () => copy(values ?? {});
  }

  const timers = [];
  let lastTimer = 0;
  globalThis.setTimeout = (run, ms, ...values) => {
    timers.push({ id: ++lastTimer, at: Date.now() + Math.max(0, Number(ms) || 0), run: () => run(...values) });
    return lastTimer;
  };
  globalThis.clearTimeout = (id) => {
    const at = timers.findIndex((timer) => timer.id === id);
    if (at >= 0) timers.splice(at, 1);
  };
  __s.tick = () => {
    if (!timers.length) return false;
    const next = timers.reduce((a, b) => (b.at < a.at ? b : a));
    clearTimeout(next.id);
    try {
      if (!sleep(Math.min(Math.max(0, next.at - Date.now()), 1e9))) throw new Error("The script waits longer than 60 seconds.");
      next.run();
    } catch (e) {
      console.error(e);
    }
    return true;
  };

  const flow = __s.flow;
  bru.setNextRequest = (name) => {
    flow.next = name === undefined ? null : [name === null ? null : String(name)];
  };
  bru.runner = {
    skipRequest: () => { flow.skip = true; },
    stopExecution: () => { flow.stop = true; },
    setNextRequest: bru.setNextRequest,
    iterationIndex: info.iteration?.[0],
    totalIterations: info.iteration?.[1],
    iterationData: {
      get: (n) => copy(n ? own(scopes.iteration, n) : scopes.iteration),
      has: (n) => Object.hasOwn(scopes.iteration, n),
      set: (n, value) => {
        const next = copy(value);
        scopes.iteration[n] = next;
        __s.changes.iteration[n] = next === undefined ? [] : [next];
      },
      unset: (n) => { delete scopes.iteration[n]; __s.changes.iteration[n] = []; },
      stringify: () => JSON.stringify(scopes.iteration),
    },
  };
  writers.iteration = { set: bru.runner.iterationData.set, remove: bru.runner.iterationData.unset };

  const results = (rows) => {
    const count = (status) => rows.filter((row) => row.status === status).length;
    return { summary: { total: rows.length, passed: count("pass"), failed: count("fail"), skipped: 0 }, results: rows };
  };
  bru.getTestResults = async () => {
    await null;
    return results([...__s.earlier, ...__s.tests].map(([description, error, outcome]) => (
      outcome === "passed" ? { status: "pass", description } : { status: "fail", description, error }
    )));
  };
  bru.getAssertionResults = async () => results(copy(__s.assertions));

  __s.refresh = (text) => {
    const next = JSON.parse(text);
    for (const level in scopes) {
      if (!scopes[level]) continue;
      for (const name in scopes[level]) delete scopes[level][name];
      Object.assign(scopes[level], next.scopes[level]);
    }
    for (const changes of Object.values(__s.changes)) {
      for (const name in changes) delete changes[name];
    }
    Object.assign(flow, next.flow);
    Object.assign(__s, { req: next.req, console: [], tests: [], earlier: next.earlier });
  };

  const utf8 = (text) => unescape(encodeURIComponent(text.toWellFormed())).length;
  const same = (a, b) => String(a).toLowerCase() === String(b).toLowerCase();
  const toObject = (list) => Object.fromEntries(list);
  const parseUrl = (url) => {
    const rest = String(url).replace(/^[^/?#]*:\/\//, "").split("#")[0];
    const end = rest.search(/[/?]/);
    const host = (end < 0 ? rest : rest.slice(0, end)).split("@").pop();
    const [path, ...query] = (end < 0 ? "" : rest.slice(end)).split("?");
    const plain = !String(url).includes("{{");
    return { host: plain ? host.toLowerCase() : host, path: path || (plain && host ? "/" : ""), query: query.join("?") };
  };

  class HeaderList {
    #read;
    #write;
    constructor(read, write) {
      this.#read = read;
      this.#write = write;
    }
    #change(change) {
      if (!this.#write) throw new Error("HeaderList is read-only (response headers cannot be modified)");
      this.#write(change(this.#read().map((h) => [...h])));
    }
    static #item(item, value) {
      if (typeof item !== "string") return item;
      if (value !== undefined) return { key: item, value };
      const at = item.indexOf(":");
      return at < 0 ? null : { key: item.slice(0, at).trim(), value: item.slice(at + 1).trim() };
    }
    all() { return this.#read().map(([key, value]) => ({ key, value })); }
    toJSON() { return this.all(); }
    same(a, b) { return same(a, b); }
    one(name) { return this.all().findLast((h) => this.same(h.key, name)); }
    get(name) { return this.one(name)?.value; }
    idx(index) { return this.all()[index]; }
    count() { return this.all().length; }
    has(item, value) {
      const name = item && typeof item === "object" ? item.key : item;
      return this.all().some((h) => this.same(h.key, name) && (value === undefined || h.value === value));
    }
    indexOf(item) {
      const whole = item && typeof item === "object";
      return this.all().findIndex((h) => this.same(h.key, whole ? item.key : item) && (!whole || h.value === item.value));
    }
    find(test, self) { return this.all().find(test, self); }
    filter(test, self) { return this.all().filter(test, self); }
    each(run, self) { this.all().forEach(run, self); }
    map(run, self) { return this.all().map(run, self); }
    reduce(...parts) { return this.all().reduce(...parts); }
    toObject() { return toObject(this.all().map((h) => [h.key, h.value])); }
    toString() { return this.all().map((h) => `${h.key}: ${h.value}\n`).join(""); }
    add(item, value) { this.upsert(HeaderList.#item(item, value)); }
    upsert(name, value) {
      const item = typeof name === "string" ? { key: name, value } : name;
      if (!item?.key) return null;
      const isNew = !this.has(item.key);
      this.#change((list) => {
        const found = list.find(([key]) => same(key, item.key));
        if (found) [found[0], found[1]] = [item.key, String(item.value)];
        else list.push([item.key, String(item.value)]);
        return list;
      });
      return isNew;
    }
    remove(which, self) {
      const gone = typeof which === "function"
        ? this.filter(which, self).map((h) => h.key)
        : [which && typeof which === "object" ? which.key : which];
      this.#change((list) => list.filter(([key]) => !gone.some((name) => same(name, key))));
    }
    clear() { this.#change(() => []); }
    populate(items) {
      const list = typeof items === "string" ? items.split(/\r?\n/) : items;
      for (const item of Array.isArray(list) ? list : []) {
        const header = HeaderList.#item(item);
        if (header?.key && !this.has(header.key)) this.add(header);
      }
    }
    repopulate(items) { this.clear(); this.populate(items); }
    assimilate(source, prune) {
      const items = source instanceof HeaderList ? source.all() : Array.isArray(source) ? source : [];
      items.forEach((item) => this.add(item));
      if (prune && items.length) this.remove((h) => !items.some((item) => same(item.key, h.key)));
    }
  }

  const list = new HeaderList(() => __s.req.headers, (headers) => { __s.req.headers = headers; });
  const pathParams = info.pathParams;
  Object.assign(req, {
    headerList: list,
    getHeaders: () => toObject(__s.req.headers),
    setHeaders: (headers) => { __s.req.headers = Object.entries(headers).map(([k, v]) => [k, String(v)]); },
    deleteHeader: (name) => list.remove(String(name)),
    deleteHeaders: (names) => names.forEach((name) => list.remove(String(name))),
    getHost: () => parseUrl(__s.req.url).host,
    getQueryString: () => parseUrl(__s.req.url).query,
    getPath: () => parseUrl(__s.req.url).path.split("/").map((part) => {
      const found = pathParams.find(([name, value]) => part === `:${name}` && value.trim());
      return found ? found[1] : part;
    }).join("/"),
    getPathParams: () => pathParams.map(([name, value]) => ({ name, value, type: "path" })),
    getAuthMode: () => info.auth,
    getTimeout: () => __s.req.timeout,
    setTimeout: (ms) => { __s.req.timeout = Math.max(0, Math.trunc(Number(ms)) || 0); },
    setMaxRedirects: (count) => { __s.req.maxRedirects = Math.max(0, Math.trunc(Number(count)) || 0); },
    disableParsingResponseJson: () => { __s.req.raw = true; },
    onFail: (callback) => {
      if (typeof callback === "function") __s.fail = callback;
      else if (callback) throw new Error(`${callback} is not a function`);
    },
    getExecutionMode: () => info.mode,
    getName: () => info.name,
    getTags: () => [...info.tags],
  });
  const properties = { url: "getUrl", method: "getMethod", headers: "getHeaders", body: "getBody", timeout: "getTimeout", name: "getName", tags: "getTags", pathParams: "getPathParams" };
  for (const name in properties) {
    Object.defineProperty(req, name, { enumerable: true, get: () => req[properties[name]]() });
  }

  const flat = (value) => {
    if (!Array.isArray(value)) return value;
    const out = value.map(flat).filter((v) => v !== null && v !== undefined).flat();
    return out.length ? out : undefined;
  };
  const pick = (value, name, deep) => {
    if (typeof value !== "object" || value === null) return undefined;
    if (Array.isArray(value)) return flat(value.map((v) => pick(v, name, deep)));
    if (!deep) return flat(value[name]);
    const inner = Object.entries(value).filter(([key]) => key !== name).map(([, v]) => pick(v, name, true));
    return flat([value[name], ...inner]);
  };
  const choose = (value, by) => {
    const test = typeof by === "object" ? (item) => Object.entries(by).every(([k, v]) => item[k] === v) : by;
    const out = [];
    for (const item of Array.isArray(value) ? value : [value]) {
      if (item === null || item === undefined) continue;
      const result = test(item);
      if (result === true) out.push(item);
      else if (result !== null && result !== undefined && result !== false) out.push(result);
    }
    return flat(Array.isArray(value) ? out : out[0]);
  };
  const query = (value, path, ...filters) => {
    const parts = path.replace(/\s+/g, "").split(/(\.{1,2}|\[\?\]|\[\d+\])/).filter(Boolean);
    let last = "";
    for (const part of parts) {
      if (value === null || value === undefined) break;
      if (part === "[?]") {
        if (!filters.length) throw new Error(`missing function for ${last}`);
        value = choose(value, filters.shift());
      } else if (/^(\d+|\[\d+\])$/.test(part)) {
        value = flat(value[Number(part.replace(/\D/g, ""))]);
      } else if (!/^\.+$/.test(part)) {
        value = pick(value, part, last === "..");
      }
      last = part;
    }
    return value;
  };

  const headerObject = (pairs) => {
    const headers = {};
    for (const [key, value] of pairs) {
      const name = key.toLowerCase();
      if (name === "set-cookie") (headers[name] ??= []).push(value);
      else headers[name] = name in headers ? `${headers[name]}, ${value}` : value;
    }
    return headers;
  };

  const withCallback = async (run, callback) => {
    if (typeof callback !== "function") return run();
    let error = null;
    let result = null;
    try { result = run(); } catch (e) { error = e; }
    await callback(error, result);
  };
  const cookieItem = (item) => {
    if (!item || typeof item !== "object") throw new Error("The cookie must be an object.");
    const key = item.key || item.name;
    if (!key) throw new Error("A cookie needs a key.");
    const expires = new Date(item.expires ?? NaN).getTime();
    return { ...item, key: String(key), value: String(item.value ?? ""), expires: Number.isNaN(expires) ? null : expires };
  };
  const target = (url, ...needed) => {
    if (!url || needed.some((name) => !name)) throw new Error("The URL and the cookie name are required.");
    return interpolate(String(url));
  };
  const jar = {
    get: (url) => host("cookies.get", { url: target(url) }).map((cookie) => (
      { ...cookie, expires: cookie.expires === null ? "Infinity" : new Date(cookie.expires).toISOString() }
    )),
    set: (url, items) => {
      if (!Array.isArray(items)) throw new Error("setCookies needs a list of cookies.");
      host("cookies.set", { url: target(url), cookies: items.map((item) => cookieItem(item)) });
    },
    remove: (url, name) => { host("cookies.delete", { url: target(url), name }); },
  };
  const named = (url, name) => { target(url, name); return jar.get(url).filter((cookie) => cookie.key === name); };
  class CookieList extends HeaderList {
    all() { try { return jar.get(__s.req.url); } catch { return []; } }
    same(a, b) { return a === b; }
    toString() { return this.all().map((c) => `${c.key}=${c.value}`).join("; "); }
    add(cookie, callback) { return this.upsert(cookie, callback); }
    append(cookie, callback) { return this.upsert(cookie, callback); }
    upsert(cookie, callback) { return withCallback(() => jar.set(__s.req.url, [cookie]), callback); }
    remove(name, callback) { return withCallback(() => { if (name) jar.remove(__s.req.url, String(name)); }, callback); }
    delete(name, callback) { return this.remove(name, callback); }
    clear(callback) { return withCallback(() => jar.remove(__s.req.url), callback); }
    jar() {
      return {
        getCookie: (url, name, callback) => withCallback(() => named(url, name)[0] ?? null, callback),
        getCookies: (url, callback) => withCallback(() => jar.get(url), callback),
        hasCookie: (url, name, callback) => withCallback(() => named(url, name).length > 0, callback),
        setCookie: (url, item, ...rest) => withCallback(() => {
          const value = typeof rest[0] === "string" ? rest[0] : "";
          jar.set(url, [typeof item === "object" ? item : { key: item, value }]);
        }, rest.find((part) => typeof part === "function")),
        setCookies: (url, items, callback) => withCallback(() => jar.set(url, items), callback),
        deleteCookie: (url, name, callback) => withCallback(() => { target(url, name); jar.remove(url, String(name)); }, callback),
        deleteCookies: (url, callback) => withCallback(() => jar.remove(url), callback),
        clear: (callback) => withCallback(() => { host("cookies.clear", {}); }, callback),
      };
    }
  }
  bru.cookies = new CookieList();

  const fields = (value, encode) => {
    const out = [];
    const add = (key, item) => {
      if (item === undefined) return;
      if (Array.isArray(item)) item.forEach((part, i) => add(part && typeof part === "object" ? `${key}[${i}]` : `${key}[]`, part));
      else if (item instanceof Date) add(key, item.toISOString());
      else if (item && typeof item === "object") Object.entries(item).forEach(([name, part]) => add(`${key}[${name}]`, part));
      else out.push(`${encode(key)}=${encode(item === null ? "" : String(item))}`);
    };
    Object.entries(value).forEach(([key, item]) => add(key, item));
    return out.join("&");
  };
  const encodeQuery = (text) => encodeURIComponent(text)
    .replace(/%3A/g, ":").replace(/%24/g, "$").replace(/%2C/g, ",").replace(/%20/g, "+");
  const encodeForm = (text) => encodeURIComponent(text)
    .replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`).replace(/%20/g, "+");
  const requestUrl = ({ url, baseURL, params }) => {
    let full = String(url ?? "");
    if (baseURL && !/^([a-z][a-z\d+.-]*:)?\/\//i.test(full)) {
      full = full ? `${String(baseURL).replace(/\/+$/, "")}/${full.replace(/^\/+/, "")}` : String(baseURL);
    }
    const query = params ? fields(params, encodeQuery) : "";
    if (!query) return full;
    full = full.split("#")[0];
    return `${full}${full.includes("?") ? "&" : "?"}${query}`;
  };
  const sendRequest = (input) => {
    const options = typeof input === "string" ? { url: input } : { ...input };
    const method = String(options.method ?? "GET").toUpperCase();
    const headers = Object.entries(options.headers ?? {})
      .filter(([, value]) => value !== null && value !== undefined)
      .map(([name, value]) => [name, String(value)]);
    const header = (name) => headers.find(([key]) => same(key, name))?.[1];
    if (!header("accept")) headers.push(["Accept", "application/json, text/plain, */*"]);
    const { data } = options;
    let body = null;
    if (data !== null && typeof data === "object") {
      const form = (header("content-type") ?? "").includes("application/x-www-form-urlencoded");
      body = form ? fields(data, encodeForm) : JSON.stringify(data);
      if (!header("content-type")) headers.push(["Content-Type", "application/json"]);
    } else if (data !== null && data !== undefined) {
      body = String(data);
      if (!header("content-type")) headers.push(["Content-Type", "application/x-www-form-urlencoded"]);
    }
    const r = host("send", { ...copy(options), method, url: requestUrl(options), headers, body });
    const response = { status: r.status, statusText: r.statusText, headers: headerObject(r.headers), data: __parse(r.body), responseTime: r.time };
    const { validateStatus } = options;
    const valid = typeof validateStatus === "function" ? validateStatus(r.status) : r.status >= 200 && r.status < 300;
    if (valid || validateStatus === null) return response;
    const error = new Error(`Request failed with status code ${r.status}`);
    Object.defineProperty(error, "message", { enumerable: true });
    throw Object.assign(error, { code: r.status < 500 ? "ERR_BAD_REQUEST" : "ERR_BAD_RESPONSE", status: r.status, response });
  };
  bru.sendRequest = async (options, callback) => {
    let response;
    await withCallback(() => { response = sendRequest(options); return response; }, callback);
    return response;
  };
  bru.runRequest = async (path) => {
    const { runtime, global, environment, collection, iteration } = scopes;
    const { response: r, changes, console } = host("run", { path: String(path), scopes: { runtime, global, environment, collection, iteration } });
    for (const scope in changes) {
      for (const [name, value] of Object.entries(changes[scope])) {
        if (value.length) writers[scope].set(name, value[0]);
        else writers[scope].remove(name);
      }
    }
    __s.console.push(...console);
    return {
      status: r.status,
      statusText: r.statusText,
      headers: r.headers ? headerObject(r.headers) : null,
      data: r.body === undefined ? null : __parse(r.body),
      url: r.url ?? null,
      responseTime: r.time,
      duration: r.time,
      size: r.size,
      error: r.error ?? undefined,
    };
  };

  const axios = (first, second) => {
    const options = typeof first === "string" ? { ...second, url: first } : { ...first };
    try {
      const { status, headers, data } = sendRequest(options);
      return Promise.resolve({ status, headers, data });
    } catch (error) {
      const { url, method = "get", headers, data } = options;
      return Promise.reject(Object.assign(error, { isAxiosError: true, config: { url, method, headers, data } }));
    }
  };
  for (const method of ["get", "delete"]) axios[method] = (url, options) => axios({ ...options, url, method });
  for (const method of ["post", "put", "patch"]) axios[method] = (url, data, options) => axios({ ...options, url, data, method });

  let libraries;
  const loaded = new Map([["axios", axios]]);
  const library = (name) => {
    if (loaded.has(name)) return loaded.get(name);
    libraries ??= { __proto__: null, ...(0, eval)(librarySource)(native, info.folder), chai: () => ({ expect, assert, ...globalThis.chai }) };
    if (!libraries[name]) throw new Error(`Cannot find module ${name}`);
    loaded.set(name, libraries[name]());
    return loaded.get(name);
  };
  const requireFrom = (folder) => (name) => {
    name = String(name);
    if (!name.startsWith(".") && !name.startsWith(info.folder || ".")) return library(name);
    const file = native("module", { folder, name });
    if (loaded.has(file.path)) return loaded.get(file.path).exports;
    const module = { exports: {} };
    loaded.set(file.path, module);
    try {
      if (file.path.endsWith(".json")) module.exports = JSON.parse(file.code);
      else (0, eval)(`(function (module, exports, require) {${file.code}\n})`)(module, module.exports, requireFrom(file.folder));
    } catch (error) {
      loaded.delete(file.path);
      if (error instanceof Error) error.message = `${name}: ${error.message}`;
      throw error;
    }
    return module.exports;
  };
  globalThis.require = requireFrom(info.folder);

  const TEMPLATE_LIMIT = 1000000;
  const SAFE_OPTIONS = ["noEscape", "strict", "assumeObjects", "preventIndent", "ignoreStandalone", "explicitPartialContext", "knownHelpersOnly"];
  const render = ({ template, data, options }) => {
    if (template.length > TEMPLATE_LIMIT) throw new Error(`template exceeds maximum length of ${TEMPLATE_LIMIT} characters`);
    const { dangerouslyAllowAllOptions: all, ...given } = options || {};
    const blocked = all ? [] : Object.keys(given).filter((key) => !SAFE_OPTIONS.includes(key));
    for (const key of blocked) delete given[key];
    if (blocked.length) console.warn(`bru.visualize ignores the options ${blocked.join(", ")}. Use dangerouslyAllowAllOptions to allow them.`);
    return library("handlebars").create().compile(template, given)(data || {});
  };
  bru.visualize = (type, data) => {
    if (!type) throw new Error("visualization type is required");
    const show = (data) => { __s.visuals.push(JSON.parse(JSON.stringify({ type, data }))); };
    if (type === "table" && ["ag-grid", "react-table"].includes(data?.provider)) show(data);
    if (type !== "html") return;
    const content = typeof data?.template === "string" ? render(data) : data?.content;
    if (!content && typeof data?.template !== "string") throw new Error("html content or template is required");
    show({ name: data.name, content: String(content) });
  };
  bru.clearVisualizations = () => { __s.visuals = []; };

  const globals = {
    Ajv: () => library("ajv"),
    Buffer: () => library("buffer").Buffer,
    addFormats: () => library("ajv-formats"),
    jwt: () => library("jsonwebtoken"),
  };
  for (const name of ["atob", "btoa", "moment", "nanoid", "path", "tv4", "uuid"]) globals[name] = () => library(name);
  for (const name in globals) {
    const set = (value) => Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
    Object.defineProperty(globalThis, name, { configurable: true, set, get: () => { set(globals[name]()); return globalThis[name]; } });
  }
  globalThis.axios = axios;
  globalThis.crypto = {
    randomBytes: (size) => Buffer.from(native("random", { size })),
    getRandomValues: (list) => {
      const bytes = native("random", { size: list.byteLength });
      new Uint8Array(list.buffer, list.byteOffset, list.byteLength).set(bytes);
      return list;
    },
  };

  const pathKeys = (path) => {
    const keys = [];
    for (const [, double, single, index, name] of path.matchAll(/\["((?:\\"|[^"])*)"\]|\['((?:\\'|[^'])*)'\]|\[([^\]]*)\]|([^.[]+)/g)) {
      keys.push(double?.replaceAll('\\"', '"') ?? single?.replaceAll("\\'", "'") ?? index ?? name);
    }
    return keys;
  };
  const DRAFT = /^http:\/\/json-schema\.org\/draft-07\/schema#?$/;
  globalThis.__checks = ({ Assertion }, { eql }) => {
    Assertion.addProperty("json", function () {
      const plain = Array.isArray(this._obj) || Object.prototype.toString.call(this._obj) === "[object Object]";
      this.assert(plain, "expected #{this} to be JSON", "expected #{this} not to be JSON");
    });
    Assertion.addMethod("jsonBody", function (...args) {
      const [wanted, value] = args;
      if (!args.length) {
        const found = typeof this._obj === "object" && this._obj !== null;
        this.assert(found, "expected value to be a JSON body (object or array)", "expected value not to be a JSON body");
      } else if (args.length === 1 && typeof wanted === "object" && wanted !== null) {
        this.assert(eql(this._obj, wanted), "expected body to deeply equal given object", "expected body to not deeply equal given object");
      } else {
        let item = this._obj;
        const found = pathKeys(String(wanted)).every((key) => {
          const has = item !== null && item !== undefined && Object.hasOwn(Object(item), key);
          item = has ? item[key] : undefined;
          return has;
        });
        const same = args.length === 1 || eql(item, value);
        const end = `have nested property '${wanted}'${args.length === 1 ? "" : " equal to given value"}`;
        this.assert(found && same, `expected body to ${end}`, `expected body to not ${end}`);
      }
    });
    Assertion.addMethod("jsonSchema", function (schema, options) {
      const version = schema?.$schema;
      if (version && !DRAFT.test(version)) {
        throw new Error(`Unsupported JSON Schema version: "${version}". Tern supports only Draft-07 (http://json-schema.org/draft-07/schema#).`);
      }
      const ajv = new (library("ajv"))({ allErrors: true, ...options });
      library("ajv-formats")(ajv);
      let validate;
      try { validate = ajv.compile(schema); } catch (e) { throw new Error(`JSON schema compile error: ${e.message}`); }
      const valid = validate(this._obj);
      const text = JSON.stringify(this._obj);
      const errors = JSON.stringify(validate.errors);
      this.assert(valid, `expected ${text} to match JSON schema, validation errors: ${errors}`, `expected ${text} to not match JSON schema`);
    });
  };

  if (__s.res) {
    const r = __s.res;
    const parse = () => (__s.req.raw ? r.body : __parse(r.body));
    const headers = headerObject(r.headers);
    const res = (path, ...filters) => query(res.body, path, ...filters);
    globalThis.res = Object.assign(res, {
      status: r.status,
      statusText: r.statusText,
      url: r.url,
      headers,
      body: parse(),
      responseTime: r.time,
      headerList: new HeaderList(() => Object.entries(headers)),
      getStatus: () => r.status,
      getStatusText: () => r.statusText,
      getUrl: () => r.url,
      getHeader: (n) => headers[String(n).toLowerCase()],
      getHeaders: () => headers,
      getBody: parse,
      getResponseTime: () => r.time,
      getDataBuffer: () => Buffer.from(native("body", { body: r.body }), "base64"),
      setBody: (body) => {
        r.body = body === null || body === undefined ? "" : __text(body);
        r.size = utf8(r.body);
        res.body = parse();
      },
      getSize: () => {
        const lines = [`HTTP/1.1 ${r.status} ${r.statusText}`, ...r.headers.map(([k, v]) => `${k}: ${v}`), "", ""];
        const header = utf8(lines.join("\r\n"));
        return { header, body: r.size, total: header + r.size };
      },
    });
  }
}
