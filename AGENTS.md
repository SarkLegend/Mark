# Mark — Agent Handoff Guide

Portable Windows stealth AI visual overlay (`C:\Mark`). Single-process native Win32 + Direct2D/DirectWrite Rust GUI binary (zero Tauri, zero WebView2, zero Node/npm/TypeScript).

## Architecture

- **Build & Packaging**: [Cargo.toml](Cargo.toml), [build.rs](build.rs), [mark.rc](mark.rc), [icons/icon.ico](icons/icon.ico), [.github/workflows/ci.yml](.github/workflows/ci.yml), [.github/workflows/release.yml](.github/workflows/release.yml)
  - Version `0.4.1` (`v0.4.1`). `embed-resource = "3"` compiles `mark.rc` (icon resource ID `1` + `VERSIONINFO`) into `Mark.exe`.
  - Release profile: `opt-level = "s"`, fat LTO, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`.
  - GitHub Actions CI runs `cargo check`, `clippy --all-targets -- -D warnings`, and `cargo test` on `windows-latest`; `release.yml` triggers on `v*` tags to build and publish `Mark.exe` + `Mark.exe.sha256`.
  - Zero standalone UI/CSS/JS folders; zero debug bridge plugins.
- **Entry & Window Loop**: [src/main.rs](src/main.rs) -> [src/lib.rs](src/lib.rs)
  - `main.rs` sets `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, acquires `Local\MarkOverlaySingleInstance`, and calls `mark_lib::run()`.
  - `lib.rs` creates the `MarkOverlayWindow` (saved clamped `window` geometry or centered `440×560` DIP, min `340×320` DIP, persisted on `WM_DESTROY`, `WS_POPUP` with layered stealth ex-styles), hosts a single `current_thread` `tokio` worker thread solely for `reqwest` streaming, runs single-pass `paint_now()` with `Arc` `ModelPool` snapshots, handles `WM_HOTKEY`, `WM_APP_EVENT`, `WM_APP_TRAY`, `WM_NCHITTEST` (6-DIP resize + header drag in Interactive mode), `WM_GETMINMAXINFO`, `WM_DPICHANGED`, `WM_ACTIVATE`, `WM_CAPTURECHANGED`, `WM_TIMER`, `WM_SYSKEYDOWN`/`WM_SYSCHAR` routing via `should_capture_sys_key` for `Alt+<key>`/`F10`/`Alt+F4` hotkey recording, `should_ignore_char_modifiers` (`ctrl && !alt`) so `AltGr` characters insert into Follow-up and Settings text inputs, full Settings keyboard navigation (`Tab`/`Shift+Tab`/`Ctrl+S`/dropdown arrows + clamped Enter), follow-up Q&A (`resolve_followup_input` + `resolve_followup_prev_answer` gating capture attachment by `capture_id` with history fallback for text-only answers), hotkey suspension cleanup on `StreamStarted`, URL/provider validation (`validate_external_url`, `validate_sync_base_url`, `validate_provider_base_url`, `validate_provider_settings`), and `save_settings` with disk/hotkey rollback and `ApiKeyAction` safety.
- **Shared Core & Event Queue**: [src/core.rs](src/core.rs)
  - `AppCore` (`Arc<AppCore>`): `hwnd`, `tokio::runtime::Handle`, `UiEvent` queue + `PostMessageW(WM_APP_EVENT)`, `settings`, `active_hotkeys`, `interactive`, `active_stream` (`AbortHandle`), `stream_gen`, `snip_escape_registered`, `shortcuts_suspended`, `tray_visible`, `model_pool` (`Arc<[String]>` `models`, `Arc<HashMap<...>>` `model_efforts` & `model_vision`), `sync_gen`, `has_api_key`, monotonic `next_capture_id`, `last_request` (`Mutex<Option<LastRequest>>` for `Image`/`Text`/`FollowUp` retry), `history` (`Mutex<HistoryRing>`, 5-entry ring with `capture_id` and drop zeroization).
  - `zeroize_bytes()`, `zeroize_string()`, `ZeroizeBytes`/`ZeroizeString`/`ZeroizeArcString` drop guards, `zeroize_arc_string()`, and `clear_capture_ram()` zeroize uniquely owned in-RAM base64 capture/request buffers (`bytes.fill(0); std::hint::black_box(&bytes)`) outside mutex locks and clear `HistoryRing` entries.
