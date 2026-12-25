"use strict";

// ---------------------------------------------------------------- helpers

const $ = (id) => document.getElementById(id);

/** Build an element. Text is always set as text, never parsed as HTML. */
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === false) continue;
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "class") node.className = value;
    else if (key === "css") for (const [k, v] of Object.entries(value)) node.style.setProperty(k, v);
    else if (key in node && key !== "list") node[key] = value;
    else node.setAttribute(key, value);
  }
  node.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return node;
}

const panel = (title, ...children) => el("section", { class: "panel" }, el("h2", {}, title), ...children);
const plural = (n, word) => `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;

async function api(url, body) {
  const options = body === undefined ? {} : {
    method: "POST",
    headers: { "X-Navi": "1", "Content-Type": "application/json" },
    body: JSON.stringify(body),
  };
  let response;
  try {
    response = await fetch(url, options);
  } catch {
    throw new Error("Can't reach the bot. Is it still running?");
  }
  const text = await response.text();
  let data;
  try { data = JSON.parse(text); } catch { data = { error: text }; }
  if (response.status === 401 && url !== "/api/login") showLogin();
  if (!response.ok) throw new Error(data.error || `Request failed (${response.status})`);
  return data;
}

function toast(message, error = false) {
  const node = el("div", { class: error ? "toast error" : "toast" }, message);
  $("toasts").append(node);
  setTimeout(() => node.remove(), error ? 8000 : 3500);
}

/** Run a button's action: disable it meanwhile, then report how it went. */
async function run(button, work, success) {
  if (button) button.disabled = true;
  try {
    const result = await work();
    const message = typeof success === "function" ? success(result) : success;
    if (message) toast(message);
    return true;
  } catch (e) {
    toast(e.message, true);
    return false;
  } finally {
    if (button) button.disabled = false;
  }
}

function openDialog(title, body, ...buttons) {
  const dialog = $("dialog");
  dialog.replaceChildren(
    el("h2", {}, title),
    el("div", { class: "body" }, body),
    el("div", { class: "bar" }, ...buttons, el("button", { onclick: () => dialog.close() }, buttons.length ? "Cancel" : "Close")),
  );
  dialog.showModal();
  return dialog;
}

function confirmDialog(title, message, label, work) {
  const button = el("button", { class: "danger", onclick: async () => { if (await run(button, work)) $("dialog").close(); } }, label);
  openDialog(title, el("p", {}, message), button);
}

function duration(seconds) {
  const d = Math.floor(seconds / 86400), h = Math.floor(seconds / 3600) % 24, m = Math.floor(seconds / 60) % 60;
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`;
}

// ---------------------------------------------------------------- app shell

const VIEWS = [
  { id: "home", key: "h", label: "Home", show: showHome, hint: "Updates every 5 seconds" },
  { id: "logs", key: "l", label: "Logs", show: showLogs, hint: "/=filter" },
  { id: "config", key: "c", label: "Config", show: showConfig, hint: "Changes save as soon as you leave a field" },
  { id: "plugins", key: "p", label: "Plugins", show: showPlugins, hint: "/=search" },
  { id: "commands", key: "m", label: "Commands", show: showCommands, hint: "/=search" },
  { id: "server", key: "v", label: "Server", show: showServer, hint: "Press u to refresh from Discord" },
  { id: "database", key: "b", label: "Database", show: showDatabase, hint: "/=search" },
];
const THEMES = ["mocha", "macchiato", "frappe", "latte"];
const ACTIONS = [
  { key: "r", label: "Reload", run: (b) => run(b, () => api("/api/reload", {}), (r) => r.message).then(route) },
  { key: "u", label: "Refresh", run: (b) => run(b, () => api("/api/refresh", {}), "Refreshed from Discord").then(route) },
  { key: "t", label: "Theme", run: nextTheme },
  { key: "?", label: "Keys", run: showKeys },
  { key: "", label: "Sign out", run: async () => { await api("/api/logout", {}).catch(() => {}); showLogin(); } },
];

