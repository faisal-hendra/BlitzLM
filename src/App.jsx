import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import ConfirmDelete from "./components/ConfirmDelete";
import { ICONS } from "./components/Icons";
import "./styles.css";

export default function App() {
  const [state, setState] = useState(null);
  const [selectedId, setSelectedId] = useState(null);
  const [openMenuId, setOpenMenuId] = useState(null);
  const [confirmDelete, setConfirmDelete] = useState(null);
  const [status, setStatus] = useState({ text: "Starting…", kind: "idle" });
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(null);
  const [runtimeChoice, setRuntimeChoice] = useState("");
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
          text: "System prompt could not be applied (no chat template to wrap) — it was skipped",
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
  }, [selected, busy, ctx, ngl, port, effort, runtimeChoice, systemPrompt]);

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
    const onClick = (e) => {
      if (openMenuId && !e.target.closest("[data-model-row]")) {
        setOpenMenuId(null);
      }
    };
    document.addEventListener("mousedown", onClick);
    return () => document.removeEventListener("mousedown", onClick);
  }, [openMenuId]);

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

  async function deleteModel(modelId) {
    const model = models.find((m) => m.id === modelId);
    if (model) setConfirmDelete({ id: model.id, name: model.name });
  }

  async function handleDeleteConfirmed(modelId) {
    setBusy(true);
    setConfirmDelete(null);
    try {
      await invoke("delete_model", { modelId });
      setStatus({ text: "Model deleted", kind: "ok" });
      if (selectedId === modelId) setSelectedId(null);
    } catch (e) {
      setStatus({ text: `Delete failed: ${e}`, kind: "err" });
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
    <div className="flex h-full gap-2 p-2">
      <aside className="flex w-56 flex-none flex-col rounded-[18px] bg-sidebar px-2 pt-4 pb-2 max-[861px]:w-14">
        <div className="flex items-center gap-2.5 px-1 pb-4 text-[15px] font-bold max-[861px]:text-[0px]">
          <span className="grid size-7 flex-none place-items-center rounded-full bg-background text-[0px] [&_svg]:size-[15px]">
            {ICONS.bolt}
          </span>
          BlitzLM
        </div>

        <nav className="grid gap-0.5">
          <button className="nav-item bg-accent font-medium" type="button">
            {ICONS.cube}
            <span className="nav-label">Models</span>
          </button>
          <button
            className="nav-item"
            type="button"
            disabled={!running}
            onClick={openChat}
          >
            {ICONS.chat}
            <span className="nav-label">Chat</span>
          </button>
        </nav>

        <div className="mt-auto grid gap-2">
          <button
            className="nav-item"
            type="button"
            onClick={() => invoke("open_data_dir").catch(() => {})}
          >
            {ICONS.folder}
            <span className="nav-label">Data folder</span>
          </button>
          <div
            className="flex items-center gap-2.5 border-t border-divider px-2.5 pt-3 pb-1 text-[12.5px] text-muted-foreground tabular-nums"
            role="status"
            title={serverLabel}
          >
            <span className={`dot ${dotKind}`} />
            <span className="nav-label">{serverLabel}</span>
          </div>
        </div>
      </aside>

      <main className="flex min-w-0 flex-1 flex-col">
        <div className="flex-1 overflow-y-auto [scrollbar-gutter:stable_both-edges]">
          {state && modelCount === 0 && (
            <section className="flex min-h-full flex-col items-center justify-center gap-3 px-6 py-8 text-center">
              <h1 className="text-[24px] font-semibold tracking-[-0.01em]">
                Add your first model
              </h1>
              <p className="max-w-[400px] text-muted-foreground">
                Choose a <code className="font-mono text-[0.9em]">.gguf</code>{" "}
                file or drop it onto this window. BlitzLM copies it into{" "}
                <code className="font-mono text-[0.9em]">
                  ~/.blitzlm/models/
                </code>{" "}
                and downloads a llama.cpp runtime for it.
              </p>
              <button
                className="btn btn-primary mt-2"
                type="button"
                onClick={importViaDialog}
              >
                {ICONS.import} Import GGUF
              </button>
            </section>
          )}

          {modelCount > 0 && (
            <div className="mx-auto grid max-w-[688px] grid-cols-1 gap-8 px-6 py-8">
              <section>
                <header className="section-head">
                  <h1 className="text-[20px] font-semibold tracking-[-0.01em]">
                    Models
                  </h1>
                  <button
                    className="btn btn-quiet"
                    type="button"
                    onClick={importViaDialog}
                  >
                    {ICONS.import} Import
                  </button>
                </header>
                <ul className="grid list-none grid-cols-1 gap-0.5">
                  {models.map((m) => (
                    <li
                      key={m.id}
                      data-model-row
                      className="relative flex items-center gap-1"
                    >
                      <div
                        className={`relative flex h-11 w-full flex-1 cursor-pointer items-center gap-3 rounded-xl pr-4 pl-3 text-left ${
                          m.id === selectedId
                            ? "bg-secondary"
                            : "hover:bg-accent"
                        }`}
                        role="button"
                        tabIndex={0}
                        aria-pressed={m.id === selectedId}
                        onClick={() => {
                          setSelectedId(m.id);
                          setOpenMenuId(null);
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            setSelectedId(m.id);
                            setOpenMenuId(null);
                          }
                        }}
                      >
                        <span className="min-w-0 flex-1 truncate font-medium">
                          {m.name}
                        </span>
                        <span className="flex gap-4 text-[12.5px] text-muted-foreground tabular-nums">
                          {m.arch && (
                            <span className="max-[601px]:hidden">{m.arch}</span>
                          )}
                          {m.quant && (
                            <span className="max-[601px]:hidden">
                              {m.quant}
                            </span>
                          )}
                          <span className="min-w-14 text-right">
                            {fmtBytes(m.size)}
                          </span>
                        </span>
                        <span
                          className={`flex w-4 flex-none ${
                            m.id === selectedId ? "" : "invisible"
                          }`}
                        >
                          {ICONS.check}
                        </span>
                        <button
                          type="button"
                          className={`ml-auto grid size-7 flex-none cursor-pointer place-items-center rounded-lg border border-border font-medium transition-[background-color,opacity] duration-120 ease-[ease] hover:bg-accent hover:text-foreground [&_svg]:size-3.5 ${
                            openMenuId === m.id ? "bg-accent" : "bg-secondary"
                          } text-muted-foreground`}
                          title="More options"
                          aria-haspopup="menu"
                          aria-expanded={openMenuId === m.id}
                          onClick={(e) => {
                            e.stopPropagation();
                            setOpenMenuId(openMenuId === m.id ? null : m.id);
                          }}
                        >
                          {ICONS.kebab}
                        </button>
                      </div>
                      {openMenuId === m.id && (
                        <div className="absolute top-[calc(100%+6px)] right-4 z-50 min-w-[150px] rounded-[10px] border border-border bg-card py-1">
                          <button
                            type="button"
                            className="flex w-full cursor-pointer items-center gap-2 px-3 py-1.5 text-left text-[13px] font-medium enabled:hover:rounded-lg enabled:hover:bg-accent disabled:cursor-default disabled:text-muted-foreground disabled:opacity-45 [&_svg]:size-3.5"
                            disabled={running || busy}
                            title={
                              running || busy
                                ? "Stop the server before deleting"
                                : undefined
                            }
                            onClick={(e) => {
                              e.stopPropagation();
                              setOpenMenuId(null);
                              deleteModel(m.id);
                            }}
                          >
                            {ICONS.trash} Delete model
                          </button>
                        </div>
                      )}
                    </li>
                  ))}
                </ul>
              </section>

              <section>
                <header className="section-head">
                  <h2 className="text-[14px] font-semibold">Launch settings</h2>
                  {running && (
                    <span className="text-[12.5px] text-muted-foreground">
                      Stop the server to edit
                    </span>
                  )}
                </header>
                <fieldset
                  className="rounded-[20px] border border-border bg-card py-1 disabled:opacity-55"
                  disabled={busy || running}
                >
                  <label className="field-row field-row-short">
                    <span>Context length</span>
                    <input
                      className="field field-input"
                      type="number"
                      min="512"
                      step="512"
                      value={ctx}
                      onChange={(e) => setCtx(e.target.value)}
                    />
                  </label>
                  <label className="field-row field-row-short">
                    <span>GPU layers</span>
                    <input
                      className="field field-input"
                      type="number"
                      min="0"
                      step="1"
                      value={ngl}
                      onChange={(e) => setNgl(e.target.value)}
                    />
                  </label>
                  <label className="field-row field-row-short">
                    <span>Port</span>
                    <input
                      className="field field-input"
                      type="number"
                      min="1024"
                      max="65535"
                      value={port}
                      onChange={(e) => setPort(e.target.value)}
                    />
                  </label>
                  <label className="field-row field-row-short">
                    <span>Runtime</span>
                    <select
                      className="field field-select"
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
                  <label className="field-row field-row-tall">
                    <span>System prompt</span>
                    <textarea
                      className="field field-textarea"
                      value={systemPrompt}
                      onChange={(e) => setSystemPrompt(e.target.value)}
                      placeholder="e.g. You are a helpful, concise assistant."
                    />
                  </label>
                  {selected?.is_bonsai && (
                    <label className="field-row field-row-short">
                      <span>Reasoning effort</span>
                      <select
                        className="field field-select"
                        value={effort}
                        onChange={(e) => setEffort(e.target.value)}
                      >
                        <option value="off">Off</option>
                        <option value="low">Low</option>
                        <option value="medium">Medium</option>
                        <option value="high">High</option>
                        <option value="max">Max</option>
                      </select>
                    </label>
                  )}
                </fieldset>
              </section>
            </div>
          )}
        </div>

        {(modelCount > 0 || showMessage || downloading) && (
          <footer className="overflow-hidden px-6 pb-4 [scrollbar-gutter:stable_both-edges] before:mx-auto before:mb-3 before:block before:max-w-[640px] before:border-t before:border-divider before:content-['']">
            {downloading && (
              <progress
                className="mx-auto mb-3 block h-1 w-full max-w-[640px] appearance-none rounded-sm border-0 bg-secondary [&::-moz-progress-bar]:bg-primary [&::-webkit-progress-bar]:rounded-sm [&::-webkit-progress-bar]:bg-secondary [&::-webkit-progress-value]:rounded-sm [&::-webkit-progress-value]:bg-primary"
                max="100"
                value={Math.round((progress.downloaded / progress.total) * 100)}
                aria-label="Download progress"
              />
            )}
            <div className="mx-auto flex max-w-[640px] items-center justify-end gap-2">
              <p
                className={`message ${status.kind} max-h-[60px] min-w-0 flex-1 overflow-y-auto pl-4 wrap-anywhere select-text`}
                role={status.kind === "err" ? "alert" : "status"}
              >
                {downloading
                  ? `Downloading ${Math.round(
                      (progress.downloaded / progress.total) * 100,
                    )}% (${fmtBytes(progress.downloaded)} of ${fmtBytes(
                      progress.total,
                    )})`
                  : showMessage
                    ? status.text
                    : !running && selected?.name}
              </p>
              {running ? (
                <>
                  <button
                    className="btn btn-default"
                    type="button"
                    disabled={busy}
                    onClick={stopServer}
                  >
                    {ICONS.stop} Stop server
                  </button>
                  <button
                    className="btn btn-primary"
                    type="button"
                    onClick={openChat}
                  >
                    {ICONS.chat} Open chat
                  </button>
                </>
              ) : (
                modelCount > 0 && (
                  <button
                    className="btn btn-primary"
                    type="button"
                    disabled={busy || !selected}
                    onClick={startSelected}
                  >
                    {ICONS.play} {busy ? "Starting…" : "Start model"}
                  </button>
                )
              )}
            </div>
          </footer>
        )}
      </main>

      {confirmDelete && (
        <ConfirmDelete
          model={{ id: confirmDelete.id, name: confirmDelete.name }}
          onConfirm={() => handleDeleteConfirmed(confirmDelete.id)}
          onCancel={() => setConfirmDelete(null)}
        />
      )}
    </div>
  );
}
