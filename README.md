# BlitzLM

A generic native macOS wrapper around llama.cpp: manage llama.cpp runtimes
and a local GGUF model library in `~/.blitzlm/`, start the right
`llama-server` for the chosen model, and chat in the llama.cpp web UI
embedded in a `WKWebView` window — no browser, no Terminal, no shell
scripts at runtime.

- Any GGUF loads (vision mmproj companions paired automatically).
- First run with no models opens the import dialog (clone-copy default).
- One model → auto-loads; several → picker.
- Missing runtime → automatically downloads the latest llama.cpp build
  (upstream, or the PrismML fork when the model's packing requires it).

Status: **P1 implemented** (minimal Tauri app) — see [DESIGN.md](DESIGN.md).

## Build & run

Requires Rust (cargo) and Node. The launcher UI is React + Vite
(`src/App.jsx`), themed with the same design tokens as the llama.cpp
web UI it sits next to:

```sh
npm install                   # once, local toolchain (vite + tauri cli)
npm run tauri -- dev          # run in development mode
npm run tauri -- build        # release build -> src-tauri/target/release/bundle/
```

Install the macOS bundle with
`cp -R src-tauri/target/release/bundle/macos/BlitzLM.app ~/Applications/`.
The Rust backend (`src-tauri/src/lib.rs`) is deliberately minimal: model
scanning + GGUF header parsing, clone-copy import, llama.cpp runtime
auto-download (upstream or PrismML fork channel), `llama-server` spawn
with health polling, and opening the server's own web UI in a native
window. All user data lives in `~/.blitzlm/`; on first run, a previous
Bonsai setup (`~/lmstudio-bonsai-2-27b-main/runtime`, `~/models/…`,
`~/.lmstudio/models/…`) is migrated automatically.

Name note: "BlitzLM" was chosen after checking availability — GitHub
username `blitzlm` is unregistered, and the exact name is only used by
tiny unrelated repos. (The earlier candidate "EasyLM" was dropped:
`young-geng/EasyLM` and the `easylm` GitHub org already exist.)
