import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

// BlitzLM launcher UI (React). Mirrors DESIGN.md startup rules:
// 0 models -> import prompt, 1 -> auto-load, >=2 -> picker. The chat
// itself is the llama.cpp web UI, opened in a native window by the
// backend (open_chat) once the server is healthy.
export default function App() {
  const [state, setState] = useState(null);
  const [selectedId, setSelectedId] = useState(null);
  const [status, setStatus] = useState({ text: "Starting…", kind: "idle" });
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(null); // {downloaded,total,channel}
  const [moveOnImport, setMoveOnImport] = useState(false);
  const [ctx, setCtx] = useState(65536);
  const [ngl, setNgl] = useState(99);
  const [port, setPort] = useState(8080);
  const [effort, setEffort] = useState("medium");
  const autoStarted = useRef(false);

  const selected = state?.models?.find((m) => m.id === selectedId) ?? null;
  const running = !!state?.server_running;

  const refresh = useCallback(async () => {
    const s = await invoke("get_state");
    setState(s);
    setSelectedId((prev) => {
      if (prev && s.models.some((m) => m.id === prev)) return prev;
      if (s.last_model_id && s.models.some((m) => m.id === s.last_model_id)) return s.last_model_id;
      return s.models[0]?.id ?? null;
    });
    return s;
  }, []);

  const startSelected = useCallback(async () => {
    if (!selected || busy) return;
    setBusy(true);
    setProgress({ downloaded: 0, total: 0, channel: "" });
    setStatus({ text: `Starting ${selected.name}…`, kind: "busy" });
    try {
      const result = await invoke("start_model", {
        modelId: selected.id,
        ctx: Math.max(512, Number(ctx) || 65536),
        ngl: Math.max(0, Number(ngl) || 99),
        port: Math.min(65535, Math.max(1024, Number(port) || 8080)),
        effort,
      });
      setStatus({
        text: result === "attached" ? "Attached to the already-running server" : "Server running",
        kind: "ok",
      });
      await invoke("open_chat", { port: Number(port) || 8080 });
    } catch (e) {
      setStatus({ text: `Failed to start: ${e}`, kind: "err" });
    } finally {
      setBusy(false);
      setProgress(null);
      refresh().catch(() => {});
    }
  }, [selected, busy, ctx, ngl, port, effort, refresh]);

  // Initial load + status text + auto-load a single model.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const s = await refresh();
        if (cancelled) return;
        if (s.server_running) {
          setStatus({ text: `Server already running on port ${s.port}`, kind: "ok" });
        } else if (s.models.length === 0) {
          setStatus({ text: "No models imported yet", kind: "idle" });
        } else {
          setStatus({
            text: `${s.models.length} model${s.models.length > 1 ? "s" : ""} available`,
            kind: "idle",
          });
          if (s.models.length === 1 && !autoStarted.current) {
            autoStarted.current = true;
            // selectedId state may not have landed yet; start via the model we know exists.
            setSelectedId(s.models[0].id);
            setTimeout(() => startWith(s.models[0]), 350);
          }
        }
      } catch (e) {
        if (!cancelled) setStatus({ text: `Failed to load BlitzLM state: ${e}`, kind: "err" });
      }
    })();
    return () => { cancelled = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function startWith(model) {
    setBusy(true);
    setProgress({ downloaded: 0, total: 0, channel: "" });
    setStatus({ text: `Starting ${model.name}…`, kind: "busy" });
    try {
      await invoke("start_model", {
        modelId: model.id, ctx: 65536, ngl: 99, port: 8080, effort: "medium",
      });
      setStatus({ text: "Server running", kind: "ok" });
      await invoke("open_chat", { port: 8080 });
    } catch (e) {
      setStatus({ text: `Failed to start: ${e}`, kind: "err" });
    } finally {
      setBusy(false);
      setProgress(null);
      refresh().catch(() => {});
    }
  }

  // Runtime download progress.
  useEffect(() => {
    const un = listen("download-progress", (e) => setProgress(e.payload));
    return () => { un.then((f) => f()).catch(() => {}); };
  }, []);

  // Drag & drop GGUF files onto the window.
  useEffect(() => {
    let unlisten;
    getCurrentWindow()
      .onDragDropEvent(async (ev) => {
        if (ev.payload.type !== "drop") return;
        const paths = (ev.payload.paths || []).filter((p) => p.toLowerCase().endsWith(".gguf"));
        if (!paths.length) return;
        setStatus({ text: `Importing ${paths.length} file(s)…`, kind: "busy" });
        try {
          await invoke("import_paths", { paths, mode: moveOnImport ? "move" : "clone" });
          setStatus({ text: "Import complete", kind: "ok" });
        } catch (e) {
          setStatus({ text: `Import failed: ${e}`, kind: "err" });
        }
        refresh().catch(() => {});
      })
      .then((f) => { unlisten = f; })
      .catch(() => {});
    return () => { if (unlisten) unlisten(); };
  }, [moveOnImport, refresh]);

  async function importViaDialog() {
    setStatus({ text: "Waiting for file selection…", kind: "busy" });
    try {
      const names = await invoke("pick_and_import", { mode: moveOnImport ? "move" : "clone" });
      setStatus(
        names?.length
          ? { text: `Imported: ${names.join(", ")}`, kind: "ok" }
          : { text: "Import cancelled", kind: "idle" },
      );
    } catch (e) {
      setStatus({ text: `Import failed: ${e}`, kind: "err" });
    }
    await refresh().catch(() => {});
  }

  async function stopServer() {
    setBusy(true);
    try {
      await invoke("stop_server");
      setStatus({ text: "Server stopped", kind: "idle" });
    } catch (e) {
      setStatus({ text: `Stop failed: ${e}`, kind: "err" });
    } finally {
      setBusy(false);
      await refresh().catch(() => {});
    }
  }

  function fmtBytes(n) {
    if (!n) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    let i = 0, v = n;
    while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
    return `${v.toFixed(i ? 1 : 0)} ${units[i]}`;
  }

  const pct = progress && progress.total > 0 ? Math.round((progress.downloaded / progress.total) * 100) : 0;

  return (
    <div className="app">
      <header>
        <div className="brand">
          <h1>BlitzLM</h1>
          <span className="tagline">llama.cpp, without the faff</span>
        </div>
        <div className="header-actions">
          <button className="btn ghost" onClick={() => invoke("open_data_dir").catch(() => {})}>
            Data folder
          </button>
          <button className="btn primary" onClick={importViaDialog}>
            Import GGUF…
          </button>
        </div>
      </header>

      <main>
        <section className="statusbar" aria-live="polite">
          <span className={`dot ${status.kind}`} />
          <span>{status.text}</span>
          {busy && (
            <progress className="progress" max="100" value={pct}>
              {pct}%
            </progress>
          )}
          {busy && progress && progress.total > 0 && (
            <span className="muted">
              {progress.channel} · {fmtBytes(progress.downloaded)} / {fmtBytes(progress.total)}
            </span>
          )}
        </section>

        {state && state.models.length === 0 && (
          <section className="card empty">
            <h2>No models yet</h2>
            <p>
              Import a <code>.gguf</code> file to get started. BlitzLM will clone-copy it into{" "}
              <code>~/.blitzlm/models/</code> (instant on an APFS volume) and download a llama.cpp
              runtime for it.
            </p>
            <div className="row">
              <button className="btn primary" onClick={importViaDialog}>
                Choose GGUF files…
              </button>
              <label className="check">
                <input type="checkbox" checked={moveOnImport} onChange={(e) => setMoveOnImport(e.target.checked)} />
                Move instead of copy
              </label>
            </div>
            <p className="hint">Tip: you can also drag &amp; drop GGUF files onto this window.</p>
          </section>
        )}

        {state && state.models.length > 0 && (
          <section className="card">
            <div className="library-head">
              <h2>Model library</h2>
              <label className="check">
                <input type="checkbox" checked={moveOnImport} onChange={(e) => setMoveOnImport(e.target.checked)} />
                Move on import
              </label>
            </div>
            <ul className="model-list">
              {state.models.map((m) => (
                <li
                  key={m.id}
                  className={m.id === selectedId ? "selected" : ""}
                  onClick={() => setSelectedId(m.id)}
                >
                  <span className="mname">{m.name}</span>
                  <span className="meta">
                    {[m.arch, m.quant, fmtBytes(m.size)].filter(Boolean).join(" · ")}
                  </span>
                  <span className="spacer" />
                  {m.has_mmproj && <span className="badge vision">Vision</span>}
                  <span className={`badge ${m.needs_fork ? "fork" : ""}`}>
                    {m.needs_fork ? "Fork runtime" : "Upstream runtime"}
                  </span>
                </li>
              ))}
            </ul>
          </section>
        )}

        <section className="card settings">
          <h2>Launch settings</h2>
          <div className="grid">
            <label>
              Context (tokens)
              <input type="number" min="512" step="512" value={ctx} onChange={(e) => setCtx(e.target.value)} />
            </label>
            <label>
              GPU layers (ngl)
              <input type="number" min="0" step="1" value={ngl} onChange={(e) => setNgl(e.target.value)} />
            </label>
            <label>
              Port
              <input type="number" min="1024" max="65535" value={port} onChange={(e) => setPort(e.target.value)} />
            </label>
            {selected?.is_bonsai && (
              <label>
                Reasoning effort
                <select value={effort} onChange={(e) => setEffort(e.target.value)}>
                  <option value="xhigh">xhigh</option>
                  <option value="medium">medium</option>
                  <option value="low">low</option>
                </select>
              </label>
            )}
          </div>
          <div className="row">
            <button className="btn primary" disabled={busy || !selected || running} onClick={startSelected}>
              Start selected model
            </button>
            <button className="btn ghost" disabled={busy || !running} onClick={stopServer}>
              Stop server
            </button>
            <button
              className="btn ghost"
              disabled={busy || !running}
              onClick={() => invoke("open_chat", { port: Number(port) || 8080 }).catch((e) => setStatus({ text: `Could not open chat: ${e}`, kind: "err" }))}
            >
              Open chat window
            </button>
          </div>
          {running && (
            <p className="hint">
              A llama.cpp server is already running — open the chat window, or stop it to start a
              different model.
            </p>
          )}
        </section>
      </main>
    </div>
  );
}
