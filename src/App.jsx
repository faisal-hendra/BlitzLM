import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

// BlitzLM launcher UI (React). Layout/proportions mirror the llama.cpp
// chat GUI: floating rounded sidebar, plain canvas, centered column,
// pill controls. Mirrors DESIGN.md startup rules: 0 models -> import
// prompt, 1 -> auto-load, >=2 -> picker. Chat itself is the llama.cpp
// web UI, opened in a native window by the backend (open_chat).

function Icon({ children, size = 18 }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}
const Icons = {
  bolt: (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M13 2 4.5 13.5H11L9.8 22l8.7-11.5H12L13 2z" />
    </svg>
  ),
  cube: (
    <Icon>
      <path d="M21 8 12 3 3 8v8l9 5 9-5V8z" />
      <path d="M3 8l9 5 9-5" />
      <path d="M12 13v8" />
    </Icon>
  ),
  import: (
    <Icon>
      <path d="M12 3v11" />
      <path d="m7 10 5 5 5-5" />
      <path d="M4 21h16" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </Icon>
  ),
  folder: (
    <Icon>
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
    </Icon>
  ),
  sliders: (
    <Icon>
      <path d="M4 6h9" /><circle cx="17" cy="6" r="2" /><path d="M20 6h-1" />
      <path d="M4 12h3" /><circle cx="11" cy="12" r="2" /><path d="M13 12h7" />
      <path d="M4 18h11" /><circle cx="19" cy="18" r="2" /><path d="M21 18h-0" />
    </Icon>
  ),
  chat: (
    <Icon>
      <path d="M21 11.5a8.38 8.38 0 0 1-9.5 8.4L4 21l1.1-5.5A8.5 8.5 0 1 1 21 11.5z" />
    </Icon>
  ),
  play: (
    <Icon size="16">
      <path d="M12 19V5" /><path d="m5 12 7-7 7 7" />
    </Icon>
  ),
  stop: (
    <Icon size="15">
      <rect x="6" y="6" width="12" height="12" rx="2" />
    </Icon>
  ),
};