let current = null;   // the view on screen
let leaveView = null; // stops the current view's timers
let visit = 0;        // goes up on every navigation, so slow responses can be ignored
let statusTimer = null;

function setTheme(name) {
  document.documentElement.dataset.theme = name;
  localStorage.setItem("navi-theme", name);
}

function nextTheme() {
  const next = THEMES[(THEMES.indexOf(document.documentElement.dataset.theme) + 1) % THEMES.length];
  setTheme(next);
  toast(`Catppuccin ${next[0].toUpperCase()}${next.slice(1)}`);
}

function showKeys() {
  const rows = [...VIEWS, ...ACTIONS.filter((a) => a.key), { key: "/", label: "Jump to the search box" }];
  openDialog("Keys", el("dl", {}, rows.flatMap((r) => [el("dt", {}, r.key), el("dd", {}, r.label)])));
}

function showLogin() {
  leaveView?.();
  leaveView = null;
  current = null;
  visit++;
  clearInterval(statusTimer);
  statusTimer = null;
  logStream?.close();
  logStream = null;
  $("dialog").close();
  $("app").hidden = true;
  $("view").replaceChildren();
  $("login").hidden = false;
  $("password").focus();
}

function showApp(status) {
  $("login").hidden = true;
  $("app").hidden = false;
  drawStatus(status);
  statusTimer ??= setInterval(refreshStatus, 5000);
  startLogs();
  route();
}

let status = null;

function drawStatus(s) {
  status = s;
  $("version").textContent = `v${s.version}`;
  $("online").textContent = s.connected ? `● Online as ${s.bot_name}` : "● Not connected";
  $("online").className = s.connected ? "green" : "red";
  $("uptime").textContent = `up ${duration(s.uptime)}`;
}

async function refreshStatus() {
  if (document.hidden) return;
  try {
    drawStatus(await api("/api/status"));
    current?.onStatus?.();
  } catch {
    $("online").textContent = "● Lost contact with the bot";
    $("online").className = "red";
  }
}

/** Show the view named in the address, e.g. #config/leveling */
async function route() {
  if ($("app").hidden) return;
  const [id, ...rest] = location.hash.slice(1).split("/");
  const view = VIEWS.find((v) => v.id === id) || VIEWS[0];
  leaveView?.();
  leaveView = null;
  const mine = ++visit;
  const sameView = current?.id === view.id;
  current = { id: view.id };
  for (const button of $("views").children) {
    if (button.dataset.id === view.id) {
      button.setAttribute("aria-current", "page");
      button.scrollIntoView({ block: "nearest", inline: "nearest" });
    } else button.removeAttribute("aria-current");
  }
  $("hint").textContent = `${view.hint}  ?=keys`;
  if (!sameView) $("view").replaceChildren(el("p", { class: "dim" }, "Loading…"));
  // Views draw only while they are still the one on screen
  const draw = (...nodes) => { if (mine === visit) $("view").replaceChildren(...nodes.filter(Boolean)); return mine === visit; };
  try {
    await view.show(draw, rest.map(decodeURIComponent).join("/"));
  } catch (e) {
    draw(panel(view.label, el("p", { class: "red" }, e.message), el("button", { onclick: route }, "Try again")));
  }
}

/** Repeat something while this view stays open. */
function every(ms, work) {
  const timer = setInterval(() => { if (!document.hidden) work(); }, ms);
  leaveView = () => clearInterval(timer);
}

// ---------------------------------------------------------------- home

function activityChart(history) {
  const peak = Math.max(...history.map((h) => h.messages), 1);
  const total = history.reduce((sum, h) => sum + h.messages, 0);
  const bars = history.map((h, i) => {
    const ago = history.length - 1 - i;
    const when = ago ? `${ago} min ago` : "this minute";
    return el("i", {
      title: `${when}: ${plural(h.messages, "message")}, ${plural(h.commands, "command")}`,
      css: { "--h": `${(h.messages / peak) * 100}%` },
    });
  });
  return panel(`Messages per minute (peak ${peak})`,
    el("div", { class: "chart", role: "img", "aria-label": `${total} messages in the last hour, at most ${peak} in one minute` }, bars),
    el("div", { class: "axis" }, el("span", {}, "1 hour ago"), el("span", {}, "now")));
}

