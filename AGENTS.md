# Mark — Agent Handoff Guide

Portable Windows stealth AI visual overlay (`C:\Mark`). Single-process native Win32 + Direct2D/DirectWrite Rust GUI binary (zero Tauri, zero WebView2, zero Node/npm/TypeScript).

## Architecture

- **Build & Packaging**: [Cargo.toml](Cargo.toml), [build.rs](build.rs), [mark.rc](mark.rc), [icons/icon.ico](icons/icon.ico)
  - `embed-resource = "3"` compiles `mark.rc` (icon resource ID `1` + `VERSIONINFO`) into `Mark.exe`.
  - Release profile: `opt-level = "s"`, fat LTO, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`.
  - Zero standalone UI/CSS/JS folders; zero debug bridge plugins.
- **Entry & Window Loop**: [src/main.rs](src/main.rs) -> [src/lib.rs](src/lib.rs)
  - `main.rs` sets `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, acquires `Local\MarkOverlaySingleInstance`, and calls `mark_lib::run()`.
  - `lib.rs` creates the `MarkOverlayWindow` (saved clamped `window` geometry or centered `440×560` DIP, min `340×320` DIP, persisted on `WM_DESTROY`, `WS_POPUP` with layered stealth ex-styles), hosts a single `current_thread` `tokio` worker thread solely for `reqwest` streaming, runs single-pass `paint_now()` with `Arc` `ModelPool` snapshots, handles `WM_HOTKEY`, `WM_APP_EVENT`, `WM_APP_TRAY`, `WM_NCHITTEST` (6-DIP resize + header drag in Interactive mode), `WM_GETMINMAXINFO`, `WM_DPICHANGED`, `WM_ACTIVATE`, `WM_CAPTURECHANGED`, `WM_TIMER`, mouse/keyboard input, URL/provider validation (`validate_external_url`, `validate_sync_base_url`, `validate_provider_base_url`, `validate_provider_settings`), and `save_settings` with disk/hotkey rollback and `ApiKeyAction` safety.
- **Shared Core & Event Queue**: [src/core.rs](src/core.rs)
  - `AppCore` (`Arc<AppCore>`): `hwnd`, `tokio::runtime::Handle`, `UiEvent` queue + `PostMessageW(WM_APP_EVENT)`, `settings`, `active_hotkeys`, `interactive`, `active_stream` (`AbortHandle`), `stream_gen`, `snip_escape_registered`, `shortcuts_suspended`, `tray_visible`, `model_pool` (`Arc<[String]>` `models`, `Arc<HashMap<...>>` `model_efforts` & `model_vision`), `sync_gen`, `has_api_key`, `last_capture` (`Option<Arc<String>>`), `last_markdown`.
  - `zeroize_arc_string()` and `clear_capture_ram()` zeroize uniquely owned in-RAM base64 capture buffers (`bytes.fill(0); std::hint::black_box(&bytes)`) and clear `last_markdown`.
- **Win32 Stealth Window & Clipboard**: [src/stealth.rs](src/stealth.rs)
  - Direct Win32 `HWND` management (`GWL_EXSTYLE`, `SW_HIDE`, `SW_SHOWNOACTIVATE`, `SetForegroundWindow`, `SetWindowDisplayAffinity(..., 0x11)` = `WDA_EXCLUDEFROMCAPTURE`).
  - Keeps `WS_EX_LAYERED` set in both modes so `UpdateLayeredWindow` never loses its alpha surface; toggles only `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` (Stealth sets `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` and clears `WS_EX_APPWINDOW`).
  - UTF-16 Win32 clipboard write (`copy_text_to_clipboard`) and read (`read_text_from_clipboard`, `\r\n` -> `\n`), plus `SingleInstanceGuard` (`Local\MarkOverlaySingleInstance`).
- **Global Hotkeys**: [src/hotkeys.rs](src/hotkeys.rs)
  - Win32 `RegisterHotKey` / `UnregisterHotKey` bound to main `HWND`: IDs `1..=8` and `10` (`Ctrl+Alt+S` full capture, `Ctrl+Alt+A` region snip, `Ctrl+Alt+H` show/hide, `Ctrl+Alt+I` stealth/interactive mode, `Ctrl+Alt+Up/Down` scroll with key repeat, `Ctrl+Alt+X` cancel/clear, `Ctrl+Alt+T` show/hide tray icon, `Ctrl+Alt+C` copy last answer) + ID `9` temporary global `Escape` while snip is active.
  - Rejects invalid syntax, bare keys (except `F1–F24`), and duplicate `(mods, vk)` before unregistering; startup conflict fallback skips already-reserved combos; `MOD_NOREPEAT` on non-scroll hotkeys; `combo_from_vk` backs the Settings hotkey recorder.
