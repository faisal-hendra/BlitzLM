# BlitzLM

Local LLMs without the terminal.

<img width="1078" height="793" alt="Screenshot 2026-12-29 at 17 56 32" src="https://github.com/user-attachments/assets/3353d1b4-f79b-49a5-adcd-3c7610387341" />

BlitzLM is a small desktop app that looks after your llama.cpp runtimes and
GGUF models, starts the server, and opens the llama.cpp chat UI in a normal window.
No browser tabs, no Terminal window left open, no shell scripts, just click the app.

It doesn't care which model you run. Anything that loads in llama.cpp loads here.It
has special support for Bonsai models, since it was painful for me to run them at first.
That's why I created this app in the first place, as a personal tool.

## Why this exists

Honestly? This is my attempt to hop on the vibe-coding trend and scratch a
real itch. I kept switching between local LLM apps across platforms, and
underneath it all they're basically just wrappers around llama.cpp — except
each one bundles its own locked-in llama.cpp build, so when a model needs a
newer build, a fork build (hello, Bonsai), or just a different build, you're
stuck.

BlitzLM flips that around: llama.cpp builds are plain folders you bring
your own, swap whenever, and pick per model. The app stays deliberately thin
because llama.cpp already does the hard part.

It was vibe-coded with [OpenCode](https://opencode.ai) — shout out — but
every feature here has been evaluated by a human actually using it, daily,
for real work, and fixing whatever broke along the way.

## What it does

- **Finds your models.** Anything in `~/.blitzlm/models/` shows up in the
  library — including files you drop in while the app is open (it watches
  the folder). Split GGUFs count as one model, and an `mmproj` file sitting
  next to a model is paired with it automatically for vision.
- **Imports without wasting disk.** Hit _Import GGUF…_ or drag files onto
  the window. On APFS the copy is a clone, elsewhere it's a regular copy.
- **Picks the right runtime.** A model can need stock upstream llama.cpp
  or PrismML's fork (anything `PQ2_0`/`PTQ1_0`, for example). BlitzLM works
  that out from the GGUF header, or you can choose a runtime yourself —
  runtimes are listed by their folder name, whatever you called them.
- **Downloads a runtime if you don't have one.** Empty runtime folder at
  launch? It quietly fetches the latest build in the background. Manually
  dropped-in runtimes work too: on macOS they're de-quarantined, `chmod
+x`'d and link-repaired the moment they're detected, so Gatekeeper
  doesn't get in your way.
- **Starts the server, opens the chat.** Tune context, GPU layers, port and
  an optional system prompt first if you like. The system prompt is
  injected by wrapping the model's own chat template, so it applies in the
  chat window _and_ to API clients. Quitting BlitzLM stops a server it
  started; if one is already running, BlitzLM just attaches to it.
- **Lives in your menu bar too.** The tray icon shows what's running and
  can start your last model, stop the server, open the chat, or quit.
  Inspired by oMLX.

The launcher is React, deliberately dressed to look like the llama.cpp
chat GUI (same colours, same shapes) — except the chat window itself is the
real thing, served by llama-server and titled, fittingly, "llama.cpp".

## Where everything lives

Everything BlitzLM needs is in one hidden folder in your home directory,
same idea as Ollama's `~/.ollama`, you get the point:

```
~/.blitzlm/
├── models/     # your GGUFs (+ mmproj companions)
├── runtime/    # llama.cpp builds, one folder per version
├── downloads/  # staged downloads
├── logs/       # server.log, app.log
└── config.json # last model/runtime and your settings
```

Delete the folder and BlitzLM forgets everything. That's how you completely
uninstall the app.

## Building it

You need Rust and Node. The Tauri CLI comes with the repo's dev
dependencies, so there's nothing global to install:

```sh
npm install                  # once
npm run tauri -- dev         # run it while you tinker
npm run tauri -- build       # release build
```

On macOS, copy the finished app into place with:

```sh
cp -R src-tauri/target/release/bundle/macos/BlitzLM.app ~/Applications/
```

(If the DMG step ever flakes out because Finder is busy, build just the app
with `npm run tauri -- build --bundles app` — that's the bundle used here.
macOS/Apple Silicon is the tested path; the Windows/Linux code paths exist
but haven't had the same workout yet.)

## Under the hood

Not much, on purpose. The React side is a single launcher screen.
llama.cpp does all the actual inference; BlitzLM just
keeps it organised and out of your way. Design notes and history live in
[DESIGN.md](DESIGN.md).

And the name: it was "EasyLM" until a quick availability check found that
name very taken. BlitzLM was free.

Enjoy!