function widget(w) {
  if (w.error) return panel(w.title, el("p", { class: "red wrap" }, w.error));
  return panel(w.title, w.blocks.map((b) => {
    switch (b.type) {
      case "stat": return el("div", { class: "stat" }, el("span", {}, b.label), el("b", {}, b.value));
      case "text": return el("p", { class: "wrap" }, b.text);
      case "bar": {
        const share = b.max > 0 ? Math.min(Math.max(b.value / b.max, 0), 1) * 100 : 0;
        return el("div", {},
          el("div", { class: "stat" }, el("span", {}, b.label), el("b", {}, b.value.toLocaleString())),
          el("div", { class: "meter" }, el("i", { css: { "--w": `${share}%` } })));
      }
      case "table": return el("div", { class: "scroll" }, table(b.columns, b.rows.map((r) => r.map((c) => el("td", {}, c)))));
    }
  }));
}

function table(columns, rows) {
  return el("table", {},
    el("thead", {}, el("tr", {}, columns.map((c) => el("th", { scope: "col", class: c === "Members" ? "num" : "" }, c)))),
    el("tbody", {}, rows.map((cells) => el("tr", {}, cells))));
}

async function showHome(draw) {
  const refresh = async () => {
    const widgets = await api("/api/widgets");
    const servers = status.guilds.map((g) => `${g.name} (${plural(g.members, "member")})`).join(", ");
    draw(
      panel("Status", el("dl", {},
        el("dt", {}, "Server"), el("dd", {}, servers || "-"),
        el("dt", {}, "Plugins"),
        el("dd", { class: status.failed.length ? "red" : "green" },
          status.ready ? status.plugins : "Waiting for the bot to connect",
          status.failed.length ? el("a", { href: "#plugins" }, ` See ${status.failed.join(", ")}`) : null),
        el("dt", {}, "Activity"),
        el("dd", {}, `${plural(status.total.messages, "message")}, ${plural(status.total.commands, "command")} since start`))),
      activityChart(status.history),
      el("div", { class: "grid" }, widgets.map(widget)));
  };
  await refresh();
  every(5000, () => refresh().catch(() => {}));
}

// ---------------------------------------------------------------- logs

const MAX_LINES = 1000;
let logStream = null;
let logLines = [];
let logFilter = "";
let logLevel = "all";

function startLogs() {
  if (logStream) return;
  const last = logLines.at(-1)?.id ?? 0;
  logStream = new EventSource(`/api/logs?after=${last}`);
  logStream.onmessage = (event) => {
    const line = JSON.parse(event.data);
    if (line.id <= (logLines.at(-1)?.id ?? 0)) return;
    logLines.push(line);
    if (logLines.length > MAX_LINES) logLines.shift();
    const box = $("log");
    if (box && logMatches(line)) {
      const following = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
      box.append(logRow(line));
      if (box.childElementCount > MAX_LINES) box.firstChild.remove();
      if (following) box.scrollTop = box.scrollHeight;
    }
  };
  logStream.onerror = () => {
    // The browser retries dropped connections itself, but gives up on refusals
    if (logStream?.readyState === EventSource.CLOSED) {
      logStream = null;
      setTimeout(() => { if (!$("app").hidden) startLogs(); }, 5000);
    }
  };
}

const logMatches = (line) =>
  (logLevel === "all" || line.level === logLevel || (logLevel === "warn" && line.level === "error")) &&
  line.text.toLowerCase().includes(logFilter);

function logRow(line) {
  const tag = line.text.match(/^\[[^\]]+\]/)?.[0] ?? "";
  const time = new Date(line.time);
  return el("div", { class: `log ${line.level}` },
    el("time", { title: time.toLocaleString() }, time.toLocaleTimeString([], { hour12: false })),
    ` [${line.level[0].toUpperCase()}] `,
    el("span", { class: "magenta" }, tag),
    line.text.slice(tag.length));
}