- **System Tray**: [src/tray.rs](src/tray.rs)
  - Win32 `Shell_NotifyIconW` + `CreatePopupMenu` / `TrackPopupMenu` (`Show / Hide`, `Toggle Stealth / Interactive`, `Hide Tray Icon`, `Quit`), icon resource ID `1` with `IDI_APPLICATION` fallback, and `TaskbarCreated` recovery.
- **Native Win32 Region Snip**: [src/snip.rs](src/snip.rs)
  - Dedicated OS thread (`mark-snip`) running a raw Win32 GDI `WS_POPUP` overlay (`MarkNativeSnipOverlay`) with `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` and `WDA_EXCLUDEFROMCAPTURE`.
  - Dual 32bpp DIBs (`write_bgra_pair_into` using length-clamped `as_chunks::<4>()`), `SnipGate`/`SnipGuard` generation serialization, early drop of `pending.image` before allocating `back_bmp`, direct crop from the bright BGRA DIB, zero-overdraw `subtract_rect` blits, corner brackets, clamped dimensions badge (`place_badge_origin`), `SW_SHOWNOACTIVATE`, ignores `WM_DPICHANGED` resize, temporary global `Escape` via `UiEvent::SnipEscape`, cancels on `Esc` or right-click.
- **Multi-Monitor Capture & Crop**: [src/capture.rs](src/capture.rs)
  - Active monitor lookup via `Monitor::from_point` with `i64` `point_in_rect` fallback (safe for negative coordinates).
  - Fused fixed-point box-area downscale (`pixels_rect_to_rgb_scaled`, max width `1600` px) from RGBA/BGRA to RGB, JPEG (`quality = 85`) -> base64 strictly in RAM.
- **Stateless AI Streaming & SSE**: [src/ai.rs](src/ai.rs)
  - Shared pooled `reqwest` clients (`models_http_client`, `stream_http_client`, 180 s read timeout; `reqwest/json` feature dropped in favor of direct `serde_json`) on `core.runtime` for single-turn OpenAI-compatible `POST {base_url}/chat/completions` (`stream: true`). `serialize_chat_request_bytes` writes JSON + `data:image/jpeg;base64,...` via zero-alloc `collect_str` straight into a pre-allocated `Vec<u8>`, then drops the task's `Arc<String>` handle before awaiting the stream.
  - `SseByteParser`: `O(N)` line framing, `1 MiB` line safety cap, shrinks `buf` back down when capacity exceeds `16 KiB` after oversized split lines, frees `raw_fallback` capacity on first `data:` line, split UTF-8 preservation, EOF non-SSE JSON error/completion fallback, `64 KiB` non-2xx error body cap, throttled `Thinking… N chars` reasoning deltas (250 ms), adaptive 40–250 ms `markdown::parse_markdown_with_cache` emits (`UiEvent::StreamDoc`), mid-stream partial answer preservation with clean Copy All markdown.
- **Native Markdown AST & Pretty Math**: [src/markdown.rs](src/markdown.rs)
  - `pulldown-cmark` 0.13 (no HTML renderer) + `syntect` 5 (`default-themes` dropped; minimal built-in `base16-ocean.dark` rule table, lazy-loaded syntax set on first code block) producing `MarkdownDoc` AST + `HighlightedLines` (`Arc<[Vec<CodeSpan>]>`) with incremental `HighlightCache` returning O(1) `Arc` clones for closed blocks.
  - Pure-Rust `format_latex_pretty` + `split_simple_fraction` for TeX-to-Unicode math (`Cambria Math` runs and centered stacked fractions for display math). Raw HTML stays literal text; unsafe link schemes are stripped via `is_safe_url`.
- **UI State Machine & Controls**: [src/ui_state.rs](src/ui_state.rs)
  - `UiState` view precedence (`Settings` > `Error` > `Output` > `Loading` > `Empty`), `ScrollState` (40-DIP auto-follow pinning), `TextFieldState` (UTF-8 safe, `Cow<'_, str>` `display_text`, UTF-16 offset conversion for DirectWrite, masking, selection, clipboard copy/cut/paste), `SettingsFormState`, `HitRegion`/`HitId`.
