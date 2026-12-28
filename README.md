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

Status: **design draft only** — see [DESIGN.md](DESIGN.md). No app code yet.

Name note: "BlitzLM" was chosen after checking availability — GitHub
username `blitzlm` is unregistered, and the exact name is only used by
tiny unrelated repos. (The earlier candidate "EasyLM" was dropped:
`young-geng/EasyLM` and the `easylm` GitHub org already exist.)