- **Win32 Stealth Window & Clipboard**: [src/stealth.rs](src/stealth.rs)
  - Direct Win32 `HWND` management (`GWL_EXSTYLE`, `SW_HIDE`, `SW_SHOWNOACTIVATE`, `SetForegroundWindow`, `SetWindowDisplayAffinity(..., 0x11)` = `WDA_EXCLUDEFROMCAPTURE`).
  - Keeps `WS_EX_LAYERED` set in both modes so `UpdateLayeredWindow` never loses its alpha surface; toggles only `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` (Stealth sets `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` and clears `WS_EX_APPWINDOW`).
  - UTF-16 Win32 clipboard write (`copy_text_to_clipboard` allocates/populates `HGLOBAL` via `alloc_utf16_hglobal` + `GlobalMemGuard` before `EmptyClipboard()`, freeing on any pre-transfer failure) and read (`read_text_from_clipboard`, capped at `MAX_CLIPBOARD_BYTES` = 2 MiB via `check_clipboard_byte_len`, `decode_utf16_nul` no-CRLF fast path + intermediate `zeroize_string` when normalizing `\r\n` -> `\n`), plus `SingleInstanceGuard` (`Local\MarkOverlaySingleInstance`).
- **Global Hotkeys**: [src/hotkeys.rs](src/hotkeys.rs)
  - Win32 `RegisterHotKey` / `UnregisterHotKey` bound to main `HWND`: IDs `1..=8`, `10`, and `11` (`Ctrl+Alt+S` full capture, `Ctrl+Alt+A` region snip, `Ctrl+Alt+H` show/hide, `Ctrl+Alt+I` stealth/interactive mode, `Ctrl+Alt+Up/Down` scroll with key repeat, `Ctrl+Alt+X` cancel/clear, `Ctrl+Alt+T` show/hide tray icon, `Ctrl+Alt+C` copy last answer, `Ctrl+Alt+V` analyze clipboard text) + ID `9` temporary global `Escape` while snip is active.
  - Rejects invalid syntax, bare keys (except `F1–F24`), and duplicate `(mods, vk)` before unregistering; startup conflict fallback skips already-reserved combos; `MOD_NOREPEAT` on non-scroll hotkeys; `combo_from_vk` backs the Settings hotkey recorder.
- **System Tray**: [src/tray.rs](src/tray.rs)
  - Win32 `Shell_NotifyIconW` + `CreatePopupMenu` / `TrackPopupMenu` (`Show / Hide`, `Toggle Stealth / Interactive`, `Hide Tray Icon`, `Quit`), icon resource ID `1` with `IDI_APPLICATION` fallback, `TrayState` tracking `wanted` vs `added` so failed `NIM_ADD` never desyncs `is_visible()`/`core.tray_visible` (synced on startup, `ToggleTray`, `IDM_HIDE_TRAY`, and `TaskbarCreated`), and `TaskbarCreated` recovery.
- **Native Win32 Region Snip**: [src/snip.rs](src/snip.rs)
  - Dedicated OS thread (`mark-snip`) running a raw Win32 GDI `WS_POPUP` overlay (`MarkNativeSnipOverlay`) with `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` and `WDA_EXCLUDEFROMCAPTURE`.
  - Dual 32bpp DIBs (`write_bgra_pair_into` using length-clamped `as_chunks::<4>()`), `SnipGate`/`SnipGuard` generation serialization (`SnipGuard::generation()`, `should_crop_snip`, `take_encoded_snip_if_current` re-checking session currency after `GetMessageW` exit and encoding while zeroizing stale `ZeroizeString` base64), early drop of `pending.image` before allocating `back_bmp`, zeroization of both `dim_ptr` and `bright_ptr` DIB pixel buffers before `DeleteObject` (and on back-buffer allocation failure), direct crop from the bright BGRA DIB, zero-overdraw `subtract_rect` blits, corner brackets, clamped dimensions badge (`place_badge_origin`), `SW_SHOWNOACTIVATE`, ignores `WM_DPICHANGED` resize, temporary global `Escape` via `UiEvent::SnipEscape`, cancels on `Esc` or right-click.
