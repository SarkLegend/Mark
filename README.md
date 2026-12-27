# Mark

**Portable Windows stealth AI visual overlay built in pure native Win32 Rust with Direct2D and DirectWrite.**

[![Rust 2021](.github/badges/rust.svg)](https://www.rust-lang.org/)
[![Win32 + Direct2D](.github/badges/ui.svg)](#architecture)
[![Windows 10 / 11 x64](.github/badges/platform.svg)](#requirements)
[![WebView2 / Node: Zero](.github/badges/deps.svg)](#architecture)
[![Single Binary: 3.12 MiB](.github/badges/size.svg)](#download)
[![Version v0.4.0](.github/badges/version.svg)](https://github.com/SarkLegend/Mark/releases/tag/v0.4.0)

Mark captures your active monitor, a selected screen region, or clipboard text directly into RAM, streams Markdown answers from any OpenAI-compatible vision API, and renders them inside a single-process always-on-top overlay excluded from screen capture (`WDA_EXCLUDEFROMCAPTURE`).

[Features](#features) · [Download](#download) · [Hotkeys](#hotkeys) · [Presets & Providers](#presets-and-providers) · [Build](#build-from-source) · [Architecture](#architecture) · [Privacy](#security-and-privacy)

---

## Features

- **Zero-dependency native overlay** — Single-process Win32 + software Direct2D/DirectWrite GUI (`3.12 MiB` release executable). No Tauri, no WebView2, no Node.js, and no runtime installers.
- **Stealth & capture exclusion** — Excluded from screen capture via `WDA_EXCLUDEFROMCAPTURE` and hidden from the taskbar. **Stealth** mode passes clicks through without stealing focus; **Interactive** mode lets you resize, drag, scroll, edit settings, and ask follow-ups.
- **Multi-monitor region snip** — Dedicated native GDI overlay dims the active monitor with bright selection cutout, negative-coordinate and mixed-DPI support, and instant `Esc` or right-click cancellation.
- **Clipboard analysis & follow-up Q&A** — Send copied text straight to the model (`Ctrl+Alt+V`), ask follow-up questions from the Interactive bottom bar, and step through the last 5 in-RAM answers (`‹ n/m ›`).
- **Prompt presets & text scaling** — Switch between 5 built-in presets from the header or **Settings**, and tune Markdown/code/table/math readability live with a **Text Scale** slider (`85%–130%`).
- **Rich native Markdown rendering** — Streaming GFM Markdown with wrapped syntax-highlighted code blocks, per-block **Copy** buttons, clickable validated links, tables, task checkboxes, and TeX-to-Unicode pretty math (with stacked fractions for display math).
- **Multi-provider streaming & model discovery** — Built-in presets for **Hexide**, **eide.pro**, **CoArena**, and **Custom** OpenAI-compatible endpoints, `/models` discovery with search filtering, `(text only)` vision labels, and per-provider remembered model and `reasoning_effort`.
- **Hideable system tray & full keyboard control** — Toggle the tray icon (`Ctrl+Alt+T`) without unregistering global hotkeys. Navigate **Settings** with `Tab`, `Shift+Tab`, arrow keys, `Enter`, and `Ctrl+S`, and copy/dismiss errors directly from cards.
- **RAM-only captures & credential isolation** — Screenshots are never written to disk and are zeroized in memory when cleared or dropped. API keys live exclusively in Windows Credential Manager.

---

## Download

| Asset | Size | Notes |
| --- | ---: | --- |
| [Mark.exe](https://github.com/SarkLegend/Mark/releases/latest/download/Mark.exe) | 3.12 MiB | Standalone portable Windows x64 binary (`v0.4.0`) |
| [Mark.exe.sha256](https://github.com/SarkLegend/Mark/releases/latest/download/Mark.exe.sha256) | 75 B | SHA-256 checksum |

Verify the download in PowerShell:

```powershell
Get-FileHash .\Mark.exe -Algorithm SHA256
Get-Content .\Mark.exe.sha256
```

Browse all versions on [GitHub Releases](https://github.com/SarkLegend/Mark/releases).

### Requirements

- **OS:** Windows 10 / Windows 11 (x64)
- **Runtime:** None (uses built-in Windows Direct2D and DirectWrite)
- **API key:** Any key for Hexide, eide.pro, CoArena, or an OpenAI-compatible vision endpoint

### Usage

1. Download `Mark.exe` and place it in any folder (for example, `C:\Mark\Mark.exe`).
2. Run `Mark.exe`. It starts in **Stealth** mode (click-through, hidden from taskbar and capture).
3. Press `Ctrl+Alt+I` to enter **Interactive** mode, click the gear icon to open **Settings**, choose a provider, paste your API key, and click **Save changes**.
4. Press `Ctrl+Alt+I` to return to **Stealth** mode, then press `Ctrl+Alt+S` (full monitor), `Ctrl+Alt+A` (region snip), or `Ctrl+Alt+V` (clipboard text).

---

## Hotkeys

All 10 global hotkeys can be customized in **Settings** (validated for syntax, bare-key rules, and duplicates before saving, with startup conflict fallback). While a region snip overlay is open, `Escape` is temporarily registered to cancel it.

| Default Shortcut | Action |
| --- | --- |
| `Ctrl+Alt+S` | Capture full active monitor and ask AI |
| `Ctrl+Alt+A` | Open native Win32 region snip overlay |
| `Ctrl+Alt+H` | Show / Hide overlay window |
| `Ctrl+Alt+I` | Toggle **Stealth** (click-through) / **Interactive** mode |
| `Ctrl+Alt+T` | Show / Hide system tray icon |
| `Ctrl+Alt+Up` / `Down` | Scroll overlay content up / down (repeats while held) |
| `Ctrl+Alt+X` | Cancel active snip or stream and clear output (zeroizes capture RAM) |
| `Ctrl+Alt+C` | Copy last answer Markdown to clipboard (works in Stealth mode) |
| `Ctrl+Alt+V` | Analyze clipboard text with the active system prompt preset |

---

## Presets and Providers

### Prompt Presets

Cycle presets directly from the overlay header or edit them in **Settings**:

| Preset | Purpose |
| --- | --- |
| **Default** | Uses your base `systemPrompt` from Settings |
| **Concise** | Direct answer first, then a few short bullet points |
| **Code / Solve** | Final answer or working code first (fenced blocks, KaTeX math), then brief explanation |
| **Translate** | Translates into English (or into Russian if already English), preserving formatting |
| **Explain Error** | Root cause first, then concrete fix steps or a code patch |

### Configuration and Storage

| Item | Location |
| --- | --- |
| Settings, presets, window bounds, provider profiles, hotkeys | `settings.json` beside `Mark.exe` (atomic write + rename) |
| API keys (per provider) | Windows Credential Manager (`mark-ai-overlay`) |
| Screenshots & answer history (up to 5 entries) | RAM only (zeroized on clear, replace, or drop) |

Supported provider presets: **Hexide**, **eide.pro**, **CoArena**, and **Custom** (any OpenAI-compatible `http://` or `https://` endpoint supporting `/chat/completions` streaming and optional `/models` discovery).

---

## Build from Source

Requires the [Rust toolchain](https://rustup.rs/) with the Windows MSVC target. Run from the repository root in PowerShell:

```powershell
# Type check (expect 0 errors, 0 warnings)
cargo check

# Lint check (expect 0 errors, 0 warnings)
cargo clippy --all-targets -- -D warnings

# Run unit tests (101 tests)
cargo test

# Build optimized standalone release binary (fat LTO, stripped, panic=abort)
cargo build --release
Copy-Item -Force target\release\mark.exe Mark.exe
```

### CI and Releases

- **CI (`.github/workflows/ci.yml`):** Runs `cargo check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` on `windows-latest` for every push to `main` and pull request.
- **Release (`.github/workflows/release.yml`):** Triggered by `v*` tags on `windows-latest`; verifies, builds `Mark.exe`, generates `Mark.exe.sha256`, and publishes both assets to GitHub Releases.

---

## Architecture

```text
Mark/
├── Cargo.toml         # Pure Win32/Direct2D/DirectWrite deps, fat LTO release profile
├── build.rs           # Compiles mark.rc via embed-resource
├── mark.rc            # Embedded app icon (ID 1) and VERSIONINFO
├── icons/icon.ico     # Application and tray icon
└── src/
    ├── main.rs        # PerMonitorV2 DPI, single-instance mutex, GUI subsystem entry
    ├── lib.rs         # Win32 window loop, tokio worker thread, Settings save/rollback
    ├── core.rs        # Shared AppCore, PostMessageW UiEvent queue, RAM zeroizer
    ├── stealth.rs     # HWND stealth styles, WDA_EXCLUDEFROMCAPTURE, UTF-16 clipboard
    ├── hotkeys.rs     # Win32 RegisterHotKey manager, validation, fallback, recorder map
    ├── tray.rs        # Shell_NotifyIconW tray icon, popup menu, TaskbarCreated recovery
    ├── snip.rs        # Native GDI region snip overlay (MarkNativeSnipOverlay)
    ├── capture.rs     # Multi-monitor capture, fused downscale, smart PNG/JPEG encoding
    ├── ai.rs          # Pooled reqwest clients, streaming JSON writer, shrinking SSE parser
    ├── markdown.rs    # pulldown-cmark AST, built-in base16-ocean.dark, Arc highlight cache
    ├── ui_state.rs    # View state machine, TextFieldState, ScrollState, SettingsFormState
    ├── render.rs      # Software Direct2D/DirectWrite renderer with cached layouts
    └── settings.rs    # Portable atomic settings.json + Windows Credential Manager
```

### Engineering Highlights

- **Efficient software rendering:** Uses `ID2D1DCRenderTarget` (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) with grayscale DirectWrite antialiasing (`D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`) to avoid GPU UMD DLL loads and ClearType alpha fringes on `UpdateLayeredWindow(ULW_ALPHA)`. Markdown, code, and input `IDWriteTextLayout`s are cached; formats, brushes, hit/field buffers, and UTF-16 scratch buffers are reused across frames.
- **Smart in-RAM image encoding:** Fused fixed-point box-area downscale caps captures at `1600` px wide. Region snips up to `600,000` px encode as lossless PNG when `<= 256 KiB` (otherwise JPEG Q92 up to `1,000,000` px, or Q85 above); full-monitor captures use JPEG Q85.
- **Low-overhead streaming:** Direct `serde_json::to_writer` serialization writes JSON and data URIs without intermediate `Value` copies. Shared pooled `reqwest` clients run on a single `current_thread` `tokio` worker with an `O(N)` UTF-8-safe shrinking `SseByteParser` (`1 MiB` line cap, `64 KiB` error body cap, EOF non-SSE JSON fallback, mid-stream partial answer preservation).
- **Lean Markdown & syntax highlighting:** `pulldown-cmark` 0.13 (no HTML renderer) paired with lazy-loaded `syntect` 5 using a minimal built-in `base16-ocean.dark` theme (drops `default-themes`), incremental `Arc<[Vec<CodeSpan>]>` block caching, and pure-Rust TeX-to-Unicode math (`Cambria Math`).

---

## Security and Privacy

- **RAM-only captures & zeroization:** Screenshots are never written to disk. Clearing output or dropping `PendingSnip`, snip DIBs, `SettingsFormState`, `HistoryRing`, or `ZeroizeString` guards wipes capture buffers, API keys, and answers from memory.
- **Credential isolation:** API keys are stored per provider in Windows Credential Manager (`mark-ai-overlay`) and never saved to `settings.json`. Untouched key fields and failed keyring reads preserve existing credentials.
- **Input & URL hardening:** Raw Markdown HTML renders as literal text, unsafe link schemes are stripped, external links and provider Base URLs accept only valid `http://` or `https://` URLs, and `Local\MarkOverlaySingleInstance` enforces a single running instance.
- **Stealth invariants:** `WS_EX_LAYERED` remains set in both modes while toggling only `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`; `WDA_EXCLUDEFROMCAPTURE` (`0x11`) is re-applied around every `SW_SHOWNOACTIVATE` transition and on `WM_DPICHANGED`.
- **Zero idle timers:** Animation, caret, and feedback timers stop immediately when inactive.
