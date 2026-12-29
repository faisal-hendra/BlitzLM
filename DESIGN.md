# BlitzLM — design draft

Status: **P1 implemented** as a minimal Tauri app (Rust backend in
`src-tauri/src/`, React launcher in `src/`). The design decisions below
are implemented as described; P2/P3 items are future work.

## Design rules

These three rules outrank any conflicting detail below:

1. **Mimic the llama.cpp chat GUI.** Layout, shapes, proportions and
   theming borrow from the chat interface BlitzLM sits next to — floating
   sidebar, centered column, pill controls, its colour tokens in both
   light and dark. Don't invent a second visual language; the launcher
   should feel like a sibling screen of the chat, instantly familiar to
   anyone who has used it.
2. **Instantly obvious to the average person.** One clear primary action
   at a time, plain words, sensible defaults, no clutter. If a first-time
   user has to stop and think — or read docs — the screen is wrong.
   Empty states teach the single next step in one sentence.
3. **The logo is a single generic thunderbolt.** Nothing else: no
   wordmark lockups in the icon, no model or vendor branding. (Source:
   `assets/icon.svg`.)

## Concept

A generic, native macOS wrapper around llama.cpp: BlitzLM manages
llama.cpp runtimes and a local GGUF model library, starts the right
`llama-server` for the chosen model, and shows the llama.cpp chat UI in a
bare `WKWebView` window. No browser, no Terminal window, no shell scripts
at runtime — everything (runtime download, server spawn, UI embedding) is
integrated into the app.

There is no model-specific branding. Bonsai was the first model run this
way and remains a supported special case (see "Runtime channels"), but
any GGUF should load.

## Naming checks (2026-12-28)

- **EasyLM — rejected:** `github.com/easylm` org taken; the well-known
  `young-geng/EasyLM` (JAX LLM training framework, ~2.5k stars) owns the
  exact name in an adjacent space; `easylm.com` registered since 2020;
  `easylm.app` in use by an unrelated WebGPU chat beta.
- **BlitzLM — chosen:** GitHub username `blitzlm` is unregistered (404);
  only tiny/obscure repos use the name (`Celz-Pch/BlitzLM`, an empty chess
  LLM experiment); `blitzlm.com`, `blitzlm.ai`, `blitzlm.io` unregistered
  at check time. Not a trademark clearance — just availability signals.

## Data folder

All app state lives in a hidden dotfolder in the home directory, like
Ollama (`~/.ollama`) and LM Studio (`~/.lmstudio`):

```
~/.blitzlm/
├── runtime/
│   ├── upstream-<tag>-arm64/    # stock ggml-org llama.cpp build(s)
│   └── fork-<tag>-arm64/        # PrismML fork build(s)
├── models/
│   └── <model-name>/            # main GGUF + mmproj / draft sidecars
│       ├── model-Q2_0.gguf
│       └── mmproj-Q8_0.gguf
├── downloads/                   # staging for imports and runtime updates
├── logs/                        # server.log, app.log
└── config.json                  # last model, ctx/ngl/port, per-model settings
```

## Startup behaviour

On launch the app ensures `~/.blitzlm/` exists, then scans `models/`:

1. **Exactly one model** → preselect it; the user presses Start (no
   auto-load). If a sibling `*mmproj*.gguf` exists in the same folder,
   pair it as the vision projector automatically.
2. **Two or more models** → show the model picker (plain list with
   arch / quant / size as text; last-used model preselected).
3. **No models** → show the empty state with its single next step:
   import a GGUF.

Model detection: recursive `*.gguf` scan, grouped (split GGUFs
`-00001-of-xxxxx` count as one model), mmproj/draft companions paired by
folder + filename, plus a cheap GGUF header parse in Rust (architecture,
parameter count, quant, context, tensor-type IDs) for runtime selection.
Both `models/` and `runtime/` are watched while running (1s signature
poll emitting `library-changed`) so files dropped in appear instantly.

## Import

- "Import GGUF…" (`NSOpenPanel`, multi-select) and drag-and-drop onto the
  window or Dock icon.
- Import action: **clone-copy only** (APFS copy-on-write via `cp -c` —
  instant, ~zero extra disk).
- Destination: `models/<sanitized-name>/`; name collisions get `-2`, `-3`.
- After import: header validation; if the file needs a runtime that
  isn't installed yet, offer to download it (see below) rather than
  failing later at server start.

## Runtimes ("channels")

"Channel" = which publisher's llama.cpp build to run. Two channels,
installed side by side under `~/.blitzlm/runtime/`:

- **upstream** — stock `ggml-org/llama.cpp` latest release. Runs standard
  GGUFs and, since b11556, Bonsai 2's `Q2_0` packing correctly (the
  Hadamard runtime merged upstream in PR #29600, Oct 2026).