- **Multi-Monitor Capture & Crop**: [src/capture.rs](src/capture.rs)
  - Active monitor lookup via `Monitor::from_point` with `i64` `point_in_rect` fallback (safe for negative coordinates). `PendingSnip` zeroizes its RGBA buffer on drop (no `Clone`).
  - Fused fixed-point box-area downscale (`pixels_rect_to_rgb_scaled`, max width `1600` px) from RGBA/BGRA to RGB. Full captures encode JPEG Q85; region snips (`encode_snip_rgb_to_base64`) use lossless PNG when `<= 600,000` px and `<= 256 KiB`, else JPEG Q92 (`<= 1,000,000` px) or Q85 strictly in RAM (zeroizing intermediate buffers).
- **Stateless AI Streaming & SSE**: [src/ai.rs](src/ai.rs)
  - Shared pooled `reqwest` clients (`models_http_client`, `stream_http_client`, 180 s read timeout; `reqwest/json` feature dropped in favor of direct `serde_json`) on `core.runtime` for OpenAI-compatible `POST {base_url}/chat/completions` (`stream: true`) via `UserInput::{Image, Text, FollowUp}`. `serialize_chat_request_bytes` measures the exact serialized length with a zero-alloc `CountingWriter`, allocates via `try_reserve_exact` inside `ZeroizeBytes` (zero unzeroized reallocation), and writes JSON + PNG/JPEG data URIs via zero-alloc `collect_str`, wrapped in `bytes::Bytes::from_owner` via `zeroizing_body()` so the request body preserves `Content-Length` and zeroizes on drop, error, or abort (zero new crates; `bytes = "1.7"` already locked). `api_key` and `full_md` use `ZeroizeString` (`api_key` dropped immediately after building the request before awaiting the stream).
  - `SseByteParser`: `O(N)` line framing, `1 MiB` line safety cap, shrinks `buf` back down when capacity exceeds `16 KiB` after oversized split lines, frees `raw_fallback` capacity on first `data:` line, split UTF-8 preservation, EOF non-SSE JSON error/completion fallback, shared bounded response reader (`read_bounded_body` / `read_http_error`: `64 KiB` truncating non-2xx error cap, `2 MiB` strict `/models` 2xx cap), unified `start_retry_stream` replaying `LastRequest`, throttled `Thinking… N chars` reasoning deltas (250 ms), adaptive 40–250 ms `markdown::parse_markdown_with_cache` emits (`UiEvent::StreamDoc`), mid-stream partial answer preservation with container-aware fence closing (`open_code_fence_close_line`) and clean Copy All markdown.
- **Native Markdown AST & Pretty Math**: [src/markdown.rs](src/markdown.rs)
  - `pulldown-cmark` 0.13 (no HTML renderer) + `syntect` 5 (`default-themes` dropped; minimal built-in `base16-ocean.dark` rule table, lazy-loaded syntax set on first code block) producing `MarkdownDoc` AST + `HighlightedLines` (`Arc<[Vec<CodeSpan>]>`) with incremental `HighlightCache` returning O(1) `Arc` clones for closed blocks. Container-aware `open_code_fence` / `open_code_fence_close_line` track nested blockquotes and lists (plus thematic breaks and CommonMark tab stops), and `parse_markdown_impl` scans trailing container-end events so unclosed nested fences stream incrementally without bloating `HighlightCache.entries`.
  - Pure-Rust `format_latex_pretty` (depth-capped at `MAX_LATEX_DEPTH = 32` via `format_latex_pretty_inner`, with unbraced control-sequence support in `read_braced_group`) + `split_simple_fraction` for TeX-to-Unicode math (`Cambria Math` runs and centered stacked fractions for display math); `normalize_latex_delimiters` resets `inline_ticks` at blank-line paragraph boundaries outside fences. Raw HTML stays literal text; unsafe link schemes are stripped via `is_safe_url`.
- **UI State Machine & Controls**: [src/ui_state.rs](src/ui_state.rs)
  - `UiState` view precedence (`Settings` > `Error` > `Output` > `Loading` > `Empty`), `has_retry`/`current_capture_id`/`retry_capture_id` retry visibility gated by active capture ID and non-older history, `ScrollState` (40-DIP auto-follow pinning), `TextFieldState` (UTF-8 safe, `Cow<'_, str>` `display_text`, UTF-16 offset conversion for DirectWrite, masking, selection, zeroized `clean_insert_text` newline stripping/normalization, clipboard copy/cut/paste with zeroized paste buffers and caret reset in Settings), `SettingsFormState` (zeroizes `api_key` on drop; `on_text_field_edited` resets filter scroll/highlight), `HitRegion`/`HitId`.
