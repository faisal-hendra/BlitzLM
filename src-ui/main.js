// BlitzLM launcher frontend (vanilla JS, Tauri global API).
// Logic mirrors DESIGN.md: 0 models -> import prompt, 1 -> auto-load,
// >=2 -> picker. The chat itself is the llama.cpp web UI served by
// llama-server, shown in a second native window ("chat").
const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

const $ = (id) => document.getElementById(id);
const els = {
  statusText: $("status-text"),
  statusDot: $("status-dot"),
  progress: $("progress"),
  empty: $("empty-state"),
  library: $("library"),
  list: $("model-list"),
  start: $("btn-start"),
  stop: $("btn-stop"),
  chat: $("btn-chat"),
  ctx: $("set-ctx"),
  ngl: $("set-ngl"),
  port: $("set-port"),
  effort: $("set-effort"),
  effortRow: $("effort-row"),
  note: $("server-note"),
};

let state = null;
let selectedId = null;
let busy = false;

function setStatus(text, kind = "idle") {
  els.statusText.textContent = text;
  els.statusDot.className = "dot " + kind;
}
function fmtBytes(n) {
  if (!n) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return `${v.toFixed(i ? 1 : 0)} ${units[i]}`;
}
function selectedModel() {
  return state?.models.find((m) => m.id === selectedId) ?? null;
}
function settings() {
  return {
    ctx: Math.max(512, parseInt(els.ctx.value || "65536", 10)),
    ngl: Math.max(0, parseInt(els.ngl.value || "99", 10)),
    port: Math.min(65535, Math.max(1024, parseInt(els.port.value || "8080", 10))),
    effort: els.effort.value || "medium",
  };
}

function render() {
  const running = !!state?.server_running;
  els.empty.hidden = state.models.length !== 0;
  els.library.hidden = state.models.length === 0;
  els.list.innerHTML = "";
  for (const m of state.models) {
    const li = document.createElement("li");
    if (m.id === selectedId) li.classList.add("selected");
    li.onclick = () => { selectedId = m.id; render(); };
    const name = document.createElement("span");
    name.className = "mname";
    name.textContent = m.name;
    const meta = document.createElement("span");
    meta.className = "meta";
    meta.textContent = [m.arch, m.quant, fmtBytes(m.size)].filter(Boolean).join(" · ");
    li.append(name, meta);
    const spacer = document.createElement("span");
    spacer.className = "badge spacer";
    li.appendChild(spacer);
    if (m.has_mmproj) li.appendChild(badge("Vision", "vision"));
    li.appendChild(badge(m.needs_fork ? "Fork runtime" : "Upstream runtime", m.needs_fork ? "fork" : ""));
    els.list.appendChild(li);
  }
  const model = selectedModel();
  els.effortRow.hidden = !(model && model.is_bonsai);
  els.start.disabled = busy || !model || running;
  els.stop.disabled = busy || running;
  els.chat.disabled = busy || !running;
  if (running) {
    els.note.textContent =
      "A llama.cpp server is already running — open the chat window, or stop it to start a different model.";
  } else {
    els.note.textContent = "";
  }
}
function badge(text, cls) {
  const s = document.createElement("span");
  s.className = "badge " + cls;
  s.textContent = text;
  return s;
}

async function refresh(autoStartSingle = true) {
  state = await invoke("get_state");
  if (!selectedId || !state.models.some((m) => m.id === selectedId)) {
    selectedId = (state.last_model_id && state.models.some((m) => m.id === state.last_model_id))
      ? state.last_model_id
      : (state.models[0]?.id ?? null);
  }
  if (state.server_running) {
    setStatus("Server already running on port " + state.port, "ok");
  } else if (state.models.length === 0) {
    setStatus("No models imported yet", "idle");
  } else {
    setStatus(`${state.models.length} model${state.models.length > 1 ? "s" : ""} available`, "idle");
  }
  render();
  if (autoStartSingle && !state.server_running && state.models.length === 1 && selectedId) {
    startSelected();
  }
}

async function startSelected() {
  const model = selectedModel();
  if (!model || busy) return;
  busy = true;
  els.progress.hidden = false;
  els.progress.value = 0;
  setStatus(`Starting ${model.name}…`, "busy");
  render();
  try {
    const s = settings();
    const result = await invoke("start_model", {
      modelId: model.id, ctx: s.ctx, ngl: s.ngl, port: s.port, effort: s.effort,
    });
    setStatus(result === "attached"
      ? "Attached to the already-running server"
      : "Server running — chat window opened", "ok");
    await invoke("open_chat", { port: s.port });
  } catch (e) {
    setStatus("Failed to start: " + e, "err");
  } finally {
    busy = false;
    els.progress.hidden = true;
    await refresh(false).catch(() => {});
  }
}

async function importViaDialog() {
  const move = ($("import-move").checked || $("import-move-lib").checked);
  setStatus("Waiting for file selection…", "busy");
  try {
    const names = await invoke("pick_and_import", { mode: move ? "move" : "clone" });
    if (names && names.length) {
      setStatus(`Imported: ${names.join(", ")}`, "ok");
    } else {
      setStatus("Import cancelled", "idle");
    }
  } catch (e) {
    setStatus("Import failed: " + e, "err");
  }
  await refresh(false).catch(() => {});
}

$("btn-import").onclick = importViaDialog;
$("btn-import-empty").onclick = importViaDialog;
$("btn-start").onclick = startSelected;
$("btn-stop").onclick = async () => {
  try { await invoke("stop_server"); setStatus("Server stopped", "idle"); }
  catch (e) { setStatus("Stop failed: " + e, "err"); }
  await refresh(false).catch(() => {});
};
$("btn-chat").onclick = async () => {
  try { await invoke("open_chat", { port: settings().port }); }
  catch (e) { setStatus("Could not open chat: " + e, "err"); }
};
$("btn-folder").onclick = () => invoke("open_data_dir").catch(() => {});

// Runtime download progress from Rust.
listen("download-progress", (e) => {
  const { channel, downloaded, total } = e.payload;
  const pct = total > 0 ? Math.round((downloaded / total) * 100) : 0;
  els.progress.value = pct;
  setStatus(`Downloading llama.cpp (${channel})… ${fmtBytes(downloaded)}${total ? " / " + fmtBytes(total) : ""} (${pct}%)`, "busy");
}).catch(() => {});

// Drag & drop GGUF files onto the window (Tauri window drag-drop event).
try {
  const win = window.__TAURI__.window.getCurrentWindow();
  win.onDragDropEvent(async (ev) => {
    if (ev.payload.type !== "drop") return;
    const paths = (ev.payload.paths || []).filter((p) => p.toLowerCase().endsWith(".gguf"));
    if (!paths.length) return;
    setStatus(`Importing ${paths.length} file(s)…`, "busy");
    try {
      const move = $("import-move").checked || $("import-move-lib").checked;
      await invoke("import_paths", { paths, mode: move ? "move" : "clone" });
      setStatus("Import complete", "ok");
    } catch (e) {
      setStatus("Import failed: " + e, "err");
    }
    await refresh(false).catch(() => {});
  }).catch(() => {});
} catch (_) { /* drag & drop optional */ }

refresh().catch((e) => setStatus("Failed to load BlitzLM state: " + e, "err"));