export default function App() {
  const [state, setState] = useState(null);
  const [selectedId, setSelectedId] = useState(null);
  const [status, setStatus] = useState({ text: "Starting…", kind: "idle" });
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(null);
  const [runtimeChoice, setRuntimeChoice] = useState(""); // "" = auto-select
  const [ctx, setCtx] = useState(65536);
  const [ngl, setNgl] = useState(99);
  const [port, setPort] = useState(8080);
  const [effort, setEffort] = useState("medium");
  const autoStarted = useRef(false);
  const busyRef = useRef(false);
  const pendingRefresh = useRef(false);
  useEffect(() => { busyRef.current = busy; }, [busy]);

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
    setRuntimeChoice((prev) => {
      if (prev && s.runtimes.some((r) => r.name === prev)) return prev;
      if (s.last_runtime_name && s.runtimes.some((r) => r.name === s.last_runtime_name)) return s.last_runtime_name;
      return "";
    });
    return s;
  }, []);

  async function startWith(model, runtimeName = null) {
    setBusy(true);
    setProgress({ downloaded: 0, total: 0, channel: "" });
    setStatus({ text: `Starting ${model.name}…`, kind: "busy" });
    try {
      await invoke("start_model", {
        modelId: model.id,
        ctx: Math.max(512, Number(ctx) || 65536),
        ngl: Math.max(0, Number(ngl) || 99),
        port: Math.min(65535, Math.max(1024, Number(port) || 8080)),
        effort,
        runtimeName,
      });
      setStatus({ text: "Server running", kind: "ok" });
      await invoke("open_chat", { port: Number(port) || 8080 });
    } catch (e) {
      setStatus({ text: `Failed to start: ${e}`, kind: "err" });
    } finally {
      setBusy(false);
      setProgress(null);
      refresh().catch(() => {});
    }
  }

  const startSelected = useCallback(() => {
    if (selected && !busy) startWith(selected, runtimeChoice || null);
  }, [selected, busy, ctx, ngl, port, effort, runtimeChoice]); // eslint-disable-line react-hooks/exhaustive-deps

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
            setSelectedId(s.models[0].id);
            const rt = s.last_runtime_name && s.runtimes.some((r) => r.name === s.last_runtime_name)
              ? s.last_runtime_name : null;
            setTimeout(() => startWith(s.models[0], rt), 350);
          }
        }
      } catch (e) {
        if (!cancelled) setStatus({ text: `Failed to load BlitzLM state: ${e}`, kind: "err" });
      }
    })();
    return () => { cancelled = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const un = listen("download-progress", (e) => setProgress(e.payload));
    return () => { un.then((f) => f()).catch(() => {}); };
  }, []);

  // Instant library updates: backend watcher emits when models/ or
  // runtime/ changes on disk (manual drops included). Defer while a
  // start/import is in flight, then refresh once.
  useEffect(() => {
    const un = listen("library-changed", () => {
      if (busyRef.current) {
        pendingRefresh.current = true;
      } else {
        refresh().catch(() => {});
      }
    });
    return () => { un.then((f) => f()).catch(() => {}); };
  }, [refresh]);

  useEffect(() => {
    if (!busy && pendingRefresh.current) {
      pendingRefresh.current = false;
      refresh().catch(() => {});
    }
  }, [busy, refresh]);

  useEffect(() => {
    let unlisten;
    getCurrentWindow()
      .onDragDropEvent(async (ev) => {
        if (ev.payload.type !== "drop") return;
        const paths = (ev.payload.paths || []).filter((p) => p.toLowerCase().endsWith(".gguf"));
        if (!paths.length) return;
        setStatus({ text: `Importing ${paths.length} file(s)…`, kind: "busy" });
        try {
          await invoke("import_paths", { paths, mode: "clone" });
          setStatus({ text: "Import complete", kind: "ok" });
        } catch (e) {
          setStatus({ text: `Import failed: ${e}`, kind: "err" });
        }
        refresh().catch(() => {});
      })
      .then((f) => { unlisten = f; })
      .catch(() => {});
    return () => { if (unlisten) unlisten(); };
  }, [refresh]);

  async function importViaDialog() {
    setStatus({ text: "Waiting for file selection…", kind: "busy" });
    try {
      const names = await invoke("pick_and_import", { mode: "clone" });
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
  const modelCount = state?.models?.length ?? 0;

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="logo-row">
          <span className="logo-badge">{Icons.bolt}</span>
          <span className="logo-text">BlitzLM</span>
        </div>

        <nav className="nav">
          <button className="nav-item active" type="button">
            {Icons.cube}<span className="nav-label">Models</span>
          </button>
          <button className="nav-item" type="button" onClick={importViaDialog}>
            {Icons.import}<span className="nav-label">Import GGUF</span>
          </button>
          <button
            className="nav-item"
            type="button"
            disabled={!running}
            onClick={() => invoke("open_chat", { port: Number(port) || 8080 }).catch(() => {})}
          >
            {Icons.chat}<span className="nav-label">Open chat</span>
          </button>
          <button className="nav-item" type="button" onClick={() => invoke("open_data_dir").catch(() => {})}>
            {Icons.folder}<span className="nav-label">Data folder</span>
          </button>
        </nav>

        <div className="sidebar-foot">
          <span className={`dot ${status.kind}`} />
          <span className="sidebar-status nav-label">
            {running ? "Server running" : busy ? "Working…" : `${modelCount} model${modelCount === 1 ? "" : "s"}`}
          </span>
        </div>
      </aside>

      <main className="main">
        <div className="topbar">
          <span className="tab active">
            <span className={`dot ${status.kind}`} /> {status.text}
          </span>
          {busy && progress && progress.total > 0 && (
            <>
              <progress className="progress" max="100" value={pct} />
              <span className="muted small">
                {progress.channel} · {fmtBytes(progress.downloaded)} / {fmtBytes(progress.total)} ({pct}%)
              </span>
            </>
          )}
          <span className="spacer-flex" />
        </div>

        <div className="scroll">
          <div className="column">
            {state && modelCount === 0 && (
              <section className="empty">
                <h2>No models yet</h2>
                <p>
                  Import a <code>.gguf</code> file to get started. BlitzLM clone-copies it into{" "}
                  <code>~/.blitzlm/models/</code> and downloads a llama.cpp runtime for it.
                </p>
                <button className="btn primary pill" onClick={importViaDialog}>
                  Choose GGUF files…
                </button>
                <p className="hint">Tip: you can also drag &amp; drop GGUF files onto this window.</p>
              </section>
            )}

            {state && modelCount > 0 && (
              <>
                <section className="library">
                  <h2>Model library</h2>
                  <ul className="model-list">
                    {state.models.map((m) => (
                      <li
                        key={m.id}
                        className={m.id === selectedId ? "selected" : ""}
                        onClick={() => setSelectedId(m.id)}
                      >
                        <span className="cube-icon">{Icons.cube}</span>
                        <span className="mtext">
                          <span className="mname">{m.name}</span>
                          <span className="meta">
                            {[m.arch, m.quant, fmtBytes(m.size)].filter(Boolean).join(" · ")}
                          </span>
                        </span>
                      </li>
                    ))}
                  </ul>
                </section>

                <section className="composer">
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
                    <label>
                      Runtime
                      <select value={runtimeChoice} onChange={(e) => setRuntimeChoice(e.target.value)}>
                        <option value="">Auto (recommended)</option>
                        {(state?.runtimes ?? []).map((r) => (
                          <option key={r.name} value={r.name}>{r.name}</option>
                        ))}
                      </select>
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
                  <div className="composer-actions">
                    <button className="btn primary pill" disabled={busy || !selected || running} onClick={startSelected}>
                      {Icons.play} Start selected model
                    </button>
                    <button className="btn ghost pill" disabled={busy || !running} onClick={stopServer}>
                      {Icons.stop} Stop server
                    </button>
                    <span className="spacer-flex" />
                    <button
                      className="btn ghost icon-pill"
                      disabled={busy || !running}
                      title="Open chat window"
                      onClick={() => invoke("open_chat", { port: Number(port) || 8080 }).catch((e) => setStatus({ text: `Could not open chat: ${e}`, kind: "err" }))}
                    >
                      {Icons.chat}
                    </button>
                  </div>
                  {running && (
                    <p className="hint">
                      A llama.cpp server is already running — open the chat, or stop it to start a
                      different model.
                    </p>
                  )}
                </section>
              </>
            )}
          </div>
        </div>
      </main>
    </div>
  );
}