- **Direct2D Software Renderer**: [src/render.rs](src/render.rs)
  - `ID2D1DCRenderTarget` (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + DirectWrite (`Segoe UI`, `Consolas`, `Cambria Math`) + `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` -> 32bpp top-down DIB presented via `UpdateLayeredWindow(ULW_ALPHA)`.
  - Borrows `&IDWriteTextFormat` (via `FmtId`) and `&ID2D1SolidColorBrush` (via `get_brush`) with zero per-frame COM `AddRef`/`Release`, maintains scaled `ContentFormats` (`fontScale` `0.85..=1.30`), reuses `u16_scratch: Vec<u16>` (full-capacity zeroized via `zeroize_u16_vec` after unmasked API key layout, before shrinking when > `64 KiB`, and in `Renderer::drop`) and `last_frame.hits`/`fields` with index-guarded `retain_mut`/`retain`, draws measured chip layouts in one pass via `draw_measured_layout`, tracks `dropdown_visible_rows`, caches Markdown/code `IDWriteTextLayout`s (`CachedOutputLayout`, invalidated on `Arc::ptr_eq`, width, DPI, or `font_scale`; cleared when `ui.doc.is_none()`), caches text input layouts (5 slots incl. Follow-up; never caching unmasked API keys), and computes `content_h` + syncs `ScrollState` before drawing in all views so `paint_now()` renders in a single pass.
  - `hit_test_link()` reads directly from `CachedOutputLayout` gated by `output_vp.contains()` and shares `hit_test_layout_links` across both `RichText` blocks and `CachedTableCell` header/body cells (`table_cell_at_point`/`table_cell_rect_and_origin`). `draw_footer()` keeps a 3×2 layout (`footer_item_rects`, `footer_chip_max_w`) inside `FOOTER_H = 40.0` at `MIN_W_DIP = 340.0`. All DirectWrite `DWRITE_TEXT_RANGE` offsets are strictly UTF-16 code units.
  - Renders Header (incl. preset/model chips + history `‹ n/m ›`), Footer, Empty, Loading, Error (with Copy & Dismiss), Follow-up bar, rich Output (headings, lists, task checkboxes, blockquotes, wrapped `syntect` code blocks + Copy buttons, GFM tables, clickable validated links, display math), Settings (clipped above sticky Cancel/Save bar, provider/effort/preset/filterable-models dropdowns with `(text only)` vision tags, opacity `0.40..=0.95` & text scale `0.85..=1.30` sliders, collapsible 10-hotkey recorder), scrollbar (track + thumb), and `Latest` pill.
  - Zero idle timers: `TIMER_ANIM` (33 ms) only while streaming & visible, `TIMER_CARET` (530 ms) only while a text input is focused in Interactive mode & visible, `TIMER_FEEDBACK` (2000 ms one-shot, re-armed on fire if newer badges remain).
- **Settings & Secrets**: [src/settings.rs](src/settings.rs)
  - Portable `settings.json` next to the running `.exe` (atomic `<file_name>.tmp` write via `temp_settings_path` + rename), schema backward-compatible with v0.2.3 (optional `window` bounds, `providerProfiles` per-provider model/effort memory, `fontScale` `0.85..=1.30`, and optional `promptPresets`/`activePreset` falling back to `systemPrompt`; `normalize_prompt_presets` remaps `active_preset` to surviving indices or clears to `None` when the active preset or all custom presets are dropped). Provider presets (`Hexide` / `eide.pro` / `CoArena` / `Custom`), effort option resolution, `ApiKeyAction` keyring-read safety.
  - API keys stored only in Windows Credential Manager via `keyring` (`service: "mark-ai-overlay"`, entries: `hexide-api-key`, `eide-api-key`, `coarena-api-key`, `custom-api-key`).

## Commands (PowerShell)

Ensure `$env:USERPROFILE\.cargo\bin` is in `PATH`:

```powershell
# Type/compile check (expect 0 errors, 0 warnings)
cargo check --manifest-path C:\Mark\Cargo.toml

# Lint check (expect 0 errors, 0 warnings)
cargo clippy --manifest-path C:\Mark\Cargo.toml --all-targets -- -D warnings

# Unit tests (138 tests)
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