async function showLogs(draw) {
  const box = el("div", { id: "log", tabIndex: 0 });
  const fill = () => {
    box.replaceChildren(...logLines.filter(logMatches).map(logRow));
    box.scrollTop = box.scrollHeight;
  };
  const search = el("input", { type: "search", placeholder: "Filter", "aria-label": "Filter logs", value: logFilter,
    oninput: () => { logFilter = search.value.toLowerCase(); fill(); } });
  const levels = [["all", "All"], ["warn", "Problems"], ["error", "Errors"]].map(([level, label]) =>
    el("button", { "aria-pressed": String(logLevel === level), onclick: (e) => {
      logLevel = level;
      for (const b of levels) b.setAttribute("aria-pressed", String(b === e.currentTarget));
      fill();
    } }, label));
  draw(el("div", { class: "logs" }, el("div", { class: "bar" }, search, levels), panel("Navi Logs", box)));
  fill();
}

// ---------------------------------------------------------------- config

let discord = { channels: [], categories: [], roles: [] };

/** A stored value the way a person would name it. */
function displayValue(schema, value) {
  if (!value) return el("span", { class: "dim" }, "(not set)");
  const named = (list, mark) => { const hit = list.find((c) => c[0] === value); return hit && mark + hit[1]; };
  switch (schema.field_type) {
    case "channel": return el("span", { class: "cyan" }, named(discord.channels, "#") ?? `${value} (unknown)`);
    case "category": return named(discord.categories, "") ?? `${value} (unknown)`;
    case "role": {
      const role = discord.roles.find((r) => r.id === value);
      return role ? el("span", {}, swatch(role), `@${role.name}`) : `${value} (unknown)`;
    }
    case "boolean": return value === "true" ? "on" : "off";
    default: return value;
  }
}

const swatch = (role) => el("span", { class: "swatch", css: role.color.some(Boolean) ? { background: `rgb(${role.color.join()})` } : {} });

/** An input for one setting. `onsave` gets the new value as a string. */
function control(schema, value, id, onsave) {
  const options = {
    channel: () => discord.channels.map(([v, name]) => [v, `#${name}`]),
    category: () => discord.categories,
    role: () => discord.roles.map((r) => [r.id, `@${r.name}`]),
    enum: () => schema.enum_options.map((o) => [o, o]),
  }[schema.field_type]?.();
  if (options) {
    const list = [["", "(not set)"], ...options];
    if (!list.some((o) => o[0] === value)) list.push([value, `${value} (unknown)`]);
    return el("select", { id, onchange: (e) => onsave(e.target.value) },
      list.map(([v, label]) => el("option", { value: v, selected: v === value }, label)));
  }
  if (schema.field_type === "boolean") {
    return el("label", { class: "switch" },
      el("input", { id, type: "checkbox", checked: value === "true", "aria-label": schema.name, onchange: (e) => onsave(String(e.target.checked)) }), el("span"));
  }
  const number = schema.field_type === "number";
  return el("input", { id, type: number ? "number" : "text", step: number ? "any" : undefined, value,
    onchange: (e) => onsave(e.target.value), onkeydown: (e) => { if (e.key === "Enter") e.target.blur(); } });
}

function settingField(plugin, field) {
  const id = `set-${field.key}`;
  if (field.field_type === "list") return listField(plugin, field);
  const note = el("div", { class: "note", role: "status" });
  const input = control(field, field.default_value, id, async (value) => {
    note.className = "note dim";
    note.textContent = "Saving…";
    try {
      await api("/api/config", { plugin, key: field.key, value });
      note.className = "note green";
      note.textContent = "✓ Saved";
      setTimeout(() => { if (note.textContent === "✓ Saved") note.textContent = ""; }, 2500);
    } catch (e) {
      note.className = "note red";
      note.textContent = e.message;
    }
  });
  return el("div", { class: "field" },
    el("label", { htmlFor: id }, field.name), el("div", { class: "dim" }, field.description), input, note);
}

