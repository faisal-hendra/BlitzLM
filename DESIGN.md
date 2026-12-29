# BlitzLM — design rules

## Design rules

These three rules outrank everything else:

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

## What BlitzLM is

A thin native wrapper around llama.cpp. It manages a local GGUF library
and llama.cpp runtime builds, starts the right `llama-server` for the
chosen model, and shows the llama.cpp chat UI in a native window. No
browser, no terminal window, no shell scripts at runtime. Any GGUF loads;
the runtime to use is picked per model, or by hand.

## Where things live

All state in one hidden folder in the home directory:

```
~/.blitzlm/
├── runtime/    # llama.cpp builds, one folder per build (any name works)
├── models/     # GGUFs with their mmproj companions
├── downloads/  # staging for imports and runtime downloads
├── logs/       # server.log, app.log
└── config.json # last choices and settings
```