- **Direct2D Software Renderer**: [src/render.rs](src/render.rs)
  - `ID2D1DCRenderTarget` (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite (`Segoe UI`, `Consolas`, `Cambria Math`) + `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` -> 32bpp top-down DIB presented via `UpdateLayeredWindow(ULW_ALPHA)`.
  - Borrows `&IDWriteTextFormat` (via `FmtId`) and `&ID2D1SolidColorBrush` (via `get_brush`) with zero per-frame COM `AddRef`/`Release`, reuses `u16_scratch: Vec<u16>` (shrunk if > `64 KiB`), caches Markdown/code `IDWriteTextLayout`s (`CachedOutputLayout`, invalidated on `Arc::ptr_eq`, width, or DPI change; cleared when `ui.doc.is_none()`), caches Settings input layouts (`FieldLayoutCache`, never caching unmasked API keys; cleared outside Settings), and computes `content_h` + syncs `ScrollState` before drawing in all views so `paint_now()` renders in a single pass.
  - `hit_test_link()` reads directly from `CachedOutputLayout` gated by `output_vp.contains()`. All DirectWrite `DWRITE_TEXT_RANGE` offsets are strictly UTF-16 code units.
  - Renders Header, Footer, Empty, Loading, Error, rich Output (headings, lists, task checkboxes, blockquotes, wrapped `syntect` code blocks + Copy buttons, GFM tables, clickable validated links, display math), Settings (clipped above sticky Cancel/Save bar, provider/effort/filterable-models dropdowns with `(text only)` vision tags, opacity slider `0.40..=0.95`, collapsible 9-hotkey recorder), scrollbar (track + thumb), and `Latest` pill.
  - Zero idle timers: `TIMER_ANIM` (33 ms) only while streaming & visible, `TIMER_CARET` (530 ms) only while a text input is focused in Interactive Settings & visible, `TIMER_FEEDBACK` (2000 ms one-shot, re-armed on fire if newer badges remain).
- **Settings & Secrets**: [src/settings.rs](src/settings.rs)
  - Portable `settings.json` next to the running `.exe` (atomic `.tmp` write + rename), schema backward-compatible with v0.2.3 (optional `window` bounds and `providerProfiles` per-provider model/effort memory). Provider presets (`Hexide` / `eide.pro` / `CoArena` / `Custom`), effort option resolution, `ApiKeyAction` keyring-read safety.
  - API keys stored only in Windows Credential Manager via `keyring` (`service: "mark-ai-overlay"`, entries: `hexide-api-key`, `eide-api-key`, `coarena-api-key`, `custom-api-key`).

## Commands (PowerShell)

Ensure `$env:USERPROFILE\.cargo\bin` is in `PATH`:

```powershell
# Type/compile check (expect 0 errors, 0 warnings)
cargo check --manifest-path C:\Mark\Cargo.toml

# Lint check (expect 0 errors, 0 warnings)
cargo clippy --manifest-path C:\Mark\Cargo.toml --all-targets -- -D warnings

# Unit tests (70 tests)
cargo test --manifest-path C:\Mark\Cargo.toml

# Run debug build
cargo run --manifest-path C:\Mark\Cargo.toml

# Build standalone release .exe and update C:\Mark\Mark.exe
cargo build --release --manifest-path C:\Mark\Cargo.toml
Copy-Item -Force C:\Mark\target\release\mark.exe C:\Mark\Mark.exe
```

## Non-Negotiable Invariants

1. **Zero Tauri, zero WebView2, zero Node/npm/JS** — single-process native Windows GUI binary (`windows_subsystem = "windows"`), portable `Mark.exe` + `settings.json`.
2. **Keep `WS_EX_LAYERED` set in both modes** — clearing it breaks `UpdateLayeredWindow`. Toggle only `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`; always keep `WS_EX_TOOLWINDOW` and clear `WS_EX_APPWINDOW`.
3. **Re-apply `WDA_EXCLUDEFROMCAPTURE` (`0x11`)** before and immediately after every `SW_SHOWNOACTIVATE` transition and on `WM_DPICHANGED`. Never steal focus on show.
4. **Software Direct2D + Grayscale text AA** — keep `D2D1_RENDER_TARGET_TYPE_SOFTWARE` (avoids loading GPU UMD DLLs) and `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` (avoids ClearType alpha fringes on layered windows).
5. **Zero idle timers** — kill `TIMER_ANIM`, `TIMER_CARET`, and `TIMER_FEEDBACK` whenever inactive.
6. **Zero persistence of screenshots or API keys** — captures live strictly in RAM (zeroized on Clear); API keys live only in Windows Credential Manager; `settings.json`, `*.exe`, and `target/` are `.gitignore`d.
7. **Single instance mutex** — keep `Local\MarkOverlaySingleInstance`.
8. **`RegisterHotKey` thread affinity** — all hotkey register/unregister calls (including snip Escape) must execute on the main window UI thread.