function listField(plugin, field) {
  const send = (body) => api("/api/list", { plugin, key: field.key, ...body });
  const edit = (item, index) => {
    const values = { ...item };
    const form = field.item_schema.map((sub) => el("div", { class: "field" },
      el("label", { htmlFor: `item-${sub.key}` }, sub.name),
      control(sub, values[sub.key] ?? "", `item-${sub.key}`, (v) => { values[sub.key] = v; })));
    const save = el("button", { class: "primary", onclick: async () => {
      const body = index === undefined ? { op: "add", item: values } : { op: "update", index, item: values, was: item };
      if (await run(save, () => send(body), "Saved")) { $("dialog").close(); route(); }
    } }, "Save");
    openDialog(index === undefined ? `${field.name}: new item` : `${field.name}: item #${index + 1}`, form, save);
  };
  const rows = field.list_items.map((item, index) => [
    ...field.item_schema.map((sub) => el("td", { class: "wrap" }, displayValue(sub, item[sub.key]))),
    el("td", { class: "tools" },
      el("button", { onclick: () => edit(item, index) }, "Edit"), " ",
      el("button", { class: "danger", onclick: () => confirmDialog("Delete item", `Delete item #${index + 1} from ${field.name}?`, "Delete",
        async () => { await send({ op: "delete", index, was: item }); route(); }) }, "Delete")),
  ]);
  return el("div", { class: "field" },
    el("div", { class: "name" }, field.name), el("div", { class: "dim" }, field.description),
    rows.length
      ? el("div", { class: "scroll" }, table([...field.item_schema.map((s) => s.name), ""], rows))
      : el("p", { class: "dim" }, "Nothing here yet."),
    el("div", { class: "bar" }, el("button", { onclick: () => edit({}) }, "+ Add")));
}

async function showConfig(draw, wanted) {
  const data = await api("/api/config");
  discord = data;
  const names = Object.keys(data.plugins).sort();
  if (!names.length) return draw(panel("Settings", el("p", { class: "dim" }, "No settings yet. They appear once plugins have loaded.")));
  const name = names.includes(wanted) ? wanted : names[0];
  draw(el("div", { class: "split" },
    el("nav", { class: "panel", "aria-label": "Plugins" }, el("h2", {}, "Plugins"), el("div", {}, names.map((n) =>
      el("button", { class: "row-btn", "aria-current": n === name ? "page" : undefined, onclick: () => { location.hash = `config/${encodeURIComponent(n)}`; } }, el("span", {}, n))))),
    panel(`⚙ ${name}`, data.plugins[name].fields.map((f) => settingField(name, f)))));
}

// ---------------------------------------------------------------- plugins

let pluginTab = "installed";