- **fork** — PrismML's `PrismML-Eng/llama.cpp` latest release. Required
  for `PQ2_0` files, for `PTQ1_0` on GPU/Metal today (upstream merged the
  `PTQ1_0` type + CPU reference in Dec 2026, PR #29672; GPU kernels are
  still in open PR #29676), and for MTP/DFlash drafters.

Rules:

- If no runtime is installed, the app **automatically downloads the
  latest release** for the channel the selected model needs (upstream
  unless the model requires the fork), verifies the archive, extracts it
  **preserving symlinks** (dropping versioned-library symlinks causes the
  macOS `dyld: Library not loaded: @rpath/libllama-common.0.dylib` bug),
  `chmod +x` on binaries, and records the version. At launch, when the
  runtime folder is empty, the latest build downloads in the background
  (channel from the last/only model; a Start press during the download
  waits for it instead of downloading twice).
- Manually added runtimes are **prepared in place on detection** (and at
  start): on macOS the `com.apple.quarantine` attribute is stripped
  recursively within that runtime folder only (Safari-downloaded builds
  are otherwise Gatekeeper-blocked), binaries get `chmod +x`, and missing
  versioned `lib*.dylib` links are synthesized.
- A manual "Check for runtime updates" later; never swap a runtime under
  a running server.
- Manually installed runtimes: any folder under `runtime/` containing
  `llama-server` directly is detected instantly (watcher above) and shown
  in the runtime picker **by its folder name verbatim** — no naming
  convention required. The picker defaults to "Auto (recommended)"
  (channel inferred from the name: `fork*`/`*prism*` → fork, `upstream*`
  → upstream, anything else → custom, usable for any model); any detected
  runtime is a fallback before downloading, and the user's pick wins.
- Guardrail: upstream builds older than b11556 load Bonsai `Q2_0` files
  but produce gibberish (missing Hadamard transform) — the app always
  fetches latest, and pins a minimum known-good version per channel.

## Server lifecycle & UI

- The app spawns `llama-server` directly (`Process`, no shell scripts),
  with per-family launch profiles: Bonsai models get their published
  sampling preset (`--temp 1.0 --top-p 0.95 --top-k 20 --jinja
  --chat-template-kwargs reasoning_effort=…`); generic models get neutral
  defaults. Settings (ctx, ngl, port, host) come from `config.json`.
- If a server is already running (started elsewhere on the expected
  port), the app attaches its UI to it and does not start a duplicate;
  quitting BlitzLM then does not stop that external server.
- Quitting BlitzLM stops a server it started (including on
  SIGTERM/SIGINT — route signals through normal termination).
- Server output goes to `logs/server.log`.
- Chat UI: the llama.cpp web UI served by the server itself, shown in a
  `WKWebView` window. Loading screen polls `/health` and shows progress
  (plus a log tail) until the server is ready.

## Forking the llama.cpp GUI — allowed?

Yes, with attribution. Both candidates are MIT-licensed:

- **llama.cpp's web UI** ("Llama Chat", `tools/ui` in ggml-org/llama.cpp):
  MIT, (c) the ggml authors. Forking, modifying, rebranding and even
  redistributing are allowed; the copyright + license notice must be
  included in copies/substantial portions. MIT grants no trademark
  rights, so rebranding (removing upstream branding) is the right move.
- **The official "Llama" macOS app** (ggml-org/Llama-macOS, menu-bar app):
  also MIT, (c) Emanuil Rusev 2025 — same terms.

Plan: **P1 serves the upstream UI as-is from the server binary** (zero UI
code to maintain). Optionally in P2, fork `tools/ui`, strip/replace
branding, build the static assets, and serve them ourselves, bundling
the upstream MIT notice in the app (e.g. `Contents/Resources/LICENSES/`).
Same attribution applies to redistributed llama.cpp binaries themselves.

## Retiring the shell scripts

`serve-bonsai.sh` / `fetch-runtime.sh` (in the old
`~/lmstudio-bonsai-2-27b-main` repo) are fully retired as the runtime
path: their logic (release picking, symlink-preserving extraction,
`chmod +x`, library-link repair, model/mmproj discovery, health
polling, signal-safe shutdown) is reimplemented inside BlitzLM in Swift.
The old repo remains as historical reference and a migration source:
first run of BlitzLM detects legacy locations
(`~/lmstudio-bonsai-2-27b-main/runtime`, `~/models/…`,
`~/.lmstudio/models/…`) and offers a one-click move into `~/.blitzlm/`.

## Phasing

1. **P1 — core:** `~/.blitzlm` layout; startup scan (0 → import dialog,
   1 → auto-load, ≥2 → picker); clone-copy import; latest-runtime
   auto-download (both channels); direct server spawn; WKWebView chat.
2. **P2 — polish:** runtime update checks, model metadata details,
   per-model saved settings, log viewer, custom runtime folder option,
   optional rebranded UI fork.
3. **P3 — later, optional:** Hugging Face search/download manager;
   llama.cpp `--models-dir` router mode (switch models without restart).

## Open questions

- App display name stays "BlitzLM" everywhere (menu bar, Dock)? 
- Own license: MIT (matches upstream obligations simply) — confirm.
- Minimum macOS version: 13+ (current build target) keep?
