import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./styles.css";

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
    <svg
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
    >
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
      <path d="M4 6h9" />
      <circle cx="17" cy="6" r="2" />
      <path d="M20 6h-1" />
      <path d="M4 12h3" />
      <circle cx="11" cy="12" r="2" />
      <path d="M13 12h7" />
      <path d="M4 18h11" />
      <circle cx="19" cy="18" r="2" />
      <path d="M21 18h-0" />
    </Icon>
  ),
  chat: (
    <Icon>
      <path d="M21 11.5a8.38 8.38 0 0 1-9.5 8.4L4 21l1.1-5.5A8.5 8.5 0 1 1 21 11.5z" />
    </Icon>
  ),
  check: (
    <Icon size="16">
      <path d="m5 12 5 5 9-10" />
    </Icon>
  ),
  play: (
    <Icon size="16">
      <path d="M7 5v14l11-7z" />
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
  const [systemPrompt, setSystemPrompt] = useState("");
  const busyRef = useRef(false);
  const pendingRefresh = useRef(false);
  useEffect(() => {
    busyRef.current = busy;
  }, [busy]);

  const selected = state?.models?.find((m) => m.id === selectedId) ?? null;
  const running = !!state?.server_running;

  const refresh = useCallback(async () => {
    const s = await invoke("get_state");
    setState(s);
    setSystemPrompt(s.system_prompt ?? "");
    if (s.server_running && s.port) setPort(s.port);
    setSelectedId((prev) => {
      if (prev && s.models.some((m) => m.id === prev)) return prev;
      if (s.last_model_id && s.models.some((m) => m.id === s.last_model_id))
        return s.last_model_id;
      return s.models[0]?.id ?? null;
    });
    setRuntimeChoice((prev) => {
      if (prev && s.runtimes.some((r) => r.name === prev)) return prev;
      if (
        s.last_runtime_name &&
        s.runtimes.some((r) => r.name === s.last_runtime_name)
      )
        return s.last_runtime_name;
      return "";
    });
    return s;
  }, []);

  async function startWith(model, runtimeName = null) {
    setBusy(true);
    setProgress({ downloaded: 0, total: 0, channel: "" });
    setStatus({ text: `Starting ${model.name}…`, kind: "busy" });
    try {
      const result = await invoke("start_model", {
        modelId: model.id,
        ctx: Math.max(512, Number(ctx) || 65536),
        ngl:
          ngl === "" || !Number.isFinite(Number(ngl))
            ? 99
            : Math.max(0, Number(ngl)),
        port: Math.min(65535, Math.max(1024, Number(port) || 8080)),
        effort,
        runtimeName,
        systemPrompt,
      });
      if (result === "started-without-system-prompt") {
        setStatus({
          text: "This llama.cpp build doesn't support custom system prompts — the prompt was cleared",
          kind: "warn",
        });
      } else {
        setStatus({ text: "Server running", kind: "ok" });
      }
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
  }, [selected, busy, ctx, ngl, port, effort, runtimeChoice, systemPrompt]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const s = await refresh();
        if (cancelled) return;
        if (s.server_running) {
          setStatus({
            text: `Server already running on port ${s.port}`,
            kind: "ok",
          });
        } else if (s.models.length === 0) {
          setStatus({ text: "No models imported yet", kind: "idle" });
        } else {
          setStatus({
            text: `${s.models.length} model${s.models.length > 1 ? "s" : ""} available`,
            kind: "idle",
          });
        }
      } catch (e) {
        if (!cancelled)
          setStatus({
            text: `Failed to load BlitzLM state: ${e}`,
            kind: "err",
          });
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const un = listen("download-progress", (e) => setProgress(e.payload));
    const un2 = listen("runtime-downloaded", (e) => {
      setProgress(null);
      setStatus({
        text: `Runtime downloaded: ${e.payload?.name ?? ""}`,
        kind: "ok",
      });
      refresh().catch(() => {});
    });
    return () => {
      un.then((f) => f()).catch(() => {});
      un2.then((f) => f()).catch(() => {});
    };
  }, [refresh]);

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
    return () => {
      un.then((f) => f()).catch(() => {});
    };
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
        const paths = (ev.payload.paths || []).filter((p) =>
          p.toLowerCase().endsWith(".gguf"),
        );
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
      .then((f) => {
        unlisten = f;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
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
    let i = 0,
      v = n;
    while (v >= 1024 && i < units.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v.toFixed(i ? 1 : 0)} ${units[i]}`;
  }

  const pct =
    progress && progress.total > 0
      ? Math.round((progress.downloaded / progress.total) * 100)
      : 0;
  const models = state?.models ?? [];
  const modelCount = models.length;
  const downloading = (busy || !!progress) && progress?.total > 0;

  const serverLabel = running
    ? `Running on port ${port}`
    : busy
      ? "Working…"
      : "Server offline";
  const dotKind = running
    ? "ok"
    : busy
      ? "busy"
      : status.kind === "err"
        ? "err"
        : "idle";
  const showMessage =
    status.kind === "err" ||
    status.kind === "warn" ||
    status.kind === "busy" ||
    status.text.startsWith("Import");

  function openChat() {
    invoke("open_chat", { port: Number(port) || 8080 }).catch((e) =>
      setStatus({ text: `Could not open chat: ${e}`, kind: "err" }),
    );
  }

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-mark">{Icons.bolt}</span>
          BlitzLM
        </div>

        <nav className="nav">
          <button className="nav-item active" type="button">
            {Icons.cube}
            <span className="nav-label">Models</span>
          </button>
          <button
            className="nav-item"
            type="button"
            disabled={!running}
            onClick={openChat}
          >
            {Icons.chat}
            <span className="nav-label">Chat</span>
          </button>
        </nav>

        <div className="sidebar-foot">
          <button
            className="nav-item"
            type="button"
            onClick={() => invoke("open_data_dir").catch(() => {})}
          >
            {Icons.folder}
            <span className="nav-label">Data folder</span>
          </button>
          <div className="server" role="status" title={serverLabel}>
            <span className={`dot ${dotKind}`} />
            <span className="nav-label">{serverLabel}</span>
          </div>
        </div>
      </aside>

      <main className="main">
        <div className="scroll">
          {state && modelCount === 0 && (
            <section className="empty">
              <h1>Add your first model</h1>
              <p>
                Choose a <code>.gguf</code> file or drop it onto this window.
                BlitzLM copies it into <code>~/.blitzlm/models/</code> and
                downloads a llama.cpp runtime for it.
              </p>
              <button
                className="btn primary"
                type="button"
                onClick={importViaDialog}
              >
                {Icons.import} Import GGUF
              </button>
            </section>
          )}

          {modelCount > 0 && (
            <div className="column">
              <section>
                <header className="section-head">
                  <h1>Models</h1>
                  <button
                    className="btn quiet"
                    type="button"
                    onClick={importViaDialog}
                  >
                    {Icons.import} Import
                  </button>
                </header>
                <ul className="group model-list">
                  {models.map((m) => (
                    <li key={m.id}>
                      <button
                        type="button"
                        className="model"
                        aria-pressed={m.id === selectedId}
                        onClick={() => setSelectedId(m.id)}
                      >
                        <span className="model-name">{m.name}</span>
                        <span className="model-meta">
                          {m.arch && <span>{m.arch}</span>}
                          {m.quant && <span>{m.quant}</span>}
                          <span className="model-size">{fmtBytes(m.size)}</span>
                        </span>
                        <span className="check">{Icons.check}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>

              <section>
                <header className="section-head">
                  <h2>Launch settings</h2>
                  {running && (
                    <span className="note">Stop the server to edit</span>
                  )}
                </header>
                <fieldset className="group settings" disabled={busy || running}>
                  <label className="row">
                    <span>Context length</span>
                    <input
                      type="number"
                      min="512"
                      step="512"
                      value={ctx}
                      onChange={(e) => setCtx(e.target.value)}
                    />
                  </label>
                  <label className="row">
                    <span>GPU layers</span>
                    <input
                      type="number"
                      min="0"
                      step="1"
                      value={ngl}
                      onChange={(e) => setNgl(e.target.value)}
                    />
                  </label>
                  <label className="row">
                    <span>Port</span>
                    <input
                      type="number"
                      min="1024"
                      max="65535"
                      value={port}
                      onChange={(e) => setPort(e.target.value)}
                    />
                  </label>
                  <label className="row">
                    <span>Runtime</span>
                    <select
                      value={runtimeChoice}
                      onChange={(e) => setRuntimeChoice(e.target.value)}
                    >
                      <option value="">Auto (recommended)</option>
                      {(state?.runtimes ?? []).map((r) => (
                        <option key={r.name} value={r.name}>
                          {r.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="row tall">
                    <span>System prompt</span>
                    <textarea
                      value={systemPrompt}
                      onChange={(e) => setSystemPrompt(e.target.value)}
                      placeholder="e.g. You are a helpful, concise assistant."
                    />
                  </label>
                  {selected?.is_bonsai && (
                    <label className="row">
                      <span>Reasoning effort</span>
                      <select
                        value={effort}
                        onChange={(e) => setEffort(e.target.value)}
                      >
                        <option value="xhigh">Extra high</option>
                        <option value="medium">Medium</option>
                        <option value="low">Low</option>
                      </select>
                    </label>
                  )}
                </fieldset>
              </section>
            </div>
          )}
        </div>

        {(modelCount > 0 || showMessage || downloading) && (
          <footer className="actionbar">
            {downloading && (
              <progress max="100" value={pct} aria-label="Download progress" />
            )}
            <div className="actionbar-row">
              <p
                className={`message ${status.kind}`}
                role={status.kind === "err" ? "alert" : "status"}
              >
                {downloading
                  ? `Downloading ${pct}% (${fmtBytes(progress.downloaded)} of ${fmtBytes(progress.total)})`
                  : showMessage
                    ? status.text
                    : !running && selected?.name}
              </p>
              {running ? (
                <>
                  <button
                    className="btn"
                    type="button"
                    disabled={busy}
                    onClick={stopServer}
                  >
                    {Icons.stop} Stop server
                  </button>
                  <button
                    className="btn primary"
                    type="button"
                    onClick={openChat}
                  >
                    {Icons.chat} Open chat
                  </button>
                </>
              ) : (
                modelCount > 0 && (
                  <button
                    className="btn primary"
                    type="button"
                    disabled={busy || !selected}
                    onClick={startSelected}
                  >
                    {Icons.play} {busy ? "Starting…" : "Start model"}
                  </button>
                )
              )}
            </div>
          </footer>
        )}
      </main>
    </div>
  );
}