async function showPlugins(draw) {
  const tabs = el("div", { class: "bar" }, [["installed", "Installed"], ["community", "Community"]].map(([id, label]) =>
    el("button", { "aria-pressed": String(pluginTab === id), onclick: () => { pluginTab = id; route(); } }, label)));
  const installed = await api("/api/plugins");
  const act = (button, id, action, message) => run(button, () => api(`/api/plugins/${encodeURIComponent(id)}/${action}`, {}), message).then(route);

  if (pluginTab === "community") {
    draw(tabs, el("p", { class: "dim" }, "Fetching the plugin list…"));
    const catalog = await api("/api/catalog");
    const grid = el("div", { class: "grid" });
    const search = el("input", { type: "search", placeholder: "Search", "aria-label": "Search plugins", oninput: () => fill() });
    const fill = () => {
      const want = search.value.toLowerCase();
      grid.replaceChildren(...catalog
        .filter((p) => [p.name, p.description, ...p.tags].join(" ").toLowerCase().includes(want))
        .map((p) => {
          const mine = installed.find((i) => i.id === p.id);
          const update = mine?.version && mine.version !== p.version;
          const install = el("button", { class: mine && !update ? "" : "primary", onclick: () => act(install, p.id, "install", `${p.name} installed`) },
            update ? `Update to v${p.version}` : mine ? "Reinstall" : "Install");
          return el("section", { class: "panel card" }, el("h2", {}, mine ? (update ? "update available" : "installed") : "available"),
            el("h3", {}, p.name), el("p", { class: "dim" }, `v${p.version} by ${p.author}`), el("p", { class: "wrap" }, p.description),
            el("p", { class: "yellow" }, p.tags.join(", ")), el("div", { class: "bar" }, install));
        }));
    };
    fill();
    return draw(tabs, el("p", { class: "dim" }, "Plugins can do anything the bot can do, so only install ones you trust."), el("div", { class: "bar" }, search), grid);
  }

  const color = { loaded: "green", failed: "red", disabled: "dim", pending: "yellow" };
  draw(tabs, el("div", { class: "grid" }, installed.map((p) => {
    const off = p.state === "disabled";
    const toggle = el("button", { onclick: () => act(toggle, p.id, off ? "enable" : "disable", `${p.id} is ${off ? "on" : "off"}`) }, off ? "Turn on" : "Turn off");
    return el("section", { class: "panel card" }, el("h2", { class: color[p.state] }, p.state),
      el("h3", {}, p.id),
      el("p", { class: "dim" }, plural(p.commands, "slash command"), p.version ? `, v${p.version}` : ""),
      p.error && el("p", { class: "red wrap" }, p.error),
      el("div", { class: "bar" }, toggle,
        p.has_config && el("button", { onclick: () => { location.hash = `config/${encodeURIComponent(p.id)}`; } }, "Settings"),
        el("button", { onclick: async () => {
          await run(null, async () => {
            const { source } = await api(`/api/plugins/${encodeURIComponent(p.id)}/source`);
            openDialog(`${p.id}.lua`, el("pre", {}, source));
          });
        } }, "Code"),
        el("button", { class: "danger", onclick: () => confirmDialog("Delete plugin", `Delete plugins/${p.id}.lua? Its saved data is kept.`, "Delete",
          async () => { await api(`/api/plugins/${encodeURIComponent(p.id)}/remove`, {}); route(); }) }, "Delete")));
  })));
}

// ---------------------------------------------------------------- commands

async function showCommands(draw) {
  const commands = await api("/api/commands");
  const list = el("div");
  const search = el("input", { type: "search", placeholder: "Search", "aria-label": "Search commands", oninput: () => fill() });
  const fill = () => {
    const want = search.value.toLowerCase();
    const groups = new Map();
    for (const c of commands) {
      if (!`${c.usage} ${c.description}`.toLowerCase().includes(want)) continue;
      if (!groups.has(c.plugin)) groups.set(c.plugin, []);
      groups.get(c.plugin).push(c);
    }
    list.replaceChildren(...[...groups].map(([plugin, items]) => panel(plugin, items.map((c) =>
      el("div", { class: "field" },
        el("div", {}, el("b", { class: "cyan" }, c.usage), c.options.map((o) =>
          el("span", { class: "dim", title: o.description }, o.required ? ` <${o.name}>` : ` [${o.name}]`))),
        el("div", {}, c.description))))));
    if (!groups.size) list.replaceChildren(el("p", { class: "dim" }, "No commands found."));
  };
  fill();
  draw(el("div", { class: "bar" }, search), list);
}

// ---------------------------------------------------------------- server

async function showServer(draw) {
  const data = await api("/api/config");
  const roles = data.roles.filter((r) => r.name !== "@everyone").sort((a, b) => b.members - a.members);
  const most = Math.max(...roles.map((r) => r.members), 1);
  draw(
    panel(`Roles (${roles.length})`, el("div", { class: "scroll" }, table(["Role", "Members", ""], roles.map((r) => [
      el("td", {}, swatch(r), r.name),
      el("td", { class: "num" }, r.members.toLocaleString()),
      el("td", { css: { width: "45%" } }, el("div", { class: "meter" }, el("i", { css: { "--w": `${(r.members / most) * 100}%` } }))),
    ])))),
    el("div", { class: "grid" },
      panel(`Text channels (${data.channels.length})`, data.channels.map(([id, name]) => el("div", { title: id }, `#${name}`))),
      panel(`Categories (${data.categories.length})`, data.categories.map(([id, name]) => el("div", { title: id }, name)))));
}

// ---------------------------------------------------------------- database

