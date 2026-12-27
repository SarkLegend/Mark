# Mark

**Portable Windows stealth AI visual overlay built in pure native Win32 Rust with Direct2D and DirectWrite.**

[![Rust 2021](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)
[![Win32 + Direct2D](https://img.shields.io/badge/UI-Win32%20%2B%20Direct2D-0078D6.svg)](#architecture)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6.svg)](#requirements)
[![WebView2 / Node](https://img.shields.io/badge/WebView2%20%2F%20Node-Zero-2ea44f.svg)](#architecture)
[![Portable Binary](https://img.shields.io/badge/Single%20Binary-3.14%20MiB-1f6feb.svg)](#quick-start)
[![Version](https://img.shields.io/badge/Version-v0.4.0-blue.svg)](#quick-start)

Mark captures your active monitor, a selected screen region, or clipboard text directly into RAM, streams Markdown answers from an OpenAI-compatible vision API, supports follow-up Q&A and prompt presets, and renders inside a single-process always-on-top overlay excluded from screen capture (`WDA_EXCLUDEFROMCAPTURE`).

---

## Key Features

- **Single-Process Native Win32 Overlay** — Zero Tauri, zero WebView2, zero Node/npm/JS. Renders with software Direct2D (`ID2D1DCRenderTarget`) + DirectWrite grayscale antialiasing, cached Markdown/code/input layouts, single-layout chip measurement, reused hit/field buffers, borrowed formats and brushes, reusable UTF-16 scratch buffers, and single-pass pre-draw scroll sync via `UpdateLayeredWindow(ULW_ALPHA)` in a 3.14 MiB binary (3,294,208 bytes, v0.4.0) and 1 process.
- **Win32 Stealth & Capture Exclusion** — Applies `WDA_EXCLUDEFROMCAPTURE` (`0x11`) before and after every `SW_SHOWNOACTIVATE` transition and on `WM_DPICHANGED`. Stealth sets `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` and clears `WS_EX_APPWINDOW`; Interactive toggles only `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`.
- **Hideable System Tray** — Native `Shell_NotifyIconW` notification-area icon (`Show / Hide`, `Toggle Stealth / Interactive`, `Hide Tray Icon`, `Quit`) with `TaskbarCreated` recovery. Toggle with `Ctrl+Alt+T` without unregistering global hotkeys.
- **Native Win32 Region Snip** — Dedicated `mark-snip` GDI thread renders dual bright/dimmed 32bpp DIBs (`MarkNativeSnipOverlay`) with `SnipGate`/`SnipGuard` serialization, bright-DIB cropping, zero-overdraw `subtract_rect` blits, multi-monitor negative-coordinate & mixed-DPI handling, and instant `Esc` / right-click cancellation.
- **Smart PNG/JPEG Capture & RAM Zeroization** — Fused fixed-point box-area downscale to max width `1600` px. Region snips up to `600,000` px encode as lossless PNG when `<= 256 KiB` (otherwise JPEG Q92 up to `1,000,000` px or Q85 above); full-monitor captures encode as JPEG Q85 strictly in RAM. Captures, raw snip `PendingSnip` buffers, snip DIBs, plaintext API keys, and streamed/history answers are zeroized on clear, replace, or drop.
- **Analyze Clipboard, Follow-up Q&A & History Ring** — Analyze copied text directly with `Ctrl+Alt+V` using the active system prompt preset, ask follow-up questions from the Interactive bottom bar (preserving the active screenshot or falling back to the current text answer in history), and browse up to 5 recent in-RAM answers via `‹ n/m ›` navigation in the header.
- **Prompt Presets & Text Scale** — Built-in **Default**, **Concise**, **Code / Solve**, **Translate**, and **Explain Error** presets with header quick-cycle, Settings dropdown/editor, and a live **Text Scale** slider (`85%–130%`) for Markdown, code, table, and math typography.
- **Vision Streaming & SSE Parser** — Direct `serde_json::to_writer` streaming JSON serialization avoids intermediate `Value` and data-URI copies (no `reqwest/json` feature), and shared pooled `reqwest` clients run on a single `current_thread` `tokio` worker thread with an `O(N)` UTF-8-safe shrinking `SseByteParser` (`1 MiB` line cap, shrinks after oversized split lines, EOF non-SSE JSON fallback, `64 KiB` error body cap, mid-stream partial answer preservation with clean Copy All).
- **Native Markdown AST, Syntax Highlighting & Pretty Math** — Parses GFM Markdown into a structured AST (`pulldown-cmark` 0.13, no HTML renderer) with lazy-loaded `syntect` 5 using a built-in minimal `base16-ocean.dark` theme (drops `default-themes`), `Arc<[Vec<CodeSpan>]>` incremental highlight cache, Copy buttons per code block, clickable validated links, and pure-Rust TeX-to-Unicode math (`Cambria Math` + centered stacked simple fractions).
- **Multi-Provider, Keyboard Navigation & Polish** — Presets for **Hexide**, **eide.pro**, **CoArena**, and **Custom** OpenAI-compatible endpoints, `/models` discovery with filterable dropdown, `(text only)` vision tags when `capabilities.vision` is explicitly `false`, remembered last model & `reasoning_effort` per provider, persisted window geometry, opacity slider (`0.40..=0.95`), collapsible 10-hotkey recorder, full Settings keyboard navigation (`Tab` / `Shift+Tab` / `Ctrl+S` / dropdown arrows + Enter), and polished Empty/Loading/Error cards with **Copy** error and **Dismiss** actions.
- **Portable & Credential-Isolated** — Compiles into a single standalone `Mark.exe` (`opt-level = "s"`, fat LTO, stripped symbols, `panic = "abort"`). `settings.json` stays portable next to the executable while API keys live exclusively in Windows Credential Manager.

---

## Default Global Hotkeys

All hotkeys can be customized in **Settings** (validated for syntax, bare-key rules, and duplicates before saving, with startup conflict fallback):

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+S` | Capture full active monitor and ask AI |
| `Ctrl+Alt+A` | Open native Win32 region snip overlay |
| `Ctrl+Alt+H` | Show / Hide overlay window |
| `Ctrl+Alt+I` | Toggle **Stealth** (click-through) / **Interactive** mode |
| `Ctrl+Alt+T` | Show / Hide system tray icon |
| `Ctrl+Alt+Up` / `Down` | Scroll overlay content up / down (repeats while held) |
| `Ctrl+Alt+X` | Cancel active snip or AI stream and clear output (zeroizes capture RAM) |
| `Ctrl+Alt+C` | Copy last answer Markdown to clipboard (works in Stealth mode) |
| `Ctrl+Alt+V` | Analyze clipboard text with active system prompt preset |

---

## Quick Start

### Requirements

- **OS:** Windows 10 / Windows 11 (x64)
- **Runtime:** None (uses built-in Windows Direct2D/DirectWrite; no WebView2 required)
- **API Key:** An API key for Hexide, eide.pro, CoArena, or any OpenAI-compatible vision endpoint

### Usage

1. Download `Mark.exe` from the [GitHub Releases](../../releases) page and place it in any folder (for example, `C:\Mark\Mark.exe`).
2. Run `Mark.exe`. The overlay starts in **Stealth** mode (click-through, hidden from taskbar and screen capture).
3. Press `Ctrl+Alt+I` to switch to **Interactive** mode, click the gear icon to open **Settings**, pick your provider, paste your API key, and click **Save changes** (stored in Windows Credential Manager).
4. Press `Ctrl+Alt+I` to return to **Stealth** mode, then press `Ctrl+Alt+S` (full monitor) or `Ctrl+Alt+A` (region snip) to analyze what is on your screen.

---

## Build from Source

Requires the [Rust toolchain](https://rustup.rs/) (MSVC target on Windows):

```powershell
# Ensure Cargo is on PATH
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

# Type check (expect 0 errors, 0 warnings)
cargo check --manifest-path C:\Mark\Cargo.toml

# Lint check (expect 0 errors, 0 warnings)
cargo clippy --manifest-path C:\Mark\Cargo.toml --all-targets -- -D warnings

# Run unit tests (101 tests)
cargo test --manifest-path C:\Mark\Cargo.toml

# Build optimized standalone release binary
cargo build --release --manifest-path C:\Mark\Cargo.toml
Copy-Item -Force C:\Mark\target\release\mark.exe C:\Mark\Mark.exe
```

---

## Architecture

```text
C:\Mark
├── Cargo.toml         # Pure Win32/Direct2D/DirectWrite deps, fat LTO release profile
├── build.rs           # Compiles mark.rc via embed-resource
├── mark.rc            # Embedded app icon (ID 1) and VERSIONINFO
├── icons/icon.ico     # Application & tray icon
└── src/
    ├── main.rs        # PerMonitorV2 DPI, single-instance mutex, GUI subsystem entry
    ├── lib.rs         # Win32 window loop, tokio worker thread, Settings save/rollback
    ├── core.rs        # Shared AppCore + PostMessageW UiEvent queue + RAM zeroizer
    ├── stealth.rs     # HWND stealth styles, WDA_EXCLUDEFROMCAPTURE, UTF-16 clipboard
    ├── hotkeys.rs     # Win32 RegisterHotKey manager, validation, fallback, recorder map
    ├── tray.rs        # Shell_NotifyIconW tray icon + popup menu + TaskbarCreated
    ├── snip.rs        # Native GDI region snip overlay (MarkNativeSnipOverlay)
    ├── capture.rs     # Multi-monitor capture, fused downscale, smart PNG/JPEG, PendingSnip zeroize
    ├── ai.rs          # Pooled reqwest clients, UserInput streaming, ZeroizeString, shrinking SSE parser
    ├── markdown.rs    # pulldown-cmark AST + built-in base16-ocean.dark + Arc highlight cache
    ├── ui_state.rs    # View state machine, TextFieldState, ScrollState, SettingsFormState, HitRegion
    ├── render.rs      # Software Direct2D/DirectWrite + cached layouts + text scale renderer
    └── settings.rs    # Portable atomic settings.json (presets, profiles, fontScale) + Credential Manager
```

### Security & Privacy Invariants

- **RAM-only captures & zeroization:** Screenshots are never written to disk. Clearing output or dropping `PendingSnip`, snip DIBs, `SettingsFormState`, `HistoryRing`, or `ZeroizeString` guards wipes capture pixels, API keys, and answers from RAM.
- **Credential isolation:** API keys are stored per provider in Windows Credential Manager (`mark-ai-overlay`) and never written to `settings.json`. `ApiKeyAction` preserves existing keys when untouched or when Credential Manager reads fail.
- **Input & URL hardening:** Raw Markdown HTML stays literal text, unsafe link schemes are stripped, external links (`explorer.exe`) and provider Base URLs allow only valid `http://`/`https://` URLs, and `Local\MarkOverlaySingleInstance` enforces a single running instance.
- **Zero idle timers:** Animation, caret, and feedback timers are killed immediately when inactive.