async function showDatabase(draw) {
  let offset = 0;
  const box = el("div");
  const search = el("input", { type: "search", placeholder: "Search keys and values", "aria-label": "Search the database" });
  let typing;
  search.oninput = () => { clearTimeout(typing); typing = setTimeout(() => { offset = 0; load().catch((e) => toast(e.message, true)); }, 250); };

  const open = (key, value) => {
    if (key.startsWith("config:")) return openDialog(key, [el("pre", {}, value), el("p", { class: "dim" }, "Settings are changed in the Config view.")]);
    const text = el("textarea", { value, "aria-label": "Value" });
    const save = el("button", { class: "primary", onclick: async () => {
      if (await run(save, () => api("/api/db", { key, value: text.value }), "Saved")) { $("dialog").close(); load(); }
    } }, "Save");
    const remove = el("button", { class: "danger", onclick: () => confirmDialog("Delete entry", `Delete ${key}? This can't be undone.`, "Delete",
      async () => { await api("/api/db", { key, value: null }); load(); }) }, "Delete");
    openDialog(key, text, save, remove);
  };

  let latest = 0;
  const load = async () => {
    const mine = ++latest;
    const page = await api(`/api/db?q=${encodeURIComponent(search.value)}&offset=${offset}`);
    if (mine !== latest) return; // a newer search has started
    const end = offset + page.rows.length;
    const move = (by) => () => { offset += by; load().catch((e) => toast(e.message, true)); };
    box.replaceChildren(panel(`Entries (${page.total.toLocaleString()})`,
      el("div", { class: "scroll" }, table(["Key", "Value"], page.rows.map(([key, value]) => [
        el("td", {}, el("button", { class: "link clip", title: key, onclick: () => open(key, value) }, key)),
        el("td", {}, el("div", { class: "clip" }, value)),
      ]))),
      el("div", { class: "bar" },
        el("button", { disabled: offset === 0, onclick: move(-50) }, "← Previous"),
        el("span", { class: "dim" }, page.total ? `${offset + 1}-${end} of ${page.total.toLocaleString()}` : "Nothing found"),
        el("button", { disabled: end >= page.total, onclick: move(50) }, "Next →"))));
  };
  await load();
  draw(el("div", { class: "bar" }, search, el("a", { href: "/api/backup", download: "" }, "Download backup")), box);
}

// ---------------------------------------------------------------- start

for (const v of VIEWS) {
  $("views").append(el("button", { class: "row-btn", "data-id": v.id, onclick: () => { location.hash = v.id; } }, el("span", {}, v.label), el("span", { class: "key" }, v.key)));
}
for (const a of ACTIONS) {
  $("action-list").append(el("button", { class: "row-btn", onclick: (e) => a.run(e.currentTarget) }, el("span", {}, a.label), el("span", { class: "key" }, a.key)));
}

const savedTheme = localStorage.getItem("navi-theme");
if (THEMES.includes(savedTheme)) setTheme(savedTheme);

window.addEventListener("hashchange", route);
document.addEventListener("visibilitychange", () => { if (!document.hidden && statusTimer) refreshStatus(); });

document.addEventListener("keydown", (e) => {
  if ($("app").hidden || $("dialog").open || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.target.matches("input, select, textarea")) {
    if (e.key === "Escape") e.target.blur();
    return;
  }
  const view = VIEWS.find((v) => v.key === e.key);
  const action = ACTIONS.find((a) => a.key && a.key === e.key);
  if (view) location.hash = view.id;
  else if (action) action.run();
  else if (e.key === "/") $("view").querySelector("input[type=search]")?.focus();
  else return;
  e.preventDefault();
});

$("login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const button = e.target.querySelector("button");
  button.disabled = true;
  $("login-error").textContent = "";
  try {
    await api("/api/login", { password: $("password").value });
    $("password").value = "";
    showApp(await api("/api/status"));
  } catch (error) {
    $("login-error").textContent = error.message;
    $("password").select();
  } finally {
    button.disabled = false;
  }
});

api("/api/status").then(showApp, (e) => {
  showLogin();
  if (!/sign in/.test(e.message)) $("login-error").textContent = e.message;
});
