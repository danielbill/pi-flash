# Changelog

All notable changes to released versions live here; see `docs/CHANGELOG规范.md` for the format.

## [0.11.2] - 2026-12-31

Highlights of this update:
F11 focus mode (normal → wide → focus three-state cycle) + SVG file preview (background rasterization, aligned with Zed) + scheduled-task panel (action bar + today-only / all-logs filter) + fix for the screen jump during auto-retry after disconnects (m00001) + fix for git-bash / WSL-style paths failing to open + idempotent autostart registration + 101 remote APP v0 shell (experimental, off by default)

0. New F11 focus mode: a three-state cycle normal → wide (panels hidden) → focus (true fullscreen, content only); press once more to restore everything as it was;
1. SVG file preview: `.svg` still opens as source by default; the toolbar eye button / right-click "Preview" switches to an image rasterized in the background, re-rendered automatically when content or DPI changes — aligned with Zed's svg_preview;
2. Scheduled-task panel: the second tab at the bottom of the left dock is redefined as "Scheduled Tasks" and gains an action bar (task-page entry moved in + today-only / all-logs filter, remembered across restarts);
3. Fixed the wait row being pushed off-screen and the whole screen refreshing during auto-retry after a disconnect (m00001); intermediate failures are now reduced to one gray line, with only the last failure keeping its error box;
4. Fixed git-bash / WSL mount-style paths (`/d/x`, `/mnt/d/x`) failing to open (joined into `D:\d\x`, os error 3);
5. Autostart is now registered idempotently: an instance with autostart enabled writes its current exe into the registry on every launch, so path drift self-heals at startup;
6. 101 remote APP v0: the PF-side remote service shell lands (outbound WS gateway / pairing credentials / session snapshot / subscription push); starts only with `PI_FLASH_REMOTE=1`, zero overhead by default.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- F11 focus mode, a three-state cycle (normal → wide → focus → normal): wide = panels hidden (reusing the "hide panels" semantics; the panels' previous show/hide state is kept in memory and restored as it was when leaving the cycle — never written to disk, so panel preferences are not polluted); focus = true fullscreen (borders stripped, filling the monitor, taskbar included) + only the content view is rendered — the session page keeps just the message stream + composer (Fn Bar, navigation ruler with its matching spacer, and the bottom status band are all hidden), the editor page keeps just the editing area + bottom status bar (path bar hidden), while title bar / window buttons / dock / control bar are not built at all; press F11 once more to leave fullscreen and restore the panels. The cycle state is not persisted (every launch starts from normal); the key binding has no context restriction and works under any focus. Settings → Shortcuts → Editor group adds a "Hide panels / focus mode" F11 entry (key cap resolved from the keymap, follows rebinding automatically). (b4b006f3, 726f15e0, e5d64911)
- SVG file preview (027, aligned with Zed svg_preview): `.svg` is text, so it still opens as source by default (zero difference from before: html highlighting + soft wrap); the toolbar eye button / right-click "Preview" in source mode switches to preview mode — usvg + resvg rasterize on a background thread (UI never blocks), a "Rendering…" placeholder shows meanwhile, and an invalid SVG shows "Failed to render SVG: <reason>"; pixels are produced at the window DPI (sharp on HiDPI), and the image re-renders automatically when the content or window DPI changes, with stale results discarded rather than delivered; one side capped at 8192 / total pixels capped at 16M (texture-allocation guard), large images clamped into the viewport with aspect ratio preserved; the bitmap is released when the tab is closed. External resources are not resolved (usvg default). (c458ebfb, 78f18518)
- Scheduled-task panel (015): the second tab at the bottom of the left dock is redefined as "Scheduled Tasks" (icon envelope → calendar-clock, unread red dot kept) — an action bar is added above the task run-log list: the single "Scheduled Tasks" button on the left opens the tasks page (the "Task" entry button moved here from the session sub-panel's control bar, same dev flag), and the filter button on the right toggles directly between "Today only / All logs" (icon follows the state, tooltip shows the current state; all logs by default, the choice is persisted and read back at startup); the empty-state text becomes "No scheduled task logs" and is centered. (7a048a22, 27523192, 25b2fcd1)

### Bug fixes
- Auto-retry after a disconnect no longer jumps the screen (m00001): during a retry, the "Error, retrying in N s" row was suddenly pushed off-screen — as if the page had scrolled up by one — followed by a full-screen refresh (intermittent, hard to reproduce). Root cause: when a failed reply streams longer than one screen, auto-retry removed it from the screen → the content suddenly shrank below one screen, but the running-state anti-jump guard (there to keep tool cards from jumping when they shrink mid-turn) blocked the "follow-tail → pin-to-top" scroll-back, leaving the whole backoff window stuck in an intermediate state where bottom alignment dragged the wait row off-screen. Auto-retry now no longer removes failed replies from the screen — same stance as pi's TUI (`context_edit(null)` only prunes the model context, never the screen), and intermediate failed attempts stay on screen; verified on a real machine with no jump at all. (After reopening a session, intermediate failed attempts are still hidden by the existing projection; that stance is undecided.) (05c7249d, 83d397d3)
- git-bash / WSL mount-style paths failed to open: bash tool commands and model output often write D-drive files as `/d/a/b.png` (git-bash mount) or `/mnt/d/a/b.png` (WSL mount); Rust on Windows treats this "rooted but drive-less" form as non-absolute, so `join` produced `D:\d\a\b.png` — clicking it reported "Failed to read (os error 3)". The new `msys_to_win` converts such paths to drive-letter form before the absolute-path check / `join` at four entry points (file chip collection in messages, bash written-file inference, Markdown links, `open_file_tab`); it only recognizes the mount form whose first segment is exactly one ASCII letter — `/tmp/x`, UNC `//srv/share`, `/mntd/x` and already-driven `D:/x` are left untouched. (5cef4dd3)

### Improvements
- Intermediate auto-retry failures are reduced to one gray line: now that failed replies stay on screen, three retries would show three error boxes in a row. End-of-turn shaping keeps the full box only for the last failure (yellow for rate limits / red otherwise), and reduces each earlier intermediate failure to a single placeholder-colored line "Auto-retry did not succeed: <reason>" (no model name, no partial content, no box). (fec1ac36)
- Autostart is now registered idempotently: an instance with "start at login" enabled writes its current exe into the HKCU Run value on every launch (whoever is on registers; no reconciliation) — previously it was written only at the moment the switch was turned on in Settings, so after an update or a move the Run value still pointed at the old exe and you had to go back to Settings and re-toggle to heal it; now it is overwritten and corrected at startup. Launching with the switch off does not touch the registry (deletion happens only when the switch is turned off in Settings). (be5b6df3)
- Switch two-color swap: both states share just accent + bg_panel, swapped — on = accent track + bg_panel knob, off = bg_panel track + accent knob; previously the off state was a bg_selected background + text_muted knob, so the two states did not share a palette. The Mixed (partially selected) knob also switches to bg_panel; the UI component spec is updated accordingly. (ae6e19bb)
- 101 remote APP v0 — PF-side remote service shell (experimental, off by default): groundwork for a phone app to reach PF remotely over the internet, MVP = remote conversation. PF acts as host and keeps an outbound WS connection to a relay gateway (no public IP / port forwarding / DDNS needed; the relay is zero-knowledge — it forwards binary frames as-is by session code, never parsing or storing them); pairing credentials in `<PF data dir>/remote.json` are generated on first enable (24-character session code + 32-character password, base64url from the OS random source), valid hand-edited fields are kept and only invalid ones are rewritten; wire protocol v0 has a single source of truth in `crates/pi-link/src/remoting.rs` (hello / welcome auth, req / res dispatching 9 methods, evt subscription push; single frame ≤ 1 MiB, constant-time password comparison, throttling on auth failures), session snapshot keeps the last 60 items / truncates at 16 KiB / image placeholders; heartbeat pings every 20s, drops after 65s without inbound traffic, reconnects with backoff. Subscription push is event-driven (Changed / TurnSettled mark dirty + tick coalescing, 200ms throttle while streaming, 5s fallback) with no full polling. Switch: environment variable `PI_FLASH_REMOTE=1` (off by default, zero overhead when disabled); `PI_FLASH_REMOTE_RELAY` can override the relay address temporarily. Design in `docs/模块设计/101-远程APP.md`. (dbe82d2a, 596f883e)
## [0.11.1] - 2026-12-26

Highlights of this update:
Runaway brake on tool-argument streams (blank-line loops are cut off + auto-retry) + pi 1.12.0 kernel upgrade (bash timeout fix) + runaway notices follow the UI language + ext-ui diagnostic log rotation + type icons on run-log rows

0. New runaway brake on tool-argument streams: when a model degenerates into repeating whitespace while writing tool arguments (1 MB / 25 minutes that left PF unresponsive, as recorded), it is now cut off at 1 KB and the model is told to redo the step — previously nothing in the whole chain could stop it;
1. pi 1.11.0 → 1.12.0: RPC wire layer is byte-for-byte identical, zero changes; bash tool timeout accounting fixed (startup time now counts toward the deadline, so `sleep 0.2` under a slow start no longer fails with "exited with code 3 after 0 seconds"); semver security upgrade fixing a ReDoS;
2. Runaway notices / retry messages follow the UI language (Simplified Chinese / Traditional Chinese / English) — previously they were still Chinese under the English UI;
3. ext-ui diagnostic log rotation: 1 MiB cap per file, at most 2 files, so oversized legacy logs no longer grow without bound;
4. Run-log rows gain a type icon before the task name (Agent=bot / Script=file-code), shared by the task page's log area and the system messages panel.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Runaway brake on tool-argument streams: a model writing tool arguments can degenerate into "whitespace repetition" (`\n\n\n…`, `    \n    \n…`) and run for tens of minutes until it drags the host down — recorded twice (glm-5.3-flash): bash arguments of 780 KB / 350 seconds stopped by hand, and edit arguments of 1 MB / 25 minutes that left PF unresponsive; and nothing in the chain could stop it (the model-side output cap never triggered, antiloop only guards "calling the same tool repeatedly" at turn boundaries, and PF's watchdog only detects silence, not floods). The new bundled extension `pf-runaway-guard` watches the argument stream delta by delta inside the pi process (it brakes whether or not the UI is frozen): once the accumulated size reaches ≥ 1 KB and the last 1,024 characters are ≥ 98% whitespace (or the accumulated size reaches the ≥ 1 MB hard cap), it aborts → automatically tells the model to redo the step (up to 2 retries; more than 2 consecutive runaways just stops and notifies you); a manual Esc is left alone; pi skips the aborted message entirely when sending requests, so the model never sees the junk and no context cleanup is needed. The rule looks only at objective byte counts: 1 KB of whitespace is over a thousand blank lines, which does not occur in normal arguments, and real Markdown / code stays far below 98% whitespace, so nothing legitimate is hit. The dev flag is on by default; roll back with `PI_FLASH_RUNAWAY_GUARD=0`. (11adad3e, 2737196b)

### Bug fixes
- Runaway notices / retry messages follow the UI language: PF had never passed the UI language to the pi process, so under the English UI the runaway-brake notice and the retry message to the model were still Chinese — PF now injects `PI_FLASH_LANG` (zh-CN / zh-TW / en, same source for both the solo and pooled spawn paths) when starting pi, and the extension's strings are extracted into a full three-language table in `messages.ts` (unknown language values fall back to zh-CN); takes effect for newly started processes after a language switch (same semantics as module toggles). (f7890b5d, 29f256cc)

### Improvements
- Kernel upgrade pi 1.11.0 → 1.12.0: bash tool timeout accounting fixed (upstream #11613: the clock now starts when `spawn()` returns, so startup setup time counts toward the deadline and `sleep 0.2` under a slow start no longer fails with "exited with code 3 after 0 seconds"); semver 7.8.5 → 7.8.6 fixes a ReDoS (GHSA-rfgr-cjwv-66j6, security upgrade); the model catalog adds Copilot's claude-opus-5.6 / claude-sonnet-5.6; the RPC wire layer is byte-for-byte identical to 1.11.0 (zero changes), with pi-link's 375 unit tests + 3 integration tests green and the full live probe set green. (87502c8c)
- ext-ui diagnostic log rotation: `<PF data dir>/logs/ext-ui.log` was append-only and never rotated (76 MB / 42 MB single files on record) — now capped at 1 MiB per file with at most 2 files (`ext-ui.log` + `ext-ui.log.1`), rotating when full for a disk footprint of ≈ 2 MiB; oversized legacy files are dropped on rotation rather than carried into `.1`. (ff3bf7a1)
- Type icon before the task name on run-log rows: the run-log row shared by the task page's log area and the system messages panel gains a type icon before the task name (Agent=bot / Script=file-code), with the same mapping and size as the task list rows. (d2d0cdcd)
## [0.11.0] - 2026-12-25

Highlights of this update:
Launch at startup + Markdown preview is now selectable and copyable + mermaid rendering aligned with Zed (merman layout / natural size, no squashing / colored nodes / zoom) + copy button on chat code blocks + model switching no longer rebinds and kills background tasks

0. New "Launch at startup" in Settings→Other: start Pi-Flash automatically on Windows sign-in, off by default (writes the current user's registry Run value, no admin needed);
1. Markdown preview text selection: paragraphs, headings, lists, quotes, tables and rich paragraphs with inline code are all drag-selectable across blocks in both directions, with Ctrl+C or right-click "Copy" joining text in document order — previously nothing in the rendered preview could be selected or copied;
2. mermaid rendering aligned with Zed: the renderer is swapped for merman (Zed's own), so multi-subgraph diagrams no longer overlap subgraphs or spill nodes out of their frames; large diagrams display at natural size instead of being squashed, with two-way scrolling inside the diagram; nodes rotate through six accent colors and follow the theme palette; Ctrl+wheel zoom;
3. mermaid no longer blocks the UI + source toggle: layout and rasterization moved to a background thread, so opening a large diagram no longer freezes the UI (placeholder "Rendering…"); the block header gains a Preview | Code toggle plus a copy-source button;
4. Chat code blocks gain a top-right copy button with the background aligned to Markdown Preview; the "changed files" chips are no longer wrapped in a code-block frame (its copy button would copy code, not file names) and are now led out by a divider line;
5. Model switching no longer rebinds and kills background tasks: switching to a model missing from the long-lived process catalog now switches in place without restarting the session process — previously this stopped all running background tasks (compiles etc.) with no completion notification, leaving the agent waiting forever for the result;
6. Fixed the FN bar's project name / session-directory button following the wrong project (with a session running, opening another project changed both to the new project's name).

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Settings→Other "Launch at startup": start Pi-Flash automatically on Windows sign-in, off by default — writes the current user's registry Run value (HKCU, no admin needed), off = delete the value; if the registry operation fails the preference is not saved (the switch springs back and stays truthful); the value records the exe path at write time, so toggle it again after moving or reinstalling and it self-heals. (f6152d4b)
- Markdown preview text selection & copy: the editor's Markdown Preview previously could not be selected or copied at all once rendered (chat messages could); three rounds complete it — ① plain-text blocks (paragraphs / headings / list text / quotes) switch to the same selectable TextView chat uses, reusing its selection chain (Ctrl+C fallback, link clicks); ② selection scope spans blocks: selectable blocks in the same scope share one window-coordinate selection, so dragging upward from the last list item reaches the first, and table cells are selectable; after a selection, right-click opens a "Copy" menu and clicking outside the selection clears it, while right-click with no selection opens no empty menu; ③ formula columns in tables (cells like `$0/$0` parsed as inline math) and rich paragraphs containing inline code become selectable — rich-text fragments and inline-code boxes join the same scope, and math serializes as plain text. Copy merges in document order: same-row items (table cells) join with spaces, rows break with newlines, rich-paragraph fragments concatenate directly, and leading/trailing spaces survive via encoding. (e0555356, c7316ae8, dee7742c)
- Top-right copy button on chat code blocks + background aligned with Markdown Preview: code blocks in chat messages previously had only syntax highlighting + a 1px border (pi-web style); vendor TextViewStyle gains a `code_block_chrome` hook, and the copy-button recipe is extracted into `markdown::code_copy_button`, shared with the Preview document code block (change one place, both update) — the icon goes from muted to body color on hover, and clicking only writes the clipboard (full code, trailing newline trimmed) without starting a selection (the button face shields TextView's selection listener, and the wheel still passes through to the message list), while the code body stays selectable; the background switches to `md_code_bg` (Obsidian --code-background), matching Preview in both light and dark themes. (c8407c83)

### Bug fixes
- Model switching no longer rebinds and kills background tasks: switching to a model missing from the long-lived pi process's catalog (e.g. one just added in Settings — the process's model catalog snapshot is fixed at spawn and never re-read) got `set_model` rejected, and PF's fallback was to rebind the session process; the rebind stopped all running background tasks (compiles etc.) by design with no completion notification, and after the new instance replayed, the agent waited forever for a result that would never arrive (13 minutes in the recorded session). Now the first choice after a rejection is switching in place: send the extension command `/pf-model-switch`, which re-reads the local catalog and calls setModel in the same process — no process restart, background tasks untouched, and it works while generating too (no transcript entry, no turn started; the new model applies from the next turn); only when the extension is missing / silent / errors does it fall back to the old path (rebind when idle / toast while running, with the specific reason: model not in catalog / no API key / extension did not respond). (19840d52)
- FN bar project name / session-directory button followed the wrong project: with a session running, opening another project (project switching keeps in-flight sessions) made both show the new project's name because they read the workspace-global directory; the session page belongs to the session, so both now follow the active session's own directory (the terminal's starting directory still follows the workspace, i.e. the project being browsed). (172b66f3)

### Improvements
- mermaid layout switched to Zed's merman + natural size + two-way diagram scrolling: the old renderer's subgraph layout was inadequate — subgraphs in large multi-subgraph diagrams overlapped, nodes spilled out of their frames and titles vanished, and oversized diagrams were squashed by a 600px height cap with no scrollbar in the preview. Switched to merman 0.8.0-alpha.5 (Zed's renderer; laying out the same large diagram drops 6.5s → 0.28s), with the four post-processing passes (strip foreignObject / element fixup / accent coloring / CSS injection) faithfully ported from Zed's postprocess; diagrams display at the SVG's natural size, with the diagram body capped at 720px tall and scrolling both ways beyond that (horizontal scrollbar always visible, vertical wheel scrolls inside the diagram); mermaid in chat messages goes through the same pipeline and gets the new behavior too. (312c322d, 91361c20)
- mermaid theme colors + colored nodes + Ctrl+wheel zoom: the editor theme's colors are mapped into the mermaid theme (background / lines / clusters / sequence slots; git/pie keep their multi-color presets) and re-render automatically on theme switch; nodes get accent classes in order of appearance and rotate through a six-color palette (matching Zed's accent look), while real colors written in the source's style/classDef are preserved; Ctrl+wheel zooms in 0.1 steps, lower bound fit-to-container-width, upper bound 200%, snapping to 100% within ±0.05, with a percentage chip at the top right that resets on click; while a zoom step re-rasterizes, the old bitmap stretches to the new size as a stand-in so there is no blank flash. (312c322d, 156b03c0, 91361c20)
- mermaid background rendering + Preview/Code toggle: layout + SVG parsing + rasterization all move to a background thread, and the output builds a RenderImage directly for zero-decode drawing, leaving the UI thread only cache lookups and the "Rendering…" placeholder — opening a large diagram no longer freezes the UI for 5–6 seconds (typing/scrolling stay responsive); the block header gains a [Preview | Code] toggle, with a copy-source button at the top right in both the source and diagram states; during streaming only the source shows, and a failed render falls back to the source view. (156b03c0)
- "Changed files" chips no longer wrapped in a code-block frame: code blocks now carry a copy button, so framing the chips would make it copy code rather than file names — they are now led out by a markdown divider line (same style as hr), with the chips' own file icons. (e0555356)
## [0.10.7] - 2026-12-22

Highlights of this update:
Every theme now carries Zed-official syntax colors (markdown structure slots completed) + pi 1.11.0 core upgrade (@ file paths read as-is + PowerShell speedup) + ghost-provider cleanup in Settings→Models

0. Theme = UI colors + syntax palette (aligned with Zed): every theme now ships officially sourced code syntax colors, with the markdown structure slots (title/bold/italic/list markers) completed — editor md views and chat code blocks get a full highlight refresh; One Dark/One Light return to Atom's original values;
1. pi 1.10.0 → 1.11.0: file tools use paths as-is (real paths like @types/ are readable; PF strips the @ reference before sending instead), session rebinding no longer loses OAuth logins, and powershell/bash no longer hunt for the shell with where.exe on every command (456→331ms);
2. Settings→Models lists chat models only (image/classifier models no longer mixed in), and ghost providers are cleaned up after plugin uninstall — "Remove" finally takes effect;
3. Editor line numbers are right-aligned by glyph width (zed-style), with the digit floor aligned to zed's 4.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Editor markdown structure colors aligned with Zed: the syntax palette grew from 11 to 15 slots, adding four md structure slots (title/strong/italic/marker) — md headings were previously mis-mapped to the function slot and always drawn blue; title/bold/italic/list markers now all take official palette values (## marks land in punctuation.special; the syntect theme gains markup.heading/bold/italic/list/quote so md source highlighting shares the same source); dark Monokai/Noctis/Nord get their md structure slots filled in each theme's own color system, and Noctis titles/list markers switch to its identity bright-cyan to stop colliding with One Dark; a new test invariant requires every theme's md structure slots to differ from the body color. (d509eecf, 8919df3c, c7783dd3, 49162211)
- Dedicated syntax palettes for the in-house light themes: mist-blue (pine-green as the keynote + misty blue-cyan cool tones + amber warmth), autumn-leaves (manuscript-annotation style: ink brown + proofreader red + autumn-leaf green/ochre/pen indigo), rose (rose red-violet keynote + wisteria/honey brown/blue gray) drop the One Light fallback, following the "theme identity color as keynote + its own auxiliary palette" recipe. (1230b65f)

### Bug fixes
- Provider leftovers after plugin uninstall — "Remove" was a no-op: uninstalling a plugin that carried a provider (e.g. llm7) left it in the Settings→Models sidebar, and clicking "Remove" (twice, with reopens) changed nothing — the root cause was three leftovers re-animating each other (pi persists extension-provider models into models-store.json without deleting vanished providers; the sidebar rule lists extension providers even without credentials; "Remove" only deleted the api_key) — the startup sweep now clears ghost providers' store entries after convergence to break the resurrection loop, and "Remove" on a credential-less provider clears all three places (in-memory catalog + cache, store entry, enabledModels). (7f83696e)
- Settings→Models lists chat models only: pi 1.11.0 models.json entries can be tagged type=image/classifier (image/classifier models are codemode-only), and mixing them into the panel made "set default" / connectivity tests fail for sure — the listing layer now admits chat models only; the classifier models' real foothold in models-store.json and the stale catalog-cache residue route are both sealed. (fd39e4cf, 58bcf42b)
- @ file references stripped before sending: since pi 1.11.0 the file tools (read/edit/ls) use paths as-is, so a model parroting read("@x") would ENOENT and waste a round — PF completion still inserts @path (menu/quote-drilling untouched); the strip now happens at the send gate: only paths that actually exist on disk get stripped (@scope/pkg and @someone pass through as-is), quoted forms keep their quotes; all three composer gates (send / follow-up / interrupt-with-message) share the same behavior. (133536f9)

### Improvements
- Core upgrade pi 1.10.0 → 1.11.0: file tools use paths as-is (@types/ and full-width-space filenames are readable); session rebinding no longer drops OAuth logins (pi #11692); on Windows powershell/bash no longer run where.exe to find the shell on every command (pwsh startup 456→331ms); zero wire-layer changes, pi-link's 364 unit + 3 integration tests all green. (d5f97cf5)
- Every UI theme now carries official code syntax colors (Theme = UI colors + syntax palette, aligned with Zed): the 7 themes with official sources take their token colors from each official palette (one-dark/one-light/latte/nord/night-owl/noctis/monokai-pro); One Dark/One Light return to Atom's original values (Zed's one.json is an officially retuned variant whose look diverges from the familiar Atom/VS Code One family); chat code blocks / editor / md preview and the syntect source highlighting share the same source and values and switch together with the theme (the highlight cache key covers the full syntax palette, so switching themes auto-invalidates and prevents color bleed). (d509eecf, e528e065)
- Editor line numbers right-aligned: line numbers are positioned by shaped glyph width (zed-style, font-independent), dropping the format!("{:>5}") space padding that made numbers drift raggedly left under proportional fonts; the digit floor drops 5→4 and the wide-file tier matches zed. (eb5105b8)
## [0.10.6] - 2026-12-21

Highlights of this update:
Working-detail folding new algorithm enabled by default + process-speech display rules + "changed files" chips now cover bash-written files + a batch of session-nav-panel fixes

0. Working-detail folding new algorithm (032-1) enabled by default: the fold group only collects thinking / tool calls / images, with long process speeches surfaced after the group — short answers automatically carry the longest process speech, and in long answers a single huge (>200 chars) speech still gets shown;
1. "Changed files" chips now cover bash-written files: literal write targets from redirects/tee/cp/mv/touch/sed -i plus open(path,'w') inside python heredocs / python -c (18% of bash-written files); the changed-files card restyled as a code block;
2. A batch of session-nav-panel (033) fixes: click-session crash regression (0xC0000409), nav bar blocked by tail-window pre-render while opening, panel not aligned to the selected segment on open, hover preview of tick segments, turn-number wrapping past 99 turns;
3. Markdown tables get a horizontal scrollbar (both the chat-message TextView and the self-built renderer): over-wide columns no longer squeeze or break cells, with an always-visible thin scrollbar on overflow;
4. Two instances opening the same session no longer leave ghost background tasks (095-2 decision #33); anti-sleep fixed for Modern Standby silent drops (15s heartbeat re-request);
5. Context-menu "open in browser" and update checks no longer flash a black terminal window.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- "Changed files" chips now cover bash-written files: agents love archiving via bash, and pi only recognized write/edit path params, so such changes were always missing from the turn-end chips — bash commands are now parsed for literal write targets (> redirects / tee / cp mv / touch / sed -i etc., tokenization respects quotes and Windows path backslashes; expansion marks like $ * ? are never accepted, and cp/mv targets are rejected when the source is uncertain); open(path,'w') inside python heredocs / python -c is recognized too; the changed-files card is restyled as a code block (bordered rounded frame + background, same visual language as chat ```code```), with the header bar removed per final review (chips carry file icons already). (74706a61, 52dc2136, fb9789f7, 17fccf77)
- Working-detail folding new algorithm enabled by default (032-1): the fold group only collects thinking / tool calls / images; a "long speech" surfaced section is added after the fold group — when the final answer is under 100 chars (a short conclusion), the longest process speech (>100 chars) is shown, and in long answers a single huge speech (>200 chars) still gets shown while the rest are left out (the truly useful instructions often live in process speeches, no more digging through fold groups); a 30-char threshold filters out process muttering (hidden entirely). To roll back to the pi-web-parity full folding: `PI_FLASH_UNFOLD_SPEECH=0`. (08143ecf, e79e3107, ca1376f3, 8a9efbd7, babe0557, 472b3631, 85384354)

### Bug fixes
- Click-session 0xC0000409 crash regression (033): during the open window a 0-segment session still entered the tick track via summary.turns, and tick_of_turn's unsigned underflow on 0 panicked through the GPUI window callback to abort — the turn↔segment mapping is now TickMap::new(n) -> Option (a 0-turn map cannot be constructed), all guards consult it, making the arithmetic unreachable at compile time. (ba4c300e)
- Nav bar blocked by tail-window pre-render while opening (033): open_session installs the last 256KB tail window and sets messages_loaded; the old guard treated the tail as authoritative and returned, so the full load waited on get_messages (1–19s measured) and the nav bar drew one whole segment from the tail's 1 turn — the prefill guard now checks rpc_projected, a non-empty tail still prefills in the background and swaps in the full table, and the nav bar segments without waiting for RPC. (d94c4b64)
- Two instances opening the same session left ghost background tasks (pf-taskrunner, 095-2 decision #33): running lines now record owner = this pi process identity (pid:bootMs, with a monotonic-clock reverse check to defeat pid reuse); on replay, a running line with a foreign owner is judged lost directly and a settled closing line is appended — previously instance B restored a task spawned by A, exit only reached A, B's copy stayed running forever, and the turn-start snapshot listed a dead task to the model. (74807215)
- Nav panel aligns to the selected segment on open (033): the flyout summary list is an independent scroll area that always opened at its last position — entering from segment 10 of a hundred-turn session showed item 1; now the open edge scroll_to's the first turn of the selected segment with top alignment, and clicking a segment means viewing that segment. (c3a7e5ec)
- Nav panel turn-number column width auto-fits (033): the 25px fixed width dated from the two-digit era; past 99 turns three-digit numbers wrapped mid-digits — width now derives from the largest number's digit count × monospace digit width, floored at 25px. (6f820400)
- Anti-sleep silently failed under Modern Standby (002): the OS drops an already-held ES_CONTINUOUS request after sleep/power transitions (battery mode force-clears it 5 minutes after the sleep timer expires), so a single call can't hold — a resident thread now re-requests every 15s, switching only on intent flips and clearing leftovers on off. (39ffa81f)
- Context-menu "open in browser" and update checks flashed a black console window: a GUI host bare-spawning a console program (cmd) always flashes one — shell_open / updater's `cmd start` forwarding now sets CREATE_NO_WINDOW for silent runs (same as git.rs::git_cmd). (890b47b0)

### Improvements
- Markdown tables get a horizontal scrollbar (fixed in both the chat-message TextView and the self-built renderer): gpui's overflow_x_scroll only clips without drawing a bar, and the scroll extent can't even be measured (rows only span the frame width, so cell overflow is "clipped", not "scrollable") — rows now rise to the Σ-column floor so the frame measures the content width, overflow is consumed by horizontal scrolling, and cells never squeeze or break (same as pi-web's overflow-x: auto); a thin always-visible Scrollbar appears on overflow (thumb length = visible fraction, showing at a glance how many columns remain), with shift+wheel / trackpad horizontal scrolling. (faac4dc6)
- Nav tick-segment hover preview (033): hovering a segment shows that segment in the panel (list top-aligned to its first turn), without solidifying until clicked; moving the mouse from the segment into the panel no longer snaps back; closing the panel voids the preview and leaves the selected block untouched; segments use three color tiers (weak resident / mid preview / solid selected). (19a5a1a4)
- Bash write-file inference accuracy polish: heredoc (<< / <<-) bodies skip wholesale to the delimiter line (markdown blockquote > no longer misread as a redirect; the opening line's own redirects still scan); targets must have a real extension (/dev/null, NUL, bare names, directories are all rejected); cd inside the command is tracked — writing a relative path after cd-ing into a subdirectory now resolves against the post-cd directory (with ./.. clean normalization). (44eb2e50, 39a04bee, 05d44d29)
## [0.10.5] - 2026-12-20

Highlights of this update:
Background-task receipts now carry the last 50 lines of output + polling idle loops stopped on first strike + crash fix for backspacing full-width brackets + rate-limit error cards collapsed

0. Background-task (095-2) idle-loop governance round 7: settlement / timeout-extension wake-up receipts now include the script's last 50 lines of output directly — the model no longer peeks with its own sleep+tail; polling and reading output files of a running task are blocked on the first strike;
1. Editor crash fix: backspacing a full-width bracket crashed the process (bad byte ranges not clamped to char boundaries) — all edit / selection / IME entry points are sanitized uniformly, and dirty cursors self-heal on the first edit;
2. Rate limiting no longer paints the screen red: the 4 intermediate failures of one auto-retry round collapse into 1 card, and transient terminal errors (429/5xx/overload/upstream stream cut) are downgraded to yellow; 402/401 and other non-retryable errors stay red;
3. The voice-input mic button is temporarily offline: Win+H quality fell short of expectations; it will return once a third-party pipeline is settled (code retained);
4. Dependency security upgrades: zip 2.4.2→9.10.0, rustls 0.23.49, and npm-side cross-spawn/minimatch/ws updates.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Background-task settlement/extension receipts carry the last 50 lines of output (095-2 decision #26): settlement receipts include "Last 50 lines of output:", timeout-extension wake-ups include "Last 50 lines of output so far:" — the model instinctively wants to see the output tail while waiting and is no longer told to read / sleep+tail; the Output path and the fallback sentence when no tail exists are retained. (8b73691c)

### Bug fixes
- Backspacing a full-width bracket crashed the editor process (crash-1797691024): push_history fed raw byte ranges to ropey slicing (which only accepts char-boundary indices), while bad offsets (utf16 round-trips / mid-IME composition / dirty cursors carried along) can land inside multi-byte characters — backspacing a full-width bracket panicked and the bad offset kept propagating via the raw range cursor write-back. A new InputState::clip_range_to_boundaries (same semantics as the internal replace clipping) sanitizes edit entry points and all public selection / IME caret entry points, so dirty offsets no longer reach ropey slices or tree-sitter InputEdit. (2739fb00)
- Rate-limit round's 4 error cards collapsed into 1 + transient errors downgraded to yellow: pi already removes failed attempts from the model projection before retrying (context_edit null), but PF's two sides didn't apply the projection, so the trailing fallback painted all 4 intermediate failures as red cards — pi-link now applies the projection with a two-pass tail-window/leaf-chain method, and app removes trailing failed attempts at AutoRetryStart; transient terminal errors (429/5xx/overload/upstream stream cut) are downgraded to yellow "rate limit or service fluctuation (auto-retry exhausted)", while 402/401 and other non-retryable errors stay red. (59a4d7fa)
- Empty-output background-task receipts now explicitly say no output, instead of appending a fallback sentence telling the model to read files. (bf93d086, 7473b990)

### Improvements
- Background-task polling idle-loop governance round 7 (095-2 decisions #25/#27/#28): receipts already carry the last 50 lines, so bash polling and read of a running task's output are blocked + terminated on the first strike (the per-run peek quota is gone); viewing a running task's output is now gated by a per-task 1-minute interval lock; the sent-to-background receipt drops the read-interim bait sentence and instead says the completion notice will carry the last 50 lines; the polling block notice now says "do real work or just wait". (6efde631, 18558031, e2276b12, f579f1ee, f7ed6cc7)
- Voice-input mic button temporarily offline (061): Win+H system voice typing quality fell short; the entry is hidden (VOICE_INPUT_UI=false) with code retained until a third-party pipeline lands. (c69e5b3c)
- Dependency security upgrades: zip crate 2.4.2→9.10.0 (market module adapted to the 9.x FileOptions signature), rustls 0.23.49, forced semver 7.8.6 / minimatch 11.0.10 via overrides; vulnerable npm deps cross-spawn / minimatch / ws updated. (eb6af6e9, 70e5f0ca, d8869579)
## [0.10.4] - 2026-12-19

Highlights of this update:
Markdown preview fully aligned with Obsidian + synthetic bold for fonts without a Bold face + double-Ctrl to switch edit/preview + voice-input mic button

0. Markdown preview (doc mode) rendering is now aligned with the Obsidian default theme: heading size ladder / line height / list indent / ordered & bullet markers / quote blocks / code block backgrounds — every value taken from Obsidian's official CSS; markdown documents now look the same as in Obsidian;
1. Synthetic bold (gpui/DirectWrite): fonts with only a Regular face, such as LXGW WenKai, used to silently render headings as thin text when bold was requested — bold is now synthesized the Chromium fake-bold way;
2. Double-Ctrl toggles the current file between edit and preview; the shortcuts page gains an "Editor" group; the md preview no longer enters source on click — use the eye button / double-Ctrl instead;
3. The input box gains a mic button: clicking triggers Windows system voice typing (Win+H), with transcribed text going straight into the input box; the entry hides automatically when the system doesn't qualify;
4. Delete-confirmation popups anchor to the mouse cursor with the cancel button right under it — an instinctive second click always lands on cancel;
5. Settings → Other gains a "prevent sleep" switch: the system is kept awake while tasks run.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Double-Ctrl switches edit/preview: double-tapping Ctrl toggles the current file between edit and preview states; Settings → Shortcuts gains an "Editor" group (switch edit/preview window = double Ctrl); the md preview no longer enters source on click — use the eye button / double Ctrl. (f5812b28, 945629ec, 98d012ea, 2bc841e2)
- Voice-input mic button (061): a mic button appears left of the send button in the input panel; clicking triggers system voice typing (Win+H) and the transcription lands in the input box as usual; a five-signal check (OS version / speech components / mic permission / online recognition toggle / language support) hides the entry when unmet — hiding ≠ blocking, a manual Win+H still works. (7f3fdb37, 86afbe24, 6629be39, 704a2668, c777d540, 2b6ffbd4)
- Prevent-sleep switch (002): a new switch under Settings → Other; when on, the system stays awake while tasks run (SetThreadExecutionState) and recovers automatically when they finish. (8bbdc90b)

### Bug fixes
- Bold headings silently failing for fonts without a Bold face: CJK fonts like LXGW WenKai usually ship Regular only, and DirectWrite's within-family nearest match silently rendered 600/700 weight requests as Regular; when the requested weight is ≥600 and the matched face is lighter, SIMULATIONS_BOLD synthetic bold is now applied (aligned with Chromium fake bold) so heading bold actually takes effect. (5daf3caf, ec7f6d00, be0dd934)
- Ctrl+← no longer loses the highlight when switching back to a session tab (activation slot cleared); Ctrl+←/→ switches tabs globally again inside the editor. (592aea1f)
- Background-task read blind spot: reading a running task's .out output via read no longer bypasses the idle-loop gate (previously only bash polling was blocked); a hit means block + terminate, and the same path is allowed again once the task settles. (bcd95b32)
- md streaming intermediate state: an h2/list right after a quote line without a blank line was swallowed into the quote block (pulldown LAZY continuation deviation); a line break is now inserted, aligned with Chromium. (87015215)
- Light themes rendered md preview code/quote backgrounds as 96% pure black blocks: mix_rgb weight semantics used backwards — the first parameter's weight was passed inverted. (b3f6c86f)

### Improvements
- md preview (doc mode) rendering aligned with the Obsidian default theme: heading ladder h1–h6 matches the official 1.802→1.0em scale (the old h1 was so large it wrapped single characters), line height 1.5, list indent 2.25em per level, ordered/bullet markers centered in their dedicated column, quote blocks with a light background + 3px accent bar, code block background aligned with the AnuPpuccin crust tone, heading bottom spacing calibrated against real measurements; preview column width is now fixed (40px padding each side) instead of following the session content-width slider; code blocks gain a copy button in the top-right corner (hover tinted), and copying no longer exits the preview as a side effect. Values come from real measurements of Obsidian's official CSS and the AnuPpuccin theme, applied family-consistently across all themes. (1607da8e, b8901982, a2cb7a21, 035993f2, 9e2b6150, 244abf83, fc881ccd, ff122f1f, 86e97bdb, 52efe8dc, 940d246e, 90db8ba1, aff7602d, 3ff2f9ef, 9285da9f, b0a38cbe, a3a9b7b3, 22288f91)
- Delete-confirmation popups anchor to the mouse: they pop up at the cursor with the cancel button centered on it, clamped back inside the viewport at edges; Enter = cancel (safe keyboard default). (4ca23b0b, e60721a3)
- The open-project menu now sorts by most recently opened (previously alphabetical). (8e7305fa)
- The About page's GitHub Star call-to-action is now filled in for Traditional Chinese and English. (554cd6b1)
## [0.10.3] - 2026-12-17

Highlights of this update:
Skillhub skill market + CSV/TSV table view + streaming first-packet watchdog + unified default model

0. A new Skillhub page in the skill market: browse/search skill cards, click a card name to open its skillhub.cn detail page, safety badges aligned with the official site (green shield "safe"); before installing, pick a target (global by default / a specific project), and installed skills can be deleted right from the skill detail page (to the recycle bin);
1. CSV/TSV/PSV/SSV table view (026): CSV-class files get a one-click table preview in the editor, aligned with Zed's tabular_data_preview data layer;
2. Streaming first-packet watchdog: when the first packet is slow to arrive during model peak hours (~40s of zero events observed), the UI no longer waits blankly — a one-time Toast from 45s plus a yellow secondary line on the waiting row with a live seconds counter; a watchdog abort also leaves a mark at turn end (yellow box + unread dot on inactive sessions), no more "silent disconnects";
3. Unified default model (042-3): the star in the model panel now writes pi settings.json (defaultProvider/defaultModel) directly — PF and pi share one source of truth.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Skillhub skill market (090-5): a third pane in the extension market — a skill card feed with search; card names are always underlined and clickable, opening the skillhub.cn/skills/{slug} detail page; safety badges aligned with the official site — green shield icon + "safe" / "risky", with the green shield only for keen-verified risk-free cards; [Install] first opens a target picker (global selected by default + registered projects selectable + confirm bar), installing into .agents/skills; the "installed" scope now covers all registered projects (a selection is backfilled if installed in any project); the skill detail header gains a delete button (same styling, placed left of the toggle) — the confirm dialog names the skill directory, and deletion goes to the recycle bin; card info aligned with pi.dev — the "last updated" row and AI score are gone, download counts show full figures, and the top padding of the page is calibrated. (6b114f4d, a6bfc549, d67d79f5, c1ff9bc6, 757e44ac, 79a21793, aadc15db, 9f8a58ff, bdf8fc92, 4d81e47f)
- CSV/TSV/PSV/SSV table view (026): a table preview in the editor, aligned with Zed's tabular_data_preview data layer + gpui-component Table; CSV-class files switch to a table with one click. (88c949fb, 568e9f07)
- Streaming first-packet watchdog (095-1): with ~40s of zero events at model peak, the UI showed nothing; now a one-time Toast past 45s + a yellow secondary line on the waiting row (live seconds counter); prompt-only — no abort, no resend (aborting while queued loses your spot), dismissed on first packet / turn end. (98e9e063)
- Watchdog abort leaves a trace (095-1): a watchdog fire used to be a 3s toast only, gone after switching away and back — it read as a "silent disconnect"; now a yellow box marks the end of the turn (styled like the truncated box) and an inactive session lights an unread dot in the psp. (0b84d0ad)
- Unified default model (042-3): the model-panel star now writes pi settings.json (defaultProvider/defaultModel); the app-settings models section is retired — PF and pi share one default model. (c27c9d17)

### Bug fixes
- Input text_color override not taking effect: body run color now uses base_color. (52001c30)
- Provider missing from the model panel after installing/toggling an extension package: the extension provider directory is re-scanned on install/toggle, no restart needed. (84540a8a)
- Skill-market card name rendered blank: with text_ellipsis missing nowrap, GPUI computed the text width as 0. (9147d8f7)
- Skill-market pagination segment index out of bounds: 1+rows+1 never matched; the correct bound is 1+rows. (9ad6f376)

### Improvements
- Background-task idle-loop governance, round 6: receipts aligned with zcode, first idle strike now block + terminate, finishing_work system prompt restored; idle/polling block reasons now only state what is forbidden (no explanations). (aaeea694, 6eabda4f, fe35c82b)
- Extension version visibility: the new-session extension update card carries the current version on the left and the new version before ↑ on the right (npm/PF dual pipelines); git-source update cards get the current version; the extension detail title row shows the version. (884a65cf, 86ee7871, edb1362a)
- UI details: system-message / task-log file cards font size 11→9; topbar system-messages panel empty state centered; the new-session page no longer shows the context usage ring (an always-empty ring was pure placeholder); settings dialog left nav widened 160→190 (English "Config Files" was wrapping). (6832b993, 0b7fcb3f, f624fcdf, b5a13976)
- schedule_task tool description slimmed down (behavior unchanged), fewer tokens per turn. (1f40f708)
## [0.10.2] - 2026-12-15

Highlights of this update:
A new "Config files" page in Settings + bundled pi 1.10.0 + background-task settlement copy fix

0. A new "Config files" page in the settings panel: a two-section list of Pi / PF core config files — click a file chip to open it in an editor tab, or reveal it in Explorer in one click; config files finally have a single entry point;
1. Bundled pi 1.9.1 → 1.10.0 (zero wire changes), which along the way fixes the extension-visible model not refreshing immediately after switching models (a 1.9.1 leftover);
2. Background-task settlement copy fix: a model-initiated stop (a triage decision) is no longer lectured as "your timeout estimate was low";
3. System messages panel: today's messages are no longer dimmed (read ones get normal color too), and today's rows show hh:mm only.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- New "Config files" page in Settings (002-1): placed after MCP and before Misc. A two-section list — 01 Pi core config files (AGENTS.md / settings.json / models.json / auth.json) and 02 PF core config files (app-settings.json / custom-provider.json) — with files already editable via dedicated UI panels not listed again; click a file chip to open it directly in an editor tab or reveal it in Explorer; the description column follows in gray text; auth.json carries a lock badge (its plaintext is masked), pf-auth.json is retired and listed as .bak if such a leftover exists; the old "workspace data directory" item on the Misc page is removed in sync, its path display folded into this page. (22eccbbc, e50e5610, 5f8ecd67, 0bef92ec, 395aac81, 18a40bed, eea0f0bd, 45c12ff7)

### Bug fixes
- Background-task settlement copy lectured the wrong party on model-initiated stops (095-1): the model investigated, deliberately stopped, and switched to a better-bounded variant (a correct triage decision), yet the settlement said "your 2m timeout estimate was short, budget more next time" — treating "chose not to run to completion" as "the estimate was low"; the estimate note is now narrowed to natural endings (completed/failed), stopped/killed each keep their own copy, and no more misleading overlay. (77d12122)

### Improvements
- System messages panel (015): today's messages are no longer dimmed — read messages from today get the same normal color as unread (dimming is reserved for older days), and today's rows show hh:mm only, so a glance reads like "today's activity". (1cbfa23d)
- Bundled pi 1.9.1 → 1.10.0: zero wire changes (the rpc trio + jsonl.js + main.js are byte-identical, with no additions or removals in the event string set); the only user-visible upstream fix is the extension-visible model refreshing immediately after a model switch; the codemode pending namespace is the sole breaking change and PF references none of it. (f2603fad)
## [0.10.1] - 2026-12-13

Highlights of this update:
Eliminated meaningless agent idle churn + session favorites + faster image/GIF viewing + automatic background-task timeout extension

0. Meaningless sleep/echo behavior by the agent while running async tasks is gone
1. Session favorites (030-1): you can now right-click to favorite sessions you don't want deleted; the session-list switcher becomes a dropdown menu — three views (project groups / recent sessions / marked sessions), with pins first and favorites in favorite order inside the marked view;
2. Image/GIF viewer improvements: images centered, faster gif opening, small images centered and large images scaled to fit, a checkerboard placeholder during decoding, a metadata status bar, and a fix for the crash when opening a png after a gif;
3. Background tasks (095-1) self-healing: timeout is reworked from a hard cap into an estimate — on expiry it auto-extends and wakes once instead of "kill and redispatch, burning the work"; the running-tasks snapshot carries an elapsed `[152/600s]` clock; fixed the snapshot-injection idle loop and the `cd … && …` loophole past the noop/sleep guards.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Session favorites (030-1): a bookmark button in the session details card's action bar, a second list parallel to pinning — mark/unmark persists immediately; row badges light up with state (pin rightmost, favorites lined up leftward, capped at 5); favorite sessions join the auto-clean protection list and are skipped by purge/project deletion; a new idempotent SESSION_MARK automation op, and the sessions snapshot carries a marked field. (4712fba1)
- Session-list switcher becomes a dropdown (020): the top-right list switcher is now a three-state dropdown — project groups / recent sessions / marked sessions, with icons, a check on the current item, and ↑/↓/Enter keyboard navigation; the "Marked sessions" view shows favorite sessions only: pins first (same order as the recent-sessions pin area), followed by pure favorites in favorite order (most recent favorite first); sessions that are both pinned and marked are ordered as pinned. (62b6712f, 43640b1e)
- Image/GIF viewer aligned with Zed (023): ① faster opening — image data is claimed once when the tab opens and render frames no longer re-read/re-hash the file (the old implementation re-read and re-hashed on every gif frame, the main cause of slow opens); ② small images centered both ways, large images scaled to fit fully in the window; ③ the image container keeps a permanent checkerboard background — a checker placeholder screen is visible before decoding finishes and transparent pixels show the checkers through (same semantics as Zed; the vendored gpui gains the Checkerboard shader); ④ a new image metadata bar in the status bar (dimensions · size · color type · format); ⑤ fixed the crash when opening a png after viewing a gif (a static element id leaked the gif frame cursor into the png, panicking on an out-of-range index). (e4c9d7a7, 79139a3d, 4df7eda3, 36289cef)

### Bug fixes
- Background-task idle loop (095-1): the running-tasks snapshot was injected via the steer channel, so right after dispatching work to the background the model was yanked into an extra turn by this pure status message with nothing to do (measured: 10 echo calls in a row, self-locked for 42s); the snapshot now travels a non-waking channel — appended to the transcript at turn end while streaming, delivered immediately while idle — with task-completion notifications remaining the only waker; also fixed the noop/sleep guards not recognizing `cd … && …` prefixes (`cd x && echo .` previously slipped through both). (c0e0a4b1)
- Killed background tasks settled without a reason (095-1): a task killed by its timeout only reported "killed 120.0s", so the model didn't know what to change and redispatched with the same timeout, burning the work (measured: two kills, 240s wasted); the settlement now says it hit the self-set 2m cap and suggests rerunning with a larger timeout. (ed3e0ecb)

### Improvements
- Background-task timeout reworked into an "estimate" (095-1): an expired declared timeout no longer kills the task — it auto-extends to the hard cap and wakes the model once (with a "the estimate was just low" note); only the hard cap kills; the killed message gives criteria for "genuinely stuck" and a bounded-rerun recipe (don't lock away "slow" together with "dead"), and the settlement notice includes an estimate-vs-actual comparison so the model calibrates over time. (5893d723, 82135959)
- Elapsed clock in the running-tasks snapshot (095-1): rows now start with `[152/600s]` in one uniform unit of seconds (just `[152s]` when no timeout was declared), making "is it moving or dead" readable at a glance and plugging "couldn't see progress, so I dispatched the same script again". (9d1abb87, 3fa2c531, 5c61bf9d)
- Session details card polish: width 338→360px, wider left icon-group spacing (15px), and a new "copy session path" button — the full session file path goes to the clipboard without closing the card. (c9f5f4ae)
- Terminal line spacing 1.25 → 1.4 (user feedback: too cramped). (d7827b30)
## [0.10.0] - 2026-12-13

Highlights of this update:
Much faster session opening + System messages panel + in-place editing in global search results + bundled pi 1.9.1

1. Session opening is dramatically faster: history and navigation are rendered straight from disk the moment a session opens (no more "loading page gone while content/nav/footer stay blank"); startup prewarm and the first session open converge, package-source resolution is cached, and git: extension sources no longer refresh over the network on every open — on the dev machine a session is fully in place in about 2.5s (previously still not in place after 11.5s+, with individual session creates taking 6–42s on the same machine);
2. System messages: a new System messages tab in the status bar aggregates all scheduled-task logs (read line + unread dot), and files produced by agent tasks can now be opened straight from this panel; the system prompt panel gains a "System messages" tab showing the custom messages the agent actually sees right now;
3. Global search (083-B): each excerpt in the results is a real editor — edits land on disk after a 250ms debounce; match counts, click-to-file-tree sync and match highlighting now follow Zed item by item;
4. The background-task pipeline is straightened out: running-task injection switches to "change-driven + keep-latest", subagent rows rise and fall in step with bash tasks, and agent tasks settle only after all background subagents/async tasks finish instead of wrapping up early;
5. Bundled pi 1.9.0→1.9.1 + three hard fixes: background agents popping cards no longer steal editor/terminal focus, the editor no longer panics on multi-byte characters, and bash output no longer turns into GBK mojibake on Chinese Windows.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Faster session opening (048): ① disk-direct history on open — the moment a session opens, history is read from disk and the navigation bar rebuilt, with the RPC projection overwriting it wholesale on arrival, instead of waiting idle for session creation; ② single-flight prewarm + create coalescing — startup prewarm for the same manifest runs only once, and the first session open waits for the in-flight prewarm and reuses the warmed module graph (previously two cold loads ran in parallel, and an overwritten ack caused a 30.8s false timeout); ③ package-source resolution cache — npm:/git: packages and local extension sources are resolved once per configuration; standalone measurement: the second session create in the same process goes 1159ms → 135ms; ④ git: extension sources now mount from the local managed directory instead of cloning/fetching over the network on every create (the culprit behind a 21.7s session create on the dev machine). Dev-machine re-verification: a session is fully in place in about 2.5s (footer 1.9s, navigation 2.4s, usage 2.5s), versus still not in place after 11.5s+ before. (a9a5f572, 5be2bf21, c9be4a6c, 9a3208a7, 19ff58b7)
- In-place editing in global search results (083-B, aligned with Zed project_search): each excerpt in the results is a real editor — an edit inside an excerpt is diffed at excerpt level and turned into line-level patches, written to disk after a 250ms debounce (CRLF-aware + file cache sync), with line numbers of later excerpts in the same file shifted automatically; dirty/conflicting files are skipped with a notice. Click the body to focus the excerpt editor, click the file header to open the file, Alt+Enter to jump to the active match. (547385dc, 8064c9a9)
- Global search aligned with Zed (083): counts/ordinals are per match occurrence (previously per line); clicking anywhere in an excerpt locates the active match; stepping and clicking sync the file tree (expand ancestors + select + scroll); match highlighting is now painted. (1b0782e1)
- System messages panel (015): a new System messages tab to the right of "Projects" in the status bar aggregates the run logs of all scheduled tasks, newest first (open-session/output-file chips behave as on the task page); closing the panel marks the read line — newer messages light the tab dot while older read messages are dimmed, and the read position survives restarts. (7cdddd64, 4456550d, aab6b39f)
- "System messages" tab in the system prompt panel (095-2): a second page alongside "System prompt" showing the custom messages the agent actually sees right now — four types (plan mode / running tasks / task completion / preset context), keeping only the latest of each type; event-type messages (compaction, branch summaries, etc.) stay out of the panel. (acaf768d, 103b141e, abe41ca8, 05ae47e4)
- Running-task injection switches to "change-driven + keep-latest" (095-2): the latest `<running_tasks>` snapshot is pushed when tasks are dispatched or settle, with the turn-start evaluation kept only as a fallback; the context keeps exactly one latest snapshot and history never accumulates; when the running set empties, no empty shell is injected to the model any more (the panel withdraws the old snapshot in sync). (ac6eb61b, a3506a81, 103b141e)
- Output row in scheduled-task run records (046): after an agent-type task settles, the files written during the run are extracted from the session transcript and shown as output-file chips below the log row; click a file name to open it in an editor tab. (16b2c16a)

### Bug fixes
- Agent tasks settling too early (046): a task was settled on its "first turn end" while background subagents/async tasks were still running — the output-file list went missing and the result dot/duration were finalized prematurely (measured: settled 11s after dispatching 3 background subagents, while the archive file was only written 10 minutes later); a task now settles once all background work is done, stopping settles it immediately, sessions whose process exited or whose wake-up was lost are closed out by the scheduler as a fallback, and unsettled task sessions are no longer retired when idle. (b880df6b)
- Stale entry in the system messages panel after a subagent task ended (095-2): the task was over and the subagent list cleared, yet the panel still showed the last running-tasks snapshot — the clear signal was hooked only to bash tasks; subagent rows now rise and fall over the extension bus in step with bash tasks, with turn-start and boot reconciliation as fallbacks, so existing sessions self-heal on open. (cc9f806b)
- Error messages after the final answer were invisible: when the provider errored (e.g. a 402 out of balance), the session looked like it had silently ended with the UI stuck on the last text answer; trailing messages are now rendered after the turn ends, so provider-error red boxes and truncation yellow boxes after the answer are visible. (fb2635ea)
- System messages read line: quitting the app while on the system messages panel re-counted the messages read during the session as unread on the next start, with the red dot reappearing on every launch; the read line is now refreshed on exit. (0c55866a)
- Background agents stealing focus with popped cards: when a background session pops an ask card/extension dialog/plan approval, typing in the editor or terminal no longer loses focus (previously the cursor vanished and typing stopped working). (f3e13d54)
- Editor panic on multi-byte characters while rendering: the wrap map's gap-segment line summary/new extent now follow zed's tab-domain semantics, closing 4 historical crashes of the same family along the way. (e438c8d3)
- GBK mojibake in bash output on Chinese Windows (095-1): output is converted to UTF-8 line by line before landing on disk (valid UTF-8 passes through zero-copy, binary is left as is, the rest falls back to a locale-inferred gbk/big5/shift_jis/euc-kr), without holding back streaming echo on half lines. (f61f1c49)
- Session opening spinner and usage arriving 10s+ late (048): npm: extensions from the session ledger now mount from the local managed directory — installed ones no longer query the registry for updates on every reload (measured 8.1s → 0.9s with 6 packages), while uninstalled ones still fall back to the old path; this also fixes the double mount against the custom profile (9 conflicting tools). (265acfe1)
- Cross-project new sessions missing from "Recently updated": the list refresh now scans the triggering session's own project — after attention moves to another project, the new session still shows up promptly under its own project group. (c648e37c)
- Plan-mode reminders blinded (031): the context hook used to filter unconditionally and dropped the current turn's plan reminder too (the reminder never reached the model); now keep-latest — old ones are filtered, the new one is not. (19a5cc0b)
- Plan-off visible in the same turn: the moment /plan off runs or a plan is approved, "Plan mode is off now." is injected immediately instead of waiting for the next turn. (103b141e)
- Manually deleting the main session now goes through the Recycle Bin (052): the main session file (including inline screenshot attachments) is no longer deleted outright — it is sent to the Recycle Bin together with cascaded child sessions/script task artifacts; if the main session fails to delete, children/artifacts are left untouched. (6ad95243)
- Dead-shortcut self-heal (081): after the npm install root moves as a whole (e.g. the Node install directory is renamed), taskbar pins and the Start Menu entry pointing at a defunct `pi-flash.exe` are rewritten in place to the stable entry on startup — no re-pinning needed; shortcuts whose target is still alive are never touched. (0e54af6d)

### Improvements
- Agent-task rows in the system messages panel and the task log now show live status marks (queued request/spinner/background tasks/subagents) sharing the same status chain as the session list; script-task rows keep the result dot. (daa1ff52, 56bc846c)
- The session right-click details card gains "ID / path" rows, so a session can be matched directly by the ID found in logs or file names. (c178f18c, cda49b91)
- Timestamps in the task log and system messages are now precise to the minute. (5978de87)
- Fonts unified across the new-session page and the input panel: the welcome text is pinned to the document font slot and colored with the theme accent, the project-name bar/extension-update card/toolbar are pinned to the panel font slot, and the toolbar font size is panel font size − 1. (d8572a67, 79415b07, 8aa12348, 5c4e5505, e6368772, 53e753a9)
- Phased timing for session opening + a slow-IO watchdog (prints the stack when fetch/dns/connect exceed 5s) + loading-page decision traces, so slow opens and blanks can be located straight from the logs. (a9a5f572, 962ddfdd, 575ac17a, f1ccfca1)
- Bundled pi 1.9.0 → 1.9.1: zero wire-layer changes; a new model section in the system prompt (recomputed from the current model before every request); two MCP stdio shutdown fixes (orphan process trees started via `cmd /c`/npx wrappers on Windows no longer linger; a shutdown wait timeout no longer hangs forever). (041ce247)
- Left function panel (015/082): the session list "Maximize" button becomes a max↔min two-state toggle (Alt+1 has the same semantics); the file tree's maximize button and the Alt+2 shortcut are removed, with the remaining buttons shifted right; the panel starts at 450px wide with a 400px minimum. (d4710d1d, ffdde756, d1aea879, 4077b369, e1db488b)
- bash_bg_task temporarily keeps only stop (095-1, experiment): the list action is suspended to stop agents from polling and burning tokens — running tasks arrive as `<running_tasks>` messages, and task exits are notified automatically. (17fcf4b1)
- `<running_tasks>` rows drop the start-time column: the time lives only in the ledger, rows are shorter. (b77ea6ce)
## [0.9.6] - 2026-12-11

Highlights of this update:
Subagent tools merged into one + running tasks injected into the system prompt + bundled pi 1.9.0

1. Subagent tools merged into one: a single subagent tool carries spawn/resume/list/send_message/interrupt, two-layer identity (resumes stay on the original row, monotonic in-session numbering), plus a batch of "ghost running" and wrong-row fixes in the ledger/panel;
2. Running tasks injected into the system prompt: a `<running_tasks>` environment section projects live background tasks, so the agent knows what's running without checking the ledger; the two background-task tools merge into one bash_bg_task (list/stop), and taskId switches to a human-readable local-timestamp short format with zero mental conversion;
3. Startup extension-directory sweep: global plugin Providers exist from startup (ghost Provider root fix), and the sweep disables extension auto-discovery to fix the pi fatal from multi-package load conflicts;
4. Bundled pi 1.8.0→1.9.0: zero wire changes, Google AI Ultra provider added to the catalog, MCP orphan child-process cleanup + OAuth callback fix;
5. Git change-tree interaction rework (directories auto-expand, clicking a directory toggles collapse) + two table-rendering overflow/swallowed-row fixes.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Subagent tools merged into one (044-3): spawn/resume/list/send_message/interrupt converge into a single subagent tool dispatched by action, with the tool description self-documenting all five actions; the first attempt was reverted for complexity and re-landed. (d8ded85f, b716ea74, 6b6c2cfd)
- Two-layer subagent identity (044-3): resumes stay on the original row + monotonic in-session numbering — a resumed subagent no longer starts a new row; list is capped at 20 entries to keep the ledger from exploding; resume works without a message for pure continuation. (100f4612)
- Running tasks injected into the system prompt (095-2): a `<running_tasks>` environment section projects live background tasks (taskId/content/elapsed), so the agent knows what's running without querying the ledger; short-lived tasks (lifetime not crossing a turn start) stay out of the snapshot — their receipt + settlement messages cover them. (5a505295, 89b77b0c, 79ccdcea)
- Background-task tools merged into one (095-1): a single bash_bg_task tool with action=list/stop retires query_async_bash_task/stop_task; the tool-definition panel grouping is fixed (query_async_bash_task was misfiled under Pi-Ext). (d90ffa3a)
- Short taskId format (095-1): task-<rand6>-<seconds-timestamp>, with the timestamp segment switched to local yymmddhhmmss — model/humans read the start time straight off the id (epoch seconds have mental-arithmetic error rate + timezone blindness), and lexicographic order still equals time order. (459982da, 51b9bef5)

### Bug fixes
- Startup ghost global plugin Providers root fix (010): Providers now exist from startup, retiring the backwards "register first, then purge_ghosts" sequence; a new startup extension-directory sweep preloads extensions, and the sweep adds -ne to disable extension auto-discovery, fixing the pi fatal from 6-package load conflicts (root cause of real-machine FAILED), deadline 15s→25s (measured ~14s for 6 packages); the sweep leaves three-state traces (start/FAILED/reply/write_cache) throughout for real-machine troubleshooting. (bb093e42, 21793323, b202896d)
- Background-task timeout semantics (095-1): changed to default 600s / absolute cap 7200s, honoring the declared value when present — short task declarations were previously swallowed by the large default. (b50b4f11)
- Background-task orphan ruling "mark upon judgment" (095-1): a Lost ruling immediately appends the settled(lost) closing row, so flagged rows no longer sit indefinitely showing "running". (6a1cd2c4)
- Subagent ledger resume settlement swallowed by the idempotence gate (044-3): a ghost "running" subagent permanently parked in the topbar — after resume, the old row's settlement event was blocked by the idempotency key and could never close. (64fe8a5d)
- Subagent settlement idempotence narrowed (044-3): settle only lands on records not yet closed — after reopening, childId renumbering collided with historical rows, leaving resumed subagents showing "running" forever. (49c50d24)
- Subagent panel opened the wrong child session on title click (044-3): panel rows now carry the child session file path instead of reverse-looking-up by child_id (renumbering would open a different child session). (ee89ce91)
- Git change-tree interaction rework (038): directories auto-expand (the seed is consumed only by the first data receipt; empty data burned the seed so mid-run changes never expanded) + clicking a directory toggles collapse (opening a diff used to steal the click); a no-tree-root early return no longer wedges the in-flight refresh flag. (dbe733ba, 682d1cb2)
- 4G memory when opening "uncommitted changes" after switching projects (038): a stale ListState kept old project rows; row table/list converge onto the single write point flatten_rows. (092a6cec)
- Table last-column overflow: proportional reduction of floor widths when Σmin_w exceeds the row width. (2ac141fe)
- A line flush against a table (no leading pipe) was swallowed by GFM into a row missing cells: column 2 was pushed entirely out of the viewport. (7110e6bf)
- npm thin-shell httpGetOnce now sends Connection: keep-alive explicitly: once headers contain any key, Node no longer auto-fills the default Connection (treated as close), so the socket was destroyed right after the response and cross-request reuse dropped to zero. (10eac377)
- Scheduled-task bat recipe adds /D to disable AutoRun (046): the user's global AutoRun scripts no longer leak into scheduled task execution. (404cc296)

### Improvements
- Bundled pi 1.8.0 → 1.9.0: zero wire-layer changes (rpc protocol byte-identical to 1.8.0, conformance tests all green); Google AI Ultra provider added to the catalog (read-only passthrough), model label/rank new optional fields; MCP stdio orphan child-process cleanup + OAuth callback 400 fix; the codemode overhaul is invisible to PF. (fce765c3)
- Editor md preview column width aligns with the session content width, and preview state no longer mounts the status bar. (987222f9)
- Loading page now carries the PF logo watermark: the new-session page's logo_watermark is extracted into a shared component, the watermark is vertically centered across the full canvas (the centered logo block shifts up, spinner untouched), and the composition no longer jumps on loading→page transitions. (485457ef, eca53546, 8ed25960)
- Tool-definition panel title renamed to "本轮会话工具" (this session's tools). (e51f12d8)
## [0.9.5] - 2026-12-09

Highlights of this update:
New editor status bar + session loading optimization + thinking-level menu trimmed to the model's real capabilities

1. Editor status bar overlay: a bottom floating card shows cursor line/words/characters, with real-time selection stats (thousand separators, width follows content); styling follows the panel slots;
2. Root fix for work continuing to load after a session opens: the existing loading page now shows directly during open (≤3s hard cap) plus deep prewarming at startup — first session open drops from 3.3s to 302ms;
3. Thinking-level menu trimmed by model preset: the root cause (stale cache entries shadowing disk truth) is fixed, and the menu no longer lists levels the model doesn't support;
4. Changelog pipeline revamp + a batch of settings-page polish (left-nav icon finalization, language-adaptive form labels, auto-width preset cards).

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the zip portable build, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Editor status bar overlay (023): an Obsidian-style bottom floating card showing cursor line · words · characters (novel-manuscript semantics); selection stats show only words/characters in real time (line-count ambiguity removed, width follows content); thousand separators, with quantifiers, font and size follow the panel slots. (7e32f4ff, 3f61a4a6, 8f76d436)
- Changelog pipeline revamp (081): the bespoke changelog page is retired — the changelog now opens CHANGELOG as a normal document tab; the package ships this release's bilingual release notes (versioned file name, same name as the source) instead of CHANGELOG. (50600827, bb365c5a, 1536dad8, 2cdf9b75)

### Bug fixes
- "Instant open was an illusion" root fix (030): tail pre-render put messages on screen instantly, but model name / thinking level / status bar all waited for pi to finish creating the session, with no loading hint — the existing loading page now shows directly during open (≤3s hard cap, force-dismissed at the deadline with a "process is starting slowly, offline content shown first" note) + deep background prewarming at startup (the ~2.5s first extension load is absorbed into prewarm; first session_new after prewarm 3.3s→302ms, zero disk writes). (8502329c, 73eec752)
- Thinking-level menu listed every level (034): root cause was stale catalog-cache entries shadowing disk truth — loading now uses union_catalog where disk wins on key collision; ModelInfo gains thinkingLevelMap parsing (9 construction sites), and the four thinking menus (composer capsule / task form / subagent form / plugin settings) are trimmed by supported_thinking_levels (auto always first; no trimming without metadata, pi-side clamping as backstop). (3862c10d, 73eec752)
- Subagent/task form label column adapts to language: long English labels like Schedule no longer wrap. (533d6cb1)
- Subagent tool/thinking preset cards switch to picker_card_fit auto width (044): fixed-width cards hit inline flex shrink + overflow clipping with long English descriptions (root cause of the missing width / misalignment); the fit shell converges into picker_shell, retiring the composer capsule menu's hand-rolled inline shell into one shared implementation. (26b2d182)
- Pill menu description right-edge alignment (031): a flex_1 spacer replaces ml_auto — with CJK labels in measurement, auto margin can't fully collapse and line ink-edges come out jagged (root cause of the misaligned English menu); plan.menu_desc English simplified. (cb57c05a)

### Improvements
- Settings left-nav icon finalization: every row reserves an 18×18 square slot (icon::LG) with the glyph centered and non-shrinking — the label column no longer shifts with icon size (fixes the 5px Extensions offset); new icon::XL(20) narrow-width optical compensation token; spec §3/§10.1 updated. (805afed9, 3720e2b7, 5d777356, 256dc961)
- Settings Misc icon switched to lucide settings-2; About nav moved to the last position. (4cd257a8)
- Editor status bar styling polish (023): background unified with topbar (same color as the control panel's bottom tab strip), single rounded corner 15px, borders dropped on bottom/side edges, font size = panel font size −1. (7927be7f, 999e247f, f75d5b5f, a73b3a83)
## [0.9.3] - 2026-12-07

Highlights of this release:
A conceptual rework of background-task execution — bash is now taken over by PF, with run_async moving to the back seat: bash commands that exceed the foreground budget automatically turn into background tasks, and the Agent keeps its autonomy over running tasks asynchronously.

1. bash commands are now taken over by PF and no longer block the turn: short foreground waits over budget automatically turn into background tasks; the agent ends its turn and suspends until woken; the system prompt injects wait-protocol teaching (the background_wait section + a sleep hard gate that blocks and teaches); the previous anti-echo gate is removed.
2. The task panel and subagent panel gain a top stats bar; row subtitles become "started at <time> · took <duration>".
3. Task panel titles now show the command itself, single-line truncated when long; editor nav bar and a batch of UI polish.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- bash takes over execution (095-1, the equivalent of zcode auto_on_timeout): foreground commands over budget (default 10s) automatically turn into background tasks, with the receipt calling out "end your turn and wait for the wake-up" instead of blocking the turn forever; the system prompt globally injects the background_wait wait-protocol section — ending the turn = suspending until the alarm (wake-up guaranteed, steerable mid-stream), timeout is a kill ceiling not a wait duration, no-op primitives (echo/true/pwd/date) never receive anything, conditional waits use an until-loop, never predict background results without receiving a notification; a ≥25s sleep in a waiting context is hard-blocked with a teaching error; total task duration is capped at 600s. (ea873baa, 6fcd9fad, fe5fb048, 2f4b5c5a)
- New bash parameter to_async_timer: self-tunes the foreground wait ceiling (10–20s, default 15s, 0 = go async immediately); PI_FLASH_BUDGET no longer falls back to the default when unset. (e2fb5a79, 49b203de, 575de1d0)
- Task panel top stats bar: grouped counts at a glance; the running group follows the total icon in dim gray instead of theme color. (ec42b7f2, 4e26ec03, 8bc5f33a)
- Subagent panel gets the same stats bar and time row; replay rows gain a start time (≈ dispatch time). (4d3b3e12, 14fab560)

### Bug fixes
- Task panel no longer flooded by foreground bash: the ledger is no longer written before a foreground command turns background. (4b8d8547)
- Background task output files are deleted later, fixing the task event pump reading empty. (81bc0a60)
- Task panel titles blown up by long commands: now single-line, clamped to one row by display-width budget. (81670c47, 4161cfa2, 6cbd4477, cb7ad635)
- Task panel rows no longer show status text for completed/running states — only abnormal states get explained; the right edge stays empty when running without a stop target. (6c1590b6)

### Improvements
- Task panel titles show the command itself instead of a uniform "foreground bash". (0b51534f)
- Task/subagent panel subtitles become "started at <time> · took <duration>", whole-second durations without decimals; ledger rotation now retries on transient EPERM rename failures. (20deb067, 9c22a824)
- Lost task status wording refined: 「已失联」→「已失效」("out of contact" → "no longer valid"). (234711f5)
- Editor nav-bar right buttons aligned with fn_bar right-edge geometry: eye/search icons back to LG 18, box gap 20→6 (20px ink clearance). (25fb3f3d, 3e390709, 213c1b61)
## [0.9.2] - 2026-12-06

Highlights of this release:
1. Uncommitted-changes diff page: click an entry in the file tree's "changes only" view to open a singleton diff page and jump to it, with red/green line rendering; interactions aligned with Zed.
2. Agent idle chime: a short single tone at turn end when background work is still running; the full double-tone finish chime remains when nothing is running.
3. Fixed session-level MCP selection silently failing (pooled-spawn regression) and other issues.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Uncommitted-changes diff page (039): git diff HEAD snapshot → single-column equal-height rows (red/green background, white text); binary entries fall back to a pre-built placeholder shell, untracked files synthesize an all-+ hunk; single entry point = clicking an entry in the file tree's "changes only" view opens a singleton tab and locates it, directory entries navigate there too (collapse/expand stays on the arrow); ↑↓ hunk navigation; topbar trimmed to "Collapse all | change count | Stage all | Commit & Push" with the stat line moved next to the collapse button. (206e2fe1, 6ec116f9, 8b396084, 90141e61)
- Unified checkbox model (039): file-tree checkboxes = the real git staging area, same-sourced with the diff page; the Stage-all button is 2-state (check all / uncheck all); optimistic flip on check/select-all — the checkbox turns in the same frame with zero lag, reconciled when git finishes in the background (Zed optimistic pending-snapshot scheme). (c1afb206, f95f5a36, 546210ca)
- Commit & Push (039): the commit button becomes "Commit & Push" with a staged count (n); commit success pushes in the background, failures toast; the commit guard no longer stays silent — separate toasts for missing message / nothing checked. (b93213e2, 47b86921, 5b29b16b, 2b69a4f6)
- Git performance (039, Zed scheme port): diff gutter computed once at landing; in-flight refresh_git/diff merged with dirty re-refresh; a serialized lock for git writes prevents index.lock conflicts; directory tri-state check reduced from O(files×depth). (d09d0d61)
- Agent idle chime: at turn end, if the session still has background tasks/subagents running, a short single tone (E5) signals "idle but work pending"; with nothing in the background the original double-tone finish chime plays. (4ba4c9c1, b70cbbbe)
- Non-repo directories: the file tree's Git panel entry is disabled (grayed out); refresh_git probes for a repo first and short-circuits. (183515cf)

### Bug fixes
- Session-level MCP selection silently failing (048/043, real-machine regression after pooled spawn became default on 2026-12-03): pooled spawn_params sent unknownFlags as a flat array, which pi dropped during pairwise destructuring, falling back to the global mcp.json (all disabled); now sends paired arrays aligned with solo parseArgs, with a regression test. (b2c8e3e3)
- File-tree project dropdown checkmark compared against cwd: the check now compares against the view tree root (tree_root); with tree/cwd decoupled there is no more misjudgment. (43bd10cc)
- Checkboxes rendered blurry at 125%/150% zoom: vendored gpui wheel deltas now converge to the device-pixel grid, so 1px strokes no longer straddle cells and get AA-blurred. (6c5eb92c)

### Improvements
- Tool definition panel's left list now grouped into four sections: Pi Core (pi built-ins, incl. codemode/tool_search) / Pi-Flash (PF-mounted, incl. schedule_task/session_recall) / Pi-Ext (pi extensions) / Mcp (external gateway, mcp__*), alphabetical within each group; group headers are centered labels between soft divider lines. (cb55a0e0, adcdfb49)
- fn_bar panel tail stop column narrowed by 30px; running-state text replaced with a stop button. (472bf6fe)
- Topbar indicator spacing fine-tuned: divider→first icon 16px, slot gap 11→10. (63f83e86, 4e48d949)
## [0.9.1] - 2026-12-05

Highlights of this release:
1. Component-based updates: upgrades no longer re-download the full package — a manifest routes the download to only the modules changed in this version, unchanged modules are reused locally, with automatic fallback to the full package.
2. Vendored pi kernel upgraded to 1.8.0.
3. Text selection in messages fixed: streaming replies, thinking blocks, and tool-card bodies are all selectable now.
4. A batch of UI polish (standardized dialog close buttons, markdown preview look, ext toast, titlebar, and more).

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Component-based updates (080 series): the release side packs four modules with a manifest.json that cross-references earlier releases, so unchanged modules are served from the previous release's assets instead of being re-uploaded (T1); the npm thin shell fetches the manifest first on install/upgrade and downloads only the modules changed in this version, reusing unchanged ones locally, falling back to the full package on manifest 404 / unrecognized / assembly failure, with SHA-256 checks throughout (T2); the exe updater picks its route via the manifest and assembles with hardlink reuse, falling back to the full package on any failure (T3); all four component-update e2e scenarios pass on real hardware (T4). (3de38803, 2dbf76eb, 3853e7c3, 1a1d052f)

### Bug fixes
- Text selection in messages fixed: the selection is now direction-aware linear, so streaming replies, thinking blocks, and tool-card bodies can all be selected and copied (previously parts of the body could not be selected). (18e8bf66)
- Plan approval card silently lost when arriving in the background: approval cards arriving in inactive sessions were dropped and not replayed on switch-back; PlanPresent is now funneled through three points and the card is delivered on return. (e0797e60)
- File-tree new-file out-of-bounds guard now checks against the tree root: after 0.9.0 decoupled tree root / cwd, the check for new files leaked; it now follows the view tree root. (29b86f91)
- Git changes panel name column decoupled from the checkbox column: long file names no longer push the checkbox out of the row. (48757703)

### Improvements
- Vendored pi kernel upgraded 1.7.0 → 1.8.0. (6ca34dc9)
- Ext toast polish: whole-card opacity 75%, status icon XS→MD aligned with the task list's status column. (c0504f65, a854c08b, ac0060c0)
- Markdown preview look unified: font size = file font setting +1 (hidden magnification removed), list bullet diameter capped at 6px, marker-to-text spacing 0.5em scaling with font size. (7c56435a, 73dc11d9, 02cb5d7d)
- Dialog close buttons promoted to the titlebar standard: close_btn 24 box / 14 icon; the task-command dialog uses the standard part pinned to the corner (× 28/18, no red), and the screenshot browser's × is pinned top-right 10/10. (9f58a721, 1f02e371)
- Titlebar polish: a 10px tail margin after the X close button, hover red aligned to ZCode's destructive neutral red, and the indicator area switched to fixed slots with constant-width placeholders (zero values stay hidden, 9→10 no longer pushes later slots). (4e86d832, 343d9448, 5d3d262d)
- Function-bar plugin icons anchored 19px from the right edge, ink-aligned with the project-name left margin. (e1d89350)
## [0.9.0] - 2026-12-04

Highlights of this release:
1. Shared node child process across sessions (multiplex pool): all sessions share one node process (enabled by default) — new sessions skip the cold start and multi-session memory drops significantly; host extensions are re-attached automatically after restart, so agent/subagent/run_async tools stay intact.
2. Git commit domain merged into the file tree: the Git panel is retired; tick changed files and commit inside the "changes only" view, with a list/directory-tree dual mode (Zed-style visuals: status icons, indent guides, single-chain directory collapsing, three-state directory checkboxes).
3. Redesigned plan approval dialog: feedback goes straight back to the agent for a same-turn replan (/plan-feedback); fully keyboard accessible (Enter to confirm, Tab cycles the three controls).
4. Topbar task indicators: background tasks / subagents / scheduled task runs at a glance, auto-collapsing from the right when space runs out.
5. Fixed the mouse-hover crash on lines starting with a tab (real-machine incident pi-flash-0q4q): mouse-point mapping in the input box now fully ports the zed pipeline, and clicks land at the tab start.
6. Memory & retirement: the lost-focus retire window shrinks 600s→60s, plus a fix for extension status pushes resetting the idle window so historical sessions never retired.
7. File tree and project search follow the tree root: the file tree's view root is decoupled from the session cwd, so browsing elsewhere no longer changes the session's working directory.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Shared node child process across sessions (048 multiplex pool): pi's node sidecar moves from "one process per session" to a shared pool — new sessions reuse a warmed-up process with no cold start, and multi-session memory drops significantly; enabled by default with a compatibility flag to fall back to dedicated processes; host extensions (agent/subagent/run_async tool surface) are re-attached automatically after restart, with companion fixes for dispatch races during session creation, footer extension status going dark, and disk-count backfill landing in the same batch. (0757cf07, a89ac6ef, d150c346, 40134f35, 08c13b17, 21dcd9ff, 470af6a1)
- "Changes only" commit domain in the file tree (038 series): the Git panel is retired and committing moves into the file tree — a header toggle enters the changes-only view with multi-select checkboxes over changed files and a persistent commit section at the bottom; the commit section mirrors Zed's message input (bordered chrome wrapping a 4-line input with the commit button inside; Shift+Enter for newline, Enter to commit); commit guard: stale staged entries are reset before committing and only the ticked set is staged, so a commit always equals exactly the ticked set. (ddec876f, e352993c, 5115e492, 429d3d65, 4f536d24)
- List/Tree dual mode for the change list (038-4): defaults to an aggregated directory tree (pure in-memory, no disk reads) in Zed style — GitStatusIcon status icons, in-row indent guides, single-chain directories collapsed to one row, deleted files in red, three-state directory checkboxes (✓/−/empty, clicking selects or clears the whole subtree), and auto-expanding collapsed chains on first entry; a header button toggles list/tree, with expansion habits persisted across refreshes. (21a6d3d2, 3dc22a04, 2f05b474, ee12b396, a83a2f4a)
- Redesigned plan approval dialog (031-1): yellow badge + large-title header and a three-row feedback box — feedback goes back to the agent via `/plan-feedback` for a same-turn replan; keycap hints + equal-width dual buttons in the footer; keyboard model: Enter confirms the focused control, Tab cycles feedback/approve/reject, focus defaults to the feedback box. (e93888a5, 06f87bf6, 8c7137eb)
- Topbar task indicators (095-1): background task total (monitor-play + n, full-PF scope), subagent run count, and scheduled task runs (calendar-clock + count) laid out in order with vertical-divider groups; when width runs out they collapse from the right (tail group first); shown only while tasks run, no zero-state footprint. (bcd64d75, 951906ab, 605f8e30, 57b2d027, cb7aa0f8)
- File tree view root decoupled from session cwd (021): the file tree gains an independent view root (tree_root) — switching or drifting the tree root no longer changes the session's working directory (previously the tree moved cwd with it, so browsing elsewhere polluted the session baseline); the file-tree action bar title and project search follow the tree root too. (9db8a19e, 357d9b6a, ae3d7da1)
- Session-row task markers (095-1/044-3): the session row's status slot shows the corresponding icon when background tasks (resting but with running ledger rows) or subagents are active; subagents and background tasks are now accounted in the same per-session ledger. (0e8488f2, 5fe555f9, 951906ab)

### Bug fixes
- Mouse-hover crash on lines starting with a tab (pi-flash-0q4q, real-machine): moving the mouse into the input box with the pointer left of a tab-indented line's start crashed the process — the panic inside the Win32 window procedure cannot unwind, so the process aborted. Root cause: a port-invented "row-level table reverse-mapping" path (display column − indent, past-half falls right) underflowed 0−1 when a tab run sat at line start; the fix fully ports the zed pipeline — all three mouse-point conversions funnel into the ported chain's leaf, clicks land at the tab start via Bias::Left, and the invented path is dismantled entirely (the first fix, which only added bounded-arithmetic guards, was discarded and redone). (3d1682c8, 814030a9)
- Idle retirement never fired: extension status pushes also reset the idle window, so long-lived session sidecars never retired; activity detection now only counts non-status events. (71264d79)
- Subagent panel showing fake durations on all completed rows after restart: the dispatch ack delay (a few seconds) was replayed as run duration, so after restart every row showed "completed" with identical durations; duration_ms joined the merge key set with source-consistent conversion across load/settle/stream channels, so the panel and tool-card headers show real durations. (914f6b17)
- PID-reuse ghost in task liveness probes: after the OS reused a PID, old tasks were misjudged as still running (orphan probes mislabeled Lost, indicators stuck on); liveness now also compares process creation time. (b0e0039d)
- Background task / subagent toast severity now follows the final state: failures and stops no longer pop a success box; settlement toasts show the task description instead of a bare UUID. (eeddf86e, b74693c0)
- Enter crash in the git commit box: a double-borrow reading the input inside the submit callback stack (third real hit of this known gpui trap); git_commit_staged now takes the message as a parameter, clearing is deferred via App::defer, and the button/automation paths each read before passing. (2807b478)
- Shift+Enter falsely sending in non-submitting multi-line boxes: after the Shift+Enter key binding was added, composer multi-line boxes went through on_submit_secondary and sent accidentally; Shift+Enter in non-submitting multi-line boxes is now a plain newline (commit box / feedback box / rename card semantics unchanged). (1178875e, 9a6eb733)
- `run_async` output chunks glued together: PF rendering merged multiple text blocks into one paragraph (background.command case); returns are now a single block with \n\n line breaks, and the timeout line copy is trimmed. (3d7dff6c)
- Inconsistent marketplace card widths: wrapping leftover space was distributed per row, making a short last row render wider cards — reverted to the 0.8.2 deterministic chunking plus fixed card width, with grow distributing remainder per row. (1348986e, 60b46802)
- Session content column centering symmetry: an equally-wide transparent placeholder now balances the divergence-scale side, so the content column no longer shifts depending on the scale bar's presence. (69d8f821)

### Improvements
- Idle retirement saves more memory: the lost-focus window shrinks 600s→60s — each browsed historical session previously cost ~110MB of resident process (measured: ~50MB node baseline + ~75MB pi module graph); it is now reclaimed one minute after losing focus; subagent-derived sessions are hard-gated against retirement. (f74eeecf, 5fe555f9)
- Redesigned background tasks function-bar popup (034): status and action columns are independent (the divider runs only under the text column); status dots switch to three-color lucide ring icons (cyan ✓ / red ✗ / yellow ⊘, canceled gray); the stop button uses lucide's outline square; panel width 450→600, with row durations left-aligned and statuses right-aligned on the subtitle line. (a991ee6b, 2dbfde7e, efb7bf80, 99136f61, 7a6f5cf3)
- Zed-style window controls: minimize/maximize/close/full-screen icons switch to ZCode-matching SVGs in 28×28 boxes with Zed spacing rhythm; the max frame's box-to-box ratio is topped up for visual weight. (c3bd9a52, 7ca70d70)
- Session list (psp) polish: selection bar corner radius 8→4, 4px outward padding on both sides, horizontal whitespace moved inside the scroll container (the color bar is no longer clipped by the scroll mask); the "show more" row is horizontally centered. (aba06cff, e8f622bc, 9081e388, 0ab64e3e)
- `run_async`/`query_tasks` guidance: run_async without timeoutMs now defaults to a 10-minute floor so tasks always settle; query_tasks caps at 20 rows (was 50), gains a running_only parameter, and its first line discourages re-polling. (9ebc9684, cdf62597, 576fa7eb)
- Background task completion notice bar: fixed width 500, cyan NOTICE border for success, status marker switched to three-color ring icons vertically centered, symmetric side padding. (db4632d9, 380bcb76, 5d970c4c, 7442c8d1)
- A batch of UI rhythm tuning: function panel minimum width 380→390; "+" popup menu height capped at 470; topbar indicator digits decoupled from the panel font-size tier; indicator spacing unified to 16 across the whole section. (0f956445, 2c2f076d, e90fa39d, 5a12abe5)
## [0.8.2] - 2026-12-02

Highlights of this release:
1. Session-scoped MCP switches: toggling servers in a session now affects only that session instead of rewriting the global default; the task page MCP menu now reads and writes the task recipe and shows the full server list (including globally disabled ones).
2. Manage scheduled tasks directly in conversation: added the `schedule_task` tool so the agent can create, list, update, toggle, and delete recurring tasks in chat (supports both Agent sessions and local scripts across all five schedule intervals).
3. Task page tool tier consolidated to a single full+ tier, and the chat-only tier is hidden from the tools menu.
4. Instant task-panel refresh: refactored to a single-channel write-signal pipeline so task updates from either the UI or conversation tools sync immediately instead of waiting up to 20s for polling.
5. Fixed animated GIFs staying frozen on frame 0 in Markdown preview and the image viewer panel.
6. Clearer function-bar running state: Subagents and Background Tasks buttons highlight in the theme accent while tasks are running, and panel row titles stay bright only for running items; refined `run_async` guidance to reduce redundant status polling.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Session-scoped MCP switches with in-session overrides: checking servers in a session's MCP menu now writes a per-session switch snapshot and rebinds immediately (effective on the next message) instead of rewriting the global `~/.pi/agent/mcp.json` — temporary selections no longer leak into the global default; a "↺ Follow global defaults" action at the menu bottom restores the default; the menu and the pill counter `[n]` show the session's actually effective state. (c6d1749c, b7dedad3)
- Task page MCP menu wired to the task recipe: the task detail page's "Select MCP" now reads and writes the task recipe (previously mis-wired — it showed 0/0 while checks modified the global file and never touched the recipe); it opens with the full server list (globally disabled ones marked "globally off → enabled for this task"), and checks are saved into the recipe; task runs mount the selected servers via the session snapshot. (c6d1749c)
- Manage scheduled tasks in conversation (`schedule_task`): ask the agent directly in chat to create, list, partially update, enable/disable, or delete recurring scheduled tasks (046), mirroring the Tasks panel — supports both Agent sessions (spawning a fresh session with a prompt at the scheduled time) and local scripts (`exe`/`com`/`bat`/`cmd`/`ps1`/`js`/`py`/`sh`) across all five intervals (every N minutes / hourly / daily / weekly / monthly). Unknown fields and mutually exclusive parameters by task kind are rejected on the first turn so the model can self-correct; task sessions automatically withhold the tool to prevent recursion; the empty Tasks panel adds a hint that scheduled tasks can also be created directly in conversation. (27f1989e, f7db61d9, ceafd6d2, 3dff524c, 576a9ca0)

### Bug fixes
- MCP session snapshot race (confirmed by two scheduled runs reading 0/0): snapshot paths are now stable for life — task sessions are born with a draft key, and the previous "promotion rename" left the snapshot path written into the spawn argv dangling, so a late-reading adapter silently fell back to global defaults (checks had no effect); the rename is removed, paths never change, and orphan snapshots go to the sweeper. (b7dedad3)
- Orphan MCP snapshots mis-swept / never swept: dual-window sweeping — session keys after 7 days, draft keys after 5 days (the 24h window was observed reclaiming live references of cross-day long sessions); deleting a session clears its snapshot immediately, and orphans are collected as their windows mature. (daedb165, 99bc11cc)
- Animated GIFs not playing in Markdown preview and the image viewer: added explicit element `.id()` to `img` nodes (required by GPUI to advance multi-frame GIF playback), fixing frozen frame-0 GIFs across multiple images, blockquotes, and the image viewer panel. (2b40da88)
- Delayed task-panel refresh (up to 20s) after tool edits: switched the Tasks panel to a single-channel `store_changed` signal so creates, edits, toggles, deletes, and run settlements immediately wake the scheduler pump to refresh the UI — UI actions and `schedule_task` tool calls now sync at the same speed. (d226a1a9)
- Models repeatedly polling `query_tasks` after starting a background task: updated `run_async` return text and guidelines to stop inviting status checks and state explicitly that completion, failure, or termination wake-ups are guaranteed, reducing unnecessary reassurance polling. (bb78b583)

### Improvements
- Task page tool tier consolidated to a single full+ tier: the task pill is now static with no tier-switching entry (the previous tier selection could diverge from actual dispatch), and spawn clamps legacy tiers for compatibility. (5832f3e1)
- The input panel tools menu hides the chat-only tier: meaningless on desktop, filtered on the consumer side (the tier and spawn branch are kept, so existing configs are unaffected). (816ccb37)
- Session switcher menu rows: project names are right-aligned and session names extend toward them, so long session names no longer crowd out the project name. (2e189a84)
- More distinct running state in the function bar: the Subagents and Background Tasks buttons now stay highlighted in the theme accent color whenever tasks are running and return to the muted color once counts drop to zero; inside the expanded list panel, only running rows keep bright titles while completed, failed, and stopped rows use the same muted gray as the subtitle row. (e6d2152e, 7d001062)
## [0.8.1] - 2026-12-01

Highlights of this release:
1. Fixed Plan Mode stalling on submission: live character-count progress while generating the plan, plus a 25s model-stream silence watchdog.
2. Fixed question cards, extension dialogs, and plan approvals drifting into and misrouting to the newly switched session.
3. Fixed "Update all" extensions failing as a whole on a single incompatible package or swallowing error details behind unreplaced placeholders, and filtered out extension updates that do not support the current platform.
4. Stronger async-task anti-blocking: explicit long bash timeouts are redirected to background execution; selected rows in the session list and file tree are now more distinct.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### Bug fixes
- Plan Mode submission hang / apparent freeze: added a live "Generating plan… N chars" progress line while `present_plan` arguments stream in instead of an empty blank box; added a model-stream idle watchdog that aborts and notifies after 25 seconds of complete silence during streaming (tool execution pauses are excluded) and automatically retries once on pure-generation turns. (98a6da5b)
- Session overlays drifting across session switches: question cards (`ask_user_question`), blocking extension dialogs, and plan approval popups are now stashed and restored per session — switching sessions no longer carries them into another window or routes responses to the wrong session process; switching back restores them (including partial input), and deleting an active session clears its on-screen overlays. (e4911620)
- Extension "Update all" batch failures and swallowed errors: switched to per-package fault-tolerant updates so one failing package no longer blocks the rest (partial failures list failing package names; total failures surface the first package's readable npm error); fixed unreplaced `{}` placeholders in `pi {} failed: {}` error toasts. (2474c5a0)
- Extensions without Windows support repeatedly prompting for updates: update checks now filter by platform compatibility (matching npm's `os` field), staying quiet when the latest version does not support the current platform so the installed version remains usable. (772307b1)

### Improvements
- Stronger async-task anti-blocking: explicit `timeout > 25s` on the bash tool is now intercepted and redirected to `run_async`, alongside expanded tool guidance directing slow or uncertain-duration commands to run asynchronously without blocking the main conversation. (a3da9298, 6b01ccfa)
- Clearer sidebar selection state: selected rows in the session list and file tree now display a 1px accent outline without shifting row layout. (b354c69d)
## [0.8.0] - 2026-11-30

Highlights of this release:

0.8.0 introduces an event bus that removes blocking while agents run long commands — long-running commands and subagent calls no longer need to sleep-wait.

0. Upgraded the Pi kernel to 1.7.0.
1. New event bus and async task modules: long commands run in the background and wake the agent on completion.
2. New Subagents and Background Tasks panels in the function bar — both are async tasks and share the same list and inline Stop button.
3. Fixed the "updated but still prompted again" extension-update loop, session-deletion leftovers, and extension notifications overwriting one another.
4. Performance: fixed unbounded plugin badge / function-bar negative caches, a cause of chats slowing down over time.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Background script tasks (095-1): agents can dispatch long commands with run_async / query_tasks / stop_task — they return immediately and wake the session on completion. Output is written beside the session and opens from the task panel. The bundled pf-taskrunner extension is added to the package; output is read with the model's own read tool. (0031f314, 4a862413, a37fd959)
- Two function-bar panels: Subagents and Background Tasks share one list shell — running rows first, 52 px rows, inline Stop via extension commands. Completion cards no longer enter the transcript: people get a toast, agents get a hidden custom message. (8055401f, ee45a8fa, 2b1c5abb)
- Cross-source task registry and six-state status: background scripts, 046 scheduled tasks and subagents now use one status vocabulary across panels and badges; branch-generation fencing keeps stale branch events out. (41767fa6, a05abf90, 5f734a2c)
- Event bus and completion wake-up (095-0): external task settlements are batched, de-duplicated and injected into sessions, including reopening dormant sessions; no new always-on polling threads. (09cbcc02, d5b61895)

### Bug fixes
- Fresh installs had no run_async / query_tasks / stop_task: pf-taskrunner shipped in the package, but its dev flag was still off from the T1 skeleton stage. Async tasks are now officially enabled by default in 0.8.0. (d4cf12bc)
- Manually interrupting a subagent no longer reports "completed": the stop reason now comes from agent_settled{aborted}, so the panel dot, notification and closing message agree. (656eab25)
- Subagent panel row titles no longer degrade into call IDs after a session restart, and row durations keep showing. (885d6ccd, de0f08c2)
- Deleting a parent session now also trashes its referenced subagent sessions, script-task ledgers and output directories; automatic cleanup no longer discards task history of still-active sessions. (73ec5e91, dc469a7c, ee3e3b5c)
- Extension update loop ("updated" but prompted again): detection now resolves the registry the same way npm does (env / .npmrc / default), matching the update path — a lagging mirror no longer causes endless prompts. (057888b8)
- Multiple extension notifications no longer overwrite each other: they stack down from the top right (max 5 on screen, oldest dropped on overflow). (871bbc7a)
- Rename-card Enter no longer inserts a newline; task-command popup no longer leaks clicks to the terminal and scrolls when content is too tall. (7ddb0ffb, d0ac0e37, 3a3af4ea, ae2bc3c6)

### Improvements
- A major cause of long-session slowdown: plugin badge / function-bar negative caches now use same-key replacement plus expiry sweeps instead of growing without bound. (39db93af)
- Three independent polling loops folded into the 120 ms main pump (external append fallback / recents reconciliation / service outbox), with fewer standing timers and faster message presentation. (d5b61895)
- Function bar / sidebar styling unified: font sizes derive from the UI base, panel font family pinned, colors use text_soft; the psp panel is 300→350 px wide with one set of constants for drag clamping, double-click reset and load clamping. (27442244, 19262012, 60be0db7, 79526656, 4032efb8, 90ef048d)
- Background Tasks button uses a monitor-play icon (distinct from 046 task rows); task-command popup is 600 px wide, with configurable row gap and status column width. (6a3f5409, 82fadc17, 5028c216, fa134652)
## [0.7.1] - 2026-11-29

Highlights of this release:
1. Emergency fix: the plugin settings panel not showing for plugins installed from the market (Background Auto-Compact and other namespaced packages)
2. Fixed the plugin settings save chain: Save button stuck disabled, saves not persisting
3. Fixed plugin card descriptions overflowing the card

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### Bug fixes
- Plugin settings panel not showing for market-installed plugins: for plugins with namespaced package names (the @scope/name form, such as Background Auto-Compact) installed from the market, the installed page's settings section, description text and display-name fallback all came up empty — the name reconciliation compared the ledger's npm-form name directly against the manifest's directory-form name and could never match (dev sideloading with short names masked it; exposed on a real machine on 2026-11-29). Reconciliation now goes through the dir_aliases bridge uniformly; regression tests pin the scoped market layout loading and bridge reachability. (380fe8b4)
- Plugin settings save chain dead: after the settings section was fixed to render, saving still had no effect — the read side and the write side didn't canonicalize the source-of-truth file name, producing two files whose saved values could not be read back; and the draft key never equaled the save/dirty check key, so the Save button stayed disabled forever and saves were silent no-ops. The source file name is now canonicalized via dir_name and the draft key unified to the ledger npm name; regression tests pin this three ways. (9ff9481f)
- Plugin card description overflowing onto the meta row: market PF plugin cards are fixed-height, and descriptions over 50 chars drew outside the card with no clipping. Long descriptions are now truncated. (27a1a2a3)
## [0.7.0] - 2026-11-29

Highlights of this release:
0. This 0.7.0 update mainly accompanies the launch of the Background Auto-Compact (后台上下文自动压缩) plugin
1. PF plugin settings: the plugin install detail page gains plugin-declared setting components — plugins now have a unified settings UI
2. The extension update card mixes in Pi-Flash plugin updates: "Update all" batches across both pipelines
3. Fixed context numbers stuck at pre-compaction values, the detail-card title crash, function-panel expand lag, and four more

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- PF plugin settings: the PF plugin install detail page gains a plugin-declared settings section. Plugins can declare settings in their manifest (model picker / numeric stepper, etc.), rendered and edited uniformly on the extension market's installed page; the Save button is enabled only when dirty and auto-disables after saving. Settings are stored durably at their source (data dir plugin-settings/, removed with the package on uninstall, kept across version upgrades) and mirrored into the plugin's data dir. Plugin description text now ships in the manifest and shows on the installed page. (611c057e, e6e7e97a, a6d43198, 4be9a330, b53009ac)
- Extension update card mixes in Pi-Flash plugin updates: the card now collects both pi extensions and Pi-Flash plugin updates, with the Pi-Flash row prefixed and pinned last; "Update all" batches across both pipelines (PF chain → pi CLI); update prompts gained a compatibility gate — only new versions installable by the current Pi-Flash are offered. (ed21de6d, 927dcc5a)
- Hook-type plugins now take effect across all sessions: plugins declaring the all-sessions scope are dynamically injected into every session when enabled (new sessions carry them automatically), and removed on disable/uninstall — no longer limited to the session active at enable time. (1665d563)

### Bug fixes
- Global lag when expanding the function panel: while expanded, every frame re-did path normalization for all sessions × pins (40 ms per frame measured), making typing visibly stutter. Normalization now uses precomputed key caches; expand idle 30→3.5 ms, typing 34.4→1.75 ms/frame. (c815b22d)
- Context numbers stuck at pre-compaction values: after a session compaction finished, the capacity ring/context panel kept showing the stale pre-compaction value (e.g. 134K) until the next request. The kernel's post-compaction estimate is now trusted immediately on compaction, and real usage takes over once the next response reports it; PF's own approximation and the ≈ prefix are gone — panel numbers now match the compaction toast at the source. (716a896a, c4cd70aa, 9020247b)
- Context detail lines contradicting the capacity ring: the ring and the detail lines each used a different metric and contradicted each other on screen (77K/160K vs 69K/1,000K). Ring, menu and details now all read provider-reported actual usage. (64c8e8f9, a48d82ae, 7c3faa82)
- Detail-card title crash: right-clicking certain sessions' detail cards crashed the process — a truncated layout run boundary panic in the typesetting engine. Fixed at the root by rebuilding layout runs per measurement pass, with a char-boundary guard on run slicing as a fallback; mis-shaped text no longer crashes the process. (39aec453)
- Function-bar icon not restored after disable→re-enable: disabling evicted the runtime while enabling never reloaded it, so the icon vanished until restart. The enable branch now reloads the runtime, and the function bar refreshes automatically once loading completes. (e37f3f35)
- Settings/extension-only plugin packages falsely failing with "Enable failed: plugin manifest not found": packages carrying only settings or pi-extension contributions were skipped by the scan pre-filter as pure library packages. The scan pre-filter and the settled-face check now share one source of truth. (25f49371)
- Nav bar mirrored placement glitches: with the function panel on the left, the nav bar's solid segment hugged the window edge with the transparent gap on the content side, and the summary-card popup had an oversized gap on its right. The transparent gap is now symmetric on both sides, and flyout panels always hug the segment's solid edge. (6c64a058, 176a9523)

### Improvements
- Bottom status bar readability: background opacity 0.75→0.9; idle status text brightened one step (it was too dim). (04cd4f1f, 6066076a)
- npm 11.6+/12 first-install note: since npm 12 blocks install scripts by default, the shell's payload-fetch fallback now appends a "this is normal" line so users don't mistake the fallback for a fault; READMEs explain this up front. (623a34f0)
## [0.6.5] - 2026-11-27

Highlights of this release:
1. Terminal now defaults to PowerShell: command history persists across sessions with ↑ recall; Settings → Other adds a "Terminal window" toggle to switch back to Cmd
2. Fixed wheel/click events leaking through into the terminal when a modal window covers it
3. Fixed plugin function-bar clicks stalling on a blank popup

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Terminal default shell resolved via a three-step probe pwsh → powershell → ComSpec; Settings → Other adds a "Terminal window" toggle (PowerShell / Cmd), defaulting to PowerShell. The previous cmd default kept history only in process memory, lost on every restart; PowerShell persists it through PSReadLine, so ↑ recalls commands across sessions. (3aad7056, c81ed02f)

### Bug fixes
- Modals no longer leak input into the terminal: while a modal such as Settings scrolled, clicked or right-clicked over the terminal, events fell through into it — scrolling the terminal buffer or popping its context menu. Wheel and both mouse buttons now respect occlusion, same as ordinary scroll containers. (aa9dfca4)
- Plugin function-bar clicks stalling on a blank popup: if the session was busy when an extension mounted, the ledger recorded it as attached while the process never actually loaded it — every later function-bar click wrote a request nobody consumed and the popup stalled for dozens of seconds. The click chain now guarantees a process that is "alive and carrying the mount"; when the active session is busy it borrows another session's process, and if none is available shows "Extension will take effect after the current task finishes". (0dc648a1)

### Improvements
- Terminal default foreground dimmed: #d7dce5 → #b0bac6; the old value measured ≈13:1 contrast against the dark background, which users found too sharp — now ≈8.8:1, a comfortable range. (88c8924a)
- Context-tip two-column grid gutter tightened: 16px on each side, equal column widths, the gutter riding the panel's center line. (36a5a40a, c67a21ac)
## [0.6.4] - 2026-11-26

Highlights of this release:
1. Function panel can now be placed left or right: Settings → Interface adds a "Place function panel" toggle, defaulting to the right side
2. Fixed scheduled tasks silently never firing (interval mix-up bug on non-minute units)
3. Bundled pi upgraded to 1.6.1: GLM-5.4 now listed on zai providers

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip, unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Function panel left/right placement: Settings → Interface adds a "Place function panel" toggle (left/right, default right). Window buttons, panel collapse button, navigation summary-card flyout direction, file-tree submenus — the whole layout mirrors automatically; users who already saved a side are unaffected. (deff25e8, 5263f87b)

### Bug fixes
- Scheduled tasks silently never firing: after nudging N under "every N minutes" and switching to "daily/hourly/weekly/monthly", the task was actually saved as "every N days" while the UI summary still showed "daily" — it never fired at the scheduled time. Non-minute units now always run once per cycle; affected existing tasks need to be re-saved once. (a2f982c3)
- Three right-side panel layout fixes: the topbar file-tab strip shrank to half width; the navigation summary-card flyout was covered by the message list; the collapse and hamburger buttons huddled next to the window buttons instead of aligning to the panel header's left edge. (b1cdb4b3, 84a12d59, f1a312d2)

### Improvements
- Bundled pi upgraded to 1.6.1: GLM-5.4 listed on zai / zai-coding-cn providers; O(n) fix for transcript line scanning (speeds up large sessions); expanded network retry list. (2c33ae61)
- Theme accent colors nativized: Night Owl / Monokai Pro / Noctis user-message bubble backgrounds now use each theme's native overlay colors instead of synthesized ones, and bubble borders follow the theme accent color (the old hardcoded blue looked off on non-blue themes); dark-theme ordering adjusted to monokai-pro / noctis / night-owl / nord-dark / one-dark. (75670e06, 48ce5f8a, bf54371d, b371a81d, e848cf95)
- Session status band polish: height 28→30, kebab button vertically centered, and the [...] menu now reuses the input panel's unified positioning pipeline (centered on the button, popping upward). (14ed89c8, 546beb29, 0dcf5318)
## [0.6.3] - 2026-11-25

Highlights of this release:
1. Three new dark themes: Night Owl / Noctis / Monokai Pro — ten built-in themes in total
2. pine theme hidden from the picker
3. Fixed click pass-through on the bottom status bar

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip and double-click `pi-flash.exe` after extracting. Windows x64 only.

### New
- Night Owl dark theme: ported from sdras' official Night Owl palette — deep-night-blue #011627 base, signature blue #82aaff accent, text ladder taken from the original three tiers. (71859aad)
- Noctis dark theme. (b3e3a713)
- Monokai Pro dark theme: ported from the official monokai.pro public palette — cool gray #2d2a2e base, signature yellow #ffd866 accent. (92da1b90)

### Bug fixes
- Bottom status bar click pass-through: the bar overlays the message column, so clicks on extension status items or blank bar areas leaked through to the message list underneath (accidental text selection, accidental link opens). The whole bar now captures the mouse; interactions with items inside the bar are unaffected. (208c2ccb)

### Improvements
- pine theme is hidden from the picker (the constant stays, easy to restore); new theme display names Night Owl / Noctis / Monokai Pro are not translated. Ten built-in themes in total, five of them dark: Nord Dark / One Dark / Noctis / Night Owl / Monokai Pro. (92da1b90, b3e3a713)
## [0.6.2] - 2026-11-25

Highlights of this release:
1. Interactive task session tabs: click a log row to open the task's session tab — chat with it, step in
2. Task-page extension picker fix: selections now land on the task itself instead of leaking into the backing session
3. One-click stop for running tasks from the row tail

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively, download the portable zip and double-click `pi-flash.exe` after extracting. Windows x64 only.

### New
- Interactive task session tabs: click a log row on the task page to open that task's session tab and chat with it directly, stepping in like a regular session; closing the tab doesn't stop the task — it keeps running in the background and the tab reopens instantly when clicked again. (ea2b34bc)

### Bug fixes
- Task-page extension picker leaked into the backing session: extension selections made on the task detail page were written to the backing session's extension set — reopening the detail page fell back to the global set, and the backing session's extension config was silently changed. Selections now land on the task itself; existing tasks need to be re-picked once after this fix. (05d1bb30)
- Wrong landing spot after closing a task tab / observer window (e.g. closing a scheduled task's tab jumped straight to a fixed-section session; batch closing wiped a just-established active tab). Closing now aligns with file-tab behavior — neighbor slot takes over. (211e4ad0, 3dfcecf2)

### Improvements
- Stop button on running task rows: stop a running task right from the task list (same effect as the input-panel stop button); recalled queued input is restored and the round still settles normally. (238db7ab, 0587d74f)
- Larger icons and wider spacing for task row-tail action buttons; status-bar settings button hover shape now matches topbar icon buttons. (a01673b3, 038e0504, f7ce9612)
## [0.6.1] - 2026-11-23

Highlights of this release:
1. Fixed scheduled-task log errors: a single due trigger spamming a dozen-plus "skipped" entries, re-triggers during a run being dropped; "skipped" entries are no longer recorded
2. Task log list rebuilt: inset row dividers lighter than card borders, height adapts to content

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and update
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively download the zip portable build, extract it and double-click `pi-flash.exe`. Windows x64 only.

### Bug fixes
- Scheduled-task log errors: a single due trigger spammed a dozen-plus "skipped" entries; a due tick while a task was already running was recorded as "skipped" and dropped (the log entry spinner stuck on the old item, with no result dot to click after the run). "Skipped" is no longer recorded — the ledger only contains real executions, and legacy skipped rows are hidden; an overlapping due tick now relays automatically once the running task settles. (2cd60bf8, 581e3c4c, 247915f3)
- Task list title truncation misaligned: rows of tasks that had never run showed no timestamp, so the time column narrowed and the name ran further than on other rows; rows without a timestamp now pad the time column with a placeholder, so every name is truncated at the time column's left edge. (50907ce7)

### Improvements
- Task log list rebuilt: row dividers are inset to align with the content padding and render lighter than card borders (new shared list component list_row_divider, also adopted by the models list); the log area keeps a stable half-window height with the table card top-aligned, its height adapting to the number of entries and scrolling past one screen. (2c959ed7, 60bc5c89, ed5239e5)
## [0.6.0] - 2026-11-22

Highlights of this release:
1. Task management: scheduled automation — script tasks / Agent tasks, with a dedicated Tasks page in the left dock
2. File tree multi-select: group drag / delete / copy paths
3. Bundled pi 1.5.2 → 1.6.0
4. A batch of stability fixes (two crashes, one freeze, lost input, etc.)

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and update
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively download the zip portable build, extract it and double-click `pi-flash.exe`. Windows x64 only.

### New
- **Task management**: new "Tasks" entry in the left dock for scheduling two kinds of automated tasks — **script tasks** (run a script on a schedule; output tail and exit code are recorded) and **Agent tasks** (deliver a prompt to an Agent session on a schedule; model / tools tier / thinking tier configurable); five schedule modes (every N minutes / hourly / daily / weekly / monthly) plus a 5-minute misfire grace period; run logs are kept for review and a running Agent task opens as a read-only observer window; the Tasks page lives as a content-area tab with run / enable / remove buttons revealed on row hover; task sessions stay out of the user session list. (046: e2a32dc5, c77b7083, 79dd4c15, 0419e622, 5b52c929)
- **File tree multi-select**: Shift selects a range, Ctrl adds / removes single items; with multiple selected, drag-move, delete (confirmation card lists entries) and copy paths operate on the whole group; selecting an ancestor prunes its descendants. (8036cfa8)

### Bug fixes
- Switching an old session to a newly available model silently did nothing: the session now re-binds automatically when its model catalog is stale (new models appear in the menu but were missing from the long-running session's snapshot). (1c436106)
- Occasional whole-window freeze when switching projects: session scanning moved off the UI thread so it no longer contends on the scanner lock. (db0c56e4)
- Crash when clicking "Replace All" in a Markdown file while scrolled. (a47194a0)
- Crash when pressing Enter in Markdown source view. (0e019415)
- Unsent composer input was wiped when returning to a session after running a command from the quick panel. (ede8b88e)
- Global search: clicking a result for an already-open session did not jump to it. (079a71a0)
- "Files written this turn" chips at the end of a reply failed to open (relative paths resolved against the install directory). (941aa585)
- Subagent cards stuck at "running" after restart: orphans are reconciled to a final state at startup. (acc0ac80)
- Markdown list numbers / bullets misaligned and soft-wrapped lines collapsed into single spaces. (3e9b49b7, b3282a91, 28be07e4)
- Search & replace box: Tab / Shift+Tab now cycle between fields; Ctrl+H expands and focuses the replace box. (c3731c32)
- Subagent / task settings save button was marked dirty right after loading (vendored set_value unconditionally reporting changes). (448978b3)

### Improvements
- Bundled pi 1.5.2 → 1.6.0. (eebac21d)
- Larger unified group-header spacing in settings lists and model / plugin pickers; subagent list rows now match task-row sizing with trailing copy / delete icon buttons. (4efffe3c, ca4c700d)
- Subagent / task save buttons: disabled when unchanged, lit up on change. (394e108f)
## [0.5.2] - 2026-11-15

Highlights of this release:
1. Editor code folding: indent-based block folding + Markdown heading folding, gutter arrows + indent guides, folding composes freely with soft wrap
2. Memory-reduction project (047): all unbounded memory paths capped, measured peak working set -22%
3. Bundled pi 1.5.0 → 1.5.2

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and update
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively download the zip portable build, extract it and double-click `pi-flash.exe`. Windows x64 only.

### New
- **Block code folding**: the code editor folds by indented blocks — hovering the gutter shows fold arrows, a folded region collapses to one line showing the omitted line count, and indent guides expand and collapse with the folds; the Markdown editor folds 1–5 level heading sections via Live Preview arrows. (abf9bf17, 6b4dc84f, e16a96f4, d1c7bb0a)
- **Folding × soft wrap, freely combinable**: folding / soft wrap / hard tabs all go through the Zed-semantics transform chain (TabMap/WrapMap/decoration chain), so any combination works without mutual exclusion or misalignment; hard-tab-indented lines restore their display; the code editor's default tab width aligns with Zed (2→4). (2adfd361, 6808ea6d, 5d3a13fb, 74917ca6, e63bac65)
- **Session rename takes effect immediately**: renames persist instantly via the PF ledger; renaming a not-yet-loaded session no longer fails. (44f5bb70, 66d9f00f)

### Bug fixes
- A round of folded-state fixes: whole screen grayed out after folding, Markdown scrolling crash, folds swallowing closing keywords, gutter fold arrows not sticking on click, selection/cursor/search-hit misplacement in the folded state, and scroll highlight misplacement plus CJK line crashes. (1f54bca0, 66351a56, ae19edeb, 4c216c67, e9b9338a)

### Improvements
- **Memory-reduction project (047)**: session message reading switched to a two-pass leaf-chain method (memory O(full history) → O(leaf chain)); global search hit/excerpt lines truncated at 4KB; message index capped at 50k entries with a full-library prune on first run; extension/context operation queues get a soft cap that discards the oldest; file tabs capped at 64 with LRU eviction, terminal tabs capped at 16; node sidecar V8 heap cap (`PI_FLASH_NODE_HEAP_MB`); measured peak working set -22%.
- **Bundled pi 1.5.0 → 1.5.2**: stopping right after RPC startup no longer loses rotated OAuth tokens; find Windows path pattern fix. (4d82a77b)
## [0.5.1] - 2026-11-12

Highlights of this release:
1. Unified input menu: the + button opens one menu aggregating skills & commands, models, files and sessions, with universal search
2. Editor input assistance aligned with Zed: bracket/quote autoclose & paired deletion, auto-surround, list continuation, paste re-indent, syntax-aware indentation
3. A batch of editor selection/keyboard and rendering fixes

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and update
pi-flash
```

Requires Node.js ≥ 22.19. Alternatively download the zip portable build, extract it and double-click `pi-flash.exe`. Windows x64 only.

### New
- **Unified input menu**: the "+" button in the composer toolbar opens one unified menu with tabs aggregating `/` skills & commands, `$` models, `@` project files and `&` sessions; the universal search at the top matches all categories at once; with no prefix typed, "+" pins straight to the skills page; the "open file" button invokes the system file picker and inserts the pick as @path; the attachment button becomes "+" (image attachments now go through Ctrl+V paste). (73a0c790, f4b9130d)
- **Session reference chip**: a session path inserted via `@` now folds into an "icon + session name" chip instead of a long path; session cards gain an "@ to input box" button for one-click referencing. (4496e0e4, 559588ad)
- **Input assistance (aligned with Zed, code-editor mode)**:
  - Autoclose family: typing a bracket/quote with an empty selection inserts the closing pair, typing the same closer overtypes instead of inserting, backspace deletes the pair; typing an opener with a selection auto-wraps it (brackets/quotes/`*`/`~`); Enter inside a bracket pair creates the three-line structure;
  - List & comment continuation: Markdown `-` `*` `+` list continuation, `1.` increments, task item continuation, Enter on an empty item exits the list; comment continuation (`//`, `#`, …);
  - Paste enhancements: multi-line paste re-indents to the cursor line's indentation, pasting a URL over a Markdown selection becomes `[selection](url)`, backspace in an indented region steps back one tab stop; copy/cut with an empty selection takes the whole line;
  - Syntax-aware indentation: a line-start closing bracket aligns with its opening line after Enter; indent-aware newlines. (dd113e6c, 007274cc, f90938f7, 005c399a)

### Bug fixes
- Editor key hijacking: stale message selections no longer hijack Ctrl+C (selection copy takes priority); Ctrl+←/→ restores word-wise movement; Tab restores block indent for multi-line selections. (fca63183)
- Under soft wrap, Shift+↑/↓ extends the selection line by visual line while keeping the column, instead of jumping by paragraph. (9b4b7b5b)
- Single tilde `~x~` in Markdown is no longer rendered as strikethrough. (e210f7cf)
- Mermaid fences inside agent finalization blocks render as diagrams again. (5c94d7ac)
- The `@` menu treated CJK directory names like "内存" as whitespace and went dead; quoted directory drilling left one stray quote per level; menu items are now a fixed 30px tall. (d25fc137, 3cde3071, 5b449583)
- Mojibake for Chinese file names in the zip portable build (0.5.0: "启动说明.txt" extracted as garbage names) — entry names forced to UTF-8 with triple defense plus a hard packaging gate. (0ad4a686)

### Improvements
- Input menu visual polish: font sizes aligned to panel font slots, dimmer hints, larger + button with a symmetric hover base, tab bar flush with the search bar, toolbar background corners unified at 4px, over-long paths clipped inside item boxes. (cb99b6aa, be97266b, 6eb0f577, 20797d93, 8287ff05, a48c8e48, b1d486d8, 1dec3ae3, acbf4d83, ee2070fd)
## [0.5.0] - 2026-11-11

Highlights of this release:
1. New async subagent system
2. New plan mode
3. New self-debugging tools

### Install & Update

```bash
npm install -g pi-flash@latest   # Same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. A portable zip is also available: download, unzip, and double-click `pi-flash.exe`. Windows x64 only.

### New
- **Async subagent system (044)**: async subagent task dispatching, a redesigned navigation panel + sub-session observer tab, `resumeFrom` cold-resume continuation; the concurrency-capacity source of truth moved to PF's own `agents/config.json` (2–10, default 3, depth fixed at 1); the subagent profile directory moved to `<PF data dir>/agents` (overridable per project via `.pi-flash/agents`, 96bb7e82); delete confirmation + background recycle-bin cleanup; finer-grained error codes (DEPTH_LIMIT / NOT_RESUMABLE, etc.). (96bb7e82)
- **Plan mode (031)**: toggle with `/plan` + composer indicator; one-click approve/reject on plan proposal cards; the `plan_mode.ts` P0 gate script ships with the package.
- **PFContext session-context foundation (001, new crate `pf-context`)**: settings-snapshot single writer + atomic writes + watcher, `ext-context.json` projected to extensions, SQLite WAL domain store, `pfctx-manager` daemon + rotating pfctx.log.
- **PFContext-based self-debugging tools**.
- **PF plugin host extracted into its own crate (`pf-plugin-host`, 090-4)**.
- Session input persists across restarts: drafts/attachments are stored per project and survive reopening; the new-session page keeps a stable per-project draft.

### Bug fixes
- **Streaming output stalls**: event-pump batching + notify throttling; implicitly installing a disabled plugin no longer blocks the first frame (streaming at ~116 t/s).
- Input lag: spinner `repeat()` animation is now frame-limited (with_fps).
- AskCard: pressing Enter no longer skips two questions at once; after finishing, a broken window no longer pops up again.
- The subagent observer tab no longer squeezes out the main session tab; the third nav row / hover menu no longer goes dead (the descriptor dropped `parentToolCallId`).
- The taskbar icon could not be clicked after being updated; startup hangs (wasm signature verification moved off the main thread).

### Improvements
- Session bottom status bar: the per-plugin status visibility toggle moved into Settings›Interface (034 wrap-up); optimistic sending (optimistic_send).
- The session-flow subagent card now matches the session-list style: status marker + redesigned completion notice (044-0 acceptance ⑤).
- Performance and tidy-up: oversized files such as the three market pages were all split to ≤500 lines (zero behavior change).
## [0.4.3] - 2026-11-05

Highlights of this release:
0. A bottom status bar for the session area: extension status (usage, MCP, etc.) is now fixed in place, clickable, and per-plugin visibility is toggleable
1. Model pricing in the model detail dialog: official prices pulled from models.dev, with manual override
2. When a background session is waiting for your answer, its session row shows an orange-dot badge plus a toast
3. A batch of interaction fixes and performance work

### Install & Update

```bash
npm install -g pi-flash@latest   # Same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. A portable zip is also available: download, unzip, and double-click `pi-flash.exe`. Windows x64 only.

### New
- **Bottom status bar for the session area**: session status set via ctx.ui.setStatus moves from a bare one-liner above the input box into a designed slot at the bottom of the session area; multiple entries are separated by `|` with overflow ellipsized on a single line; clickable items jump straight to their target (usage → /usage, MCP → Settings›MCP), and command-type entries are disabled while running with a tooltip; the `[...]` menu at the right edge toggles per-plugin status visibility (takes effect live, persisted); a master switch sits right of MCP in the composer toolbar (on by default). (949a2adc, c01ab9cf)
- **Model pricing management**: the model detail dialog gains four price fields (input/output/cache read/cache write, $/MTok) — filled automatically from the official models.dev price source (raw + jsdelivr dual channel, 7-day cache, falls back to stale cache offline); catalog prices only fill empty/zero slots; a hand-entered value is an explicit override, clearing it falls back to the catalog price; the dialog is correspondingly taller (500×600). (98260a32, 6a74c513, cbe86e71, 903393f8)
- **Background session waiting-for-you notice** (pi-web notification parity): when a background session's extension dialog is waiting for your answer, its session row shows an orange-dot badge plus a toast "Background session "X" is waiting for your answer", reminded once per request. (d599bdf2)
- **Session-list phase row**: a running session shows "Working + elapsed timer", a waiting one shows "Waiting"; the running spinner is now an 8-spoke ring (ZCode-style starburst). (00df351a, a67734c0, eaabe8f7)

### Bug fixes
- AskCard: the preview area is now full-height with scrolling for long content (the old 240px cap truncated it); custom answer rows with empty descriptions keep their height, rows align, and a selected row can be deselected. (e6e2c809, 75ba968d)
- Tool/thinking pill popup menus: unified anchor positioning (dropping the right-aligned special case), uniform 10px padding, row spacing pinned back — no more squeezing. (6e0a5d2e, 2b45bd38, 97df83b5)
- Editor: selecting inline code in a message no longer triggers a file open; directories are no longer misread as files with "Access denied". (dd3c9ae3)

### Improvements
- Performance: fixed an 11x models.json disk-read storm per keystroke in the model detail dialog; settings-page listing dropped from 3-5ms to 1.5ms per frame with a real directory. (f0582e40, 5ae62a58)
- Session-list row height 32 → 34px for a larger hit target; the accent bar is separated from the row body with a gap between adjacent bars. (fd8992c8, 7e710d03)
## [0.4.2] - 2026-11-04

Highlights of this release:
0. Fixed saved API keys becoming unretrievable after the 0.4.0→0.4.1 upgrade (credential markers de-pathed)
1. 8 built-in slash commands added: /compact etc. are now visible end-to-end, with acceptance feedback and a before/after token comparison on completion
2. Extension UI now matches pi-web: status bar, window title, keyboard navigation for select dialogs, multi-line editor
3. After install, the bundled pi kernel registers as the system-wide `pi` command — typing `pi` in a terminal now runs the 1.5 kernel
4. Faster first launch after upgrades, with self-healing for a broken stable entry

### Install & Update

```bash
npm install -g pi-flash@latest   # Same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. A portable zip is also available: download, unzip, and double-click `pi-flash.exe`. Windows x64 only.

### New
- **8 built-in slash commands implemented client-side** (pi-web handleBuiltinSlashCommand parity): built-in commands like /compact and /clear now appear in the slash menu (they used to be invisible among extension commands), and their execution is visible end-to-end — acceptance shows a toast, completion shows a before/after token comparison, and failures show pi's rejection reason. (9f079fba, 598f4d41, 0df04c62, 95414e7a)
- **Extension UI surface, pi-web parity as a batch**:
  - ctx.ui.setStatus: session status set by an extension now renders in the UI (ExtensionStatusBar parity). (4d43815b)
  - ctx.ui.setTitle: maps to the OS window title (document.title parity). (6db66241)
  - Blocking select dialogs get keyboard navigation: ↑↓ moves the highlight (wrapping), Enter selects. (d17a0666)
  - Editor dialogs switched to a multi-line input with Enter to submit; prefill supports real newlines. (0388a9c4)
- **The bundled pi kernel registers as the system-wide `pi`**: installs a pi.exe forwarding shim plus a user-Path first segment — no uninstalls, no edits, pure shadowing. Typing `pi` in any terminal/script runs the vendored 1.5 kernel; after an upgrade handoff it serves the new kernel immediately. (7199f22f)

### Bug fixes
- **Saved API keys all became unretrievable after the 0.4.0→0.4.1 upgrade**: auth.json marker entries hard-coded the old install path, which broke the moment the app moved; markers are now de-pathed and pif-secret lands in the user-level PATH directory, so retrieval survives upgrades and moves. (6210558a)
- In-flight extension dialogs lingered forever after the pi process died: the pump tail clears the queue and the state bubbles up, so dialogs exit with the process. (663e1e8a)
- An unknown extension UI method (e.g. after a pi upgrade) could block an extension forever: unknown methods now answer cancelled immediately, with a trace. (bdac103a)
- ANSI escape sequences in extension widget/status text were rendered raw: they are now stripped uniformly (PlainTextTheme parity). (6cb0294c)

### Improvements
- **Faster first launch after upgrades**: stable-entry precopy — files the old process doesn't lock are copied as soon as they land, so the new first launch only finishes one big file (pi-flash.exe); in the common case, zero copying. (9d505b59)
- **Stable-entry self-healing, three pieces**: taskbar dead links caused by the npm shell's payload placement failing halfway are auto-repaired on new-version first launch; redundant versioned directories are cleaned up into one; the global pi pointer re-pins to the stable entry. (4dc4dd40)
- Final feedback for user actions now goes through the unified notify_toast channel. (bc0aa429)
## [0.4.1] - 2026-11-03

Highlights of this release:
0. Fixed sessions freezing after running extension commands (issue #7)
1. Fixed duplicate tray icons (double WeChat) after installing a plugin
2. Fixed MCP server changes not taking effect while the session is idle
3. Session rows now show a pin badge, capped at 5 badges per row

### Install & Update

```bash
npm install -g pi-flash@latest   # Same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. A portable zip is also available: download, unzip, and double-click `pi-flash.exe`. Windows x64 only.

### New
- Session-row badge assembly: pinned sessions show a pin badge pinned to the far right, plugin badges follow in registration order, capped at 5 per row (rightmost kept). (031887ec)

### Bug fixes
- **Sessions freezing when running extension commands (issue #7), fixed as a batch**:
  - The waiting row kept spinning forever ("Waiting for model...") after an extension command consumed the prompt. (2813b991)
  - Multiple blocking extension dialogs covered each other, permanently blocking earlier requests; they now queue and are answered in order, with the queue count shown in the dialog header. (a7830a15)
  - "Running extension command..." lingered for seconds after closing the dialog, and finishing a command wiped the whole screen: settlement now matches pi-web, bubbles are removed based on disk truth, and Stop cancels in-flight dialogs. (c9e48c95)
  - Local-queue receipts swallowed the handled settlement signal, leaving the state stuck forever (root cause); extension dialogs redesigned as a 600×600 dual-pane scrolling shell so long content no longer pushes the close button out of view. (b9e2edce)
- During slash-command execution the waiting row now shows "Running extension command..." instead of the misleading "Waiting for model...". (f07c911f)
- Duplicate function-bar icons (double WeChat) after installing a plugin: runtime entry uniqueness enforced, and ghost double-loading from legacy flat-layout residue eradicated. (2fee18f1, 512d43ae)
- Tools no longer go missing after unloading an extension mid-session and remounting it — direct tools are restored per the transcript ledger. (608b6f19)
- MCP server changes (toggle/remove/bulk/save/rename) did not apply to already-open sessions — a live process never re-read mcp.json on its own; changes now mark the session for rebind. (31aa0200)
- Session-row pin badge flickered on hover. (1ff354cf)
- Provider picker layout: fixed 896px content width centered, card grid left-aligned with group titles. (21af6cbd, ae5e293b)
## [0.4.0] - 2026-11-03

Highlights:
0. Upgraded the bundled pi kernel to 1.5
1. Fixed the 0.3.1 bug where built-in providers could not list their models directly
2. Added custom providers and models; auto-fill now sources model parameters from OpenRouter instead of models.dev
3. Breaking upgrade of the plugin framework with new plugin lifecycle management — installed plugins must be upgraded along with PF
4. New "WeChat Bridge" plugin on the plugin side, now listed in the PF internal plugin center
5. Quick Panel upgraded to 0.1.5
6. Restart recovery now restores the whole workspace — every file open before closing is reopened — instead of just the session

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19. A portable zip is also available: unzip and double-click `pi-flash.exe`. Windows x64 only.

### New
- Custom providers and models
- Plugin updates: market cards and the "Installed" page compare versions and show an "Update" button; disable → overwrite → reload in one step. Plugin data directories now live outside the version layer so updates keep data (old layouts migrate automatically on first launch). (aed83a83, c4107496, 3d03df58)
- Plugin manifests support an `engines.pf` minimum version: installs are refused on older PF, and already-installed incompatible plugins show a toast at startup. (1652bd1a)
- Startup restores the tab strip: file / terminal tabs survive restarts. (124ac458, 7907e2bb)
- Plugin contract extensions (for plugin developers): top-bar menu items generated from `contributes.topbar_menu` in the manifest, `dock=tab` full-page plugin tabs, session-slot claiming, canvas primitives and component state broadcast, lifecycle v5 (unload). (06ea39aa, 05cb4665, 81eb7ce8, 7210fde3, 79f997c3)
- Market card preview images support the manifest `icon` field. (2fcd4c84)

### Bug fixes

- **Credential helper `pif-secret.exe` now ships in the package**: the 0.3.1 package was missing it, so API keys saved via Settings might not be retrievable after upgrading; this release bundles it and adds an end-to-end automated guard. (aed927e8, 3edbbd64)
- Built-in providers fetch their model catalog again right after saving an API key (root-caused a 27-provider whitelist gap), with a static catalog fallback (42 providers / 1,599 models) — save the key and the models are there. (e34cb0b1, 567fbb8f, 97cb77f8)
- Custom providers: models found by the speed test but chat unresponsive, "available models 0/0", "+ Model" not persisted, key blank after refresh, renaming during speed test creating duplicate providers, `/v4`-style version segments wrongly appended with `/v1`. (aafca8f4, 6a3373ad, 08a8e995, 66520120)
- Settings › Models heavily reworked; `models.json` = user selection: the input-panel model menu and the Settings list now share one source; fixed built-in providers lingering in the left list after removal, static model toggles of built-in providers not responding, and custom models losing parameters on off/on round-trips. (4ea0d903, 3a2f2042, 9907daf0, 993e3a10, d93a2df0, 253ca038)
- Model details: clicking a row opened a different model, names mixed up, read-only inputs not refreshing, stale values after closing, auto-fill failing on aliases and `-latest` names. (e7e23ea5, 044188a8, 9c716320, 67486028, 628ab27f, 57ec2029)
- Reasoning level was locked to off. (3f2d74ab)
- Creating a provider occasionally stalled for tens of seconds while reading the registry. (b20632df)
- Providers registered by extensions leaked into the custom-provider list. (0e1f0740, bd747d61)
- Market: blank window when filtering the pi native market by type (~20s → 0), honest page counts, filtering now re-queries; version badge wrapping to the next line; disabled plugins showing the bare package name in the Installed list. (1eff6ceb, 23d46f6d, 5dbc7fd6, 6bc461d8, 00177d60)
- Plugins: disabling a plugin no longer kills the pi process immediately; bound sessions are no longer silently dropped by idle reclamation; stale mount sources after disable/uninstall are invalidated; duplicate wasm load spawns; crash in the context-menu command round-trip. (d5d9e20c, 04ba4d3e, e0cd9e22, 791e2952, 9aff8784)
- In-progress sessions are kept when switching projects. (9219d225)
- New-session model menu and selection: opens with ✓ on the default model row, clicking a row now checks it, selection and sending recover after pi exits; without a starred model the draft pill follows pi's default. (a09686ca, 136ce674, 89633090)
- Models enabled for a custom provider were not persisted (probed models errored in chat and the detail page fell back to read-only); a `models.json` missing the cost field made pi reject the whole file (custom providers vanishing, sends spinning); deleting a provider/model left stale enabledModels entries. (9c6240a1, 0619cb24, 295c5c83)
- Primary button weight unified with the other buttons (CJK fallback scaling made buttons in the same row uneven). (30d3ef3b)

### Improvements

- Bundled pi upgraded 1.4.0 → 1.5.0: zero RPC wire changes, transparent to sessions and extensions. (5f754ed0)
- Extension update detection v2: latest npm versions are fetched via direct registry calls; a failed check no longer disturbs the UI (details only, trace in dev builds). (6aa10bb6, 177118e6)
- Model editor slimmed down to a centered dialog: model ID + auto-fill / context window + max output / capability checkboxes, with [Test] [Remove] [Save] at the bottom. (08cba470, 5fc78269, d8852a28)
- API Type removed: a provider only needs baseUrl + API key; the wire format is inferred from the baseUrl. (2b6ce8df)
- Model toggles no longer enforce "keep at least one". (d3a5c543)
- The built-in WeChat panel is retired; the pf-wxbot plugin takes over fully. (000b8de7, 2f6304e1)
- Removed the Ctrl+Shift+F project-search shortcut. (6985add5)
- The subagents extension is renamed pi-subagents → pf-subagents to avoid the same-named community package on the pi market. (f848fdfa)
- Startup timing probes: `PI_FLASH_PERF=1` prints per-stage durations. (b9f60d4a)
## [0.3.1] - 2026-10-25

### Install & update

```bash
npm install -g pi-flash@latest
pi-flash
```

Requires Node.js ≥ 22.19. Or download the zip portable build and double-click `pi-flash.exe`. Windows x64 only.

### Fixed

- Fixed PF plugin center error: plugins installed from the plugin center failed to load in 0.3.0.
## [0.3.0] - 2026-10-24

This release updates the bundled pi core to 1.4;
ships the "Pi-Flash Plugins" market along with the first "Quick Panel" plugin;
plus a batch of stability and UI fixes.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
You can also download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Pi-Flash plugin market (090-4): a new "Pi-Flash Plugins" page in the top-bar menu — browse and install Pi-Flash plugins; "All plugins | Installed" tab switch; the Installed tab shows details, uninstall confirmation and an inline enable/disable switch (a disabled plugin disappears from the status bar / file tree / distribution immediately). (e3d62a2, 1454b4d, d6293d3, 9545e84, 1f73360, e1311a5, ff98d1a)
- New "Quick Panel" feature

### Bug fixes
- The PF icon pinned to the taskbar broke after updates: stable AUMID + Start Menu entry with dead-link self-healing. (efa5394)
- Model list silently not refreshing after saving an API key: empty-catalog placeholder + a persistent fetch button + a Failed probe state. (7a7b2dd)
- Two code-block fixes in sessions: stale syntax highlighting after switching themes; add the missing 1px code frame. (be6b17b, ad94775)
- Status-bar tab hover darkened the active card in light theme. (936c3b7)
- Scrollbar cross-talk between the two left-panel areas: dragging one scrollbar moved the other. (4ee6512)
- Gap drift between the "Settings → Extensions" submenu and its parent menu (when long labels widen the card). (72fe285)

### Improvements
- Bundled pi 1.3.0 → 1.4.0. (7a838ff)
- Divider specification unified: 1px resting line, 4px accent hover/drag overlay line (one shared implementation behind the content-area left edge / left dock split / plugin panel), hover hit thickness settled at 12px. (c451b62, e58755c, c8743ec)
## [0.2.3] - 2026-10-22

This release ships the Pi Extension Market: browse, search and install pi extensions without leaving PF;
it also fixes markdown table narrow-column wrapping and revamps the input panel's MCP capsule.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
You can also download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New

- Pi Extension Market (040-2): a port of pi.dev's Package Catalog page — browse and search pi extensions on npm, sort by most downloads / recently updated / name, with paged browsing; the entry lives in the top-bar "Menu". (768da6e, 5f3f634, c16607a)

### Bug fixes

- Markdown tables in sessions could wrap long tokens in narrow columns: column widths were purely proportional with no minimum, so a wide column squeezed narrow ones until a number like 002068 broke into 00206 / 8; table columns now have a pixel floor (minimum width) plus a safety margin absorbing layout-vs-paint stepping differences. (7c4f13e, 53b3e65)

### Improvements

- Input-panel MCP capsule revamped: the "MCP" label is replaced by a server icon + enabled count (e.g. [2]), matching the extensions button; it stays visible even when the count is 0. (52ccd42)
## [0.2.2] - 2026-10-21

I'm quite fond of this release myself —
1. Added a Run action for runnable files in the file tree: bat/ps1/py/js scripts can now be launched right from the file context menu. Super handy, haha — PF has truly become my project manager.
2. Search has been greatly improved.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
You can also download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New

- Project search overhaul (083): file name + full-text content search, low-latency with no index. The results panel mirrors Zed: rounded file-header cards, group headers, right-aligned line numbers with dynamic column width, match highlight background; landing page for the empty state, focus on open, scrollbar added; the old search dialog is retired. (bb00f49, ca86852, f54db1d, afd6179, 6fcbe25, 37b8d89, 3c1beb7, 1cc44db, e9f3474, 7d4f788)
- Session search rebuild (013): a query panel sharing the file-search layout (search only, no replace); upgraded to full cross-project search — sessions from all projects are searchable, with results grouped per session showing the owning project and session name (absolute-time subtitles). (66c3832, 6c3fdfb, e68722c, fec5ffd, d60635e)
- File-tree context-menu Run (021): run script files in a new built-in terminal tab with one click. An extension recipe table covers exe/bat/ps1/js/py/sh; Python resolves via project venv → py.exe → PATH (skipping WindowsApps fake aliases), sh finds bash; menu items show the interpreter name and are greyed out with a reason when resolution fails. (2a8d285)
- Model picker, four fixes: menu widened 40px (model names no longer crowd the star); scrollbar appears when content overflows; ↑/↓ selection auto-scrolls into view; starred default model pinned to top. (295d149)
- The file-tree "search files" tooltip now shows a keybinding chip (Ctrl+L). (4d8de11)

### Bug fixes

- Renamed sessions reverted to their old sidebar title: rename entries were dropped by the 1MB tail-window scan (15MB sessions always hit; 4 of 8 renamed sessions on real machines). Name scanning now rides the streaming message-count scan, covering the entire session file, matching pi's own semantics. (d3cbc89)
- Editor: with terminal/search tabs still open, closing the last document tab now returns to the chat page instead of a blank placeholder. (d2c2258)
- Chat "scroll to bottom" floating button: ghost shadow removed and enlarged (32→36px) for easier clicking. (9124b14)

### Improvements

- The "auto-hide actions" toggle now also covers the two maximize buttons in the panel control bar and file-tree action bar. (e3831f7)
- Session panel search entry demoted to a small icon merged into the right-side button group, subject to auto-hide. (1b95258, d051780)
- Theme "厨房笔记" (Kitchen Notes) renamed to "秋叶" (Autumn Leaves). (af81ffc)
## [0.2.1] - 2026-10-20

This release focuses on crash fixes and performance:
the Chinese markdown editor "process vanishes instantly" crash is fixed;
crashes caused by typing `exit` in the terminal are gone;
the session send-queue system ships — "Queue / Steer" modes configurable while the agent runs;
memory usage optimizations;
and lag when opening very large file directories is fixed.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
A zip portable build is also available: download, unzip, double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New

- Session send-queue: messages sent while the agent is running no longer "always cut in line" — by default they enter a local queue and go out automatically when the current turn ends; the queue card sits above the input panel and supports drag-to-reorder, pencil recall-to-edit, "Send now" interrupt, and trash delete; sending is blocked while the buffer already holds a queued message; the stop button recalls queued messages too; ESC cancels the queue; WeChat remote sends go through the same funnel. Settings → Other adds "Send behavior while running" with two modes: Queue (default) / Steer. (aa5c4fc, 551fa2b, edc23ce, 8f6a1cf, 14e6059, 3367977)
- "Steer / Send now" now means interrupt: the current reply is aborted immediately and re-issued as a new instruction; the half-finished reply stays on screen and the new message continues with that context. (edc23ce)
- Infrequently used icons in the session / file-tree action bars auto-hide and reveal on hover; Settings → Interface adds an "Auto-hide icons" switch (on by default; turn it off to keep icons always visible, effective immediately). (98cbd72, 4bf8673)

### Bug fixes

- Chinese markdown editing killed the process instantly: the window vanished with no error while editing Chinese articles (three real-machine crashes in a row; autosave saved the content) — the vendored editor's tree-sitter highlight callback sliced raw bytes, and a dirty offset landing inside a 3-byte Han character panicked across an `extern "C"` boundary (cannot unwind → abort); the root cause was the IME composition update computing its selection base from the wrong end of the replaced range. Fixed with a char-boundary guard in the callback plus the corrected selection base. (6e9af0e)
- Interrupts while running: an interjection during thinking dragged the whole message screen into the lower half (interrupts now only retire the tail-follow anchor); pinned-to-top is now decided by "was it a real interrupt"; echoes no longer double-post; stray stream_cut fragments merge back into the old reply. (92ff894, 0343a22)
- The thinking-level capsule kept showing the old level after switching (on real machines it always showed high). (3ae6f31)
- Terminal: painting right after the terminal area shrank read stale row counts and crashed; a bare `exit` + Enter no longer kills the parent shell — it now closes the terminal tab. (faf8987, c4d0aa1)
- Image bubbles no longer show the `[Image: original …]` coordinate caption. (5947554)
- File tree froze when expanding a repo opened via a subdirectory: git status / numstat paths are now anchored to the repo root. (0eefea6)
- The context-usage popup is 40px wider (420 → 460), so the bottom three buttons no longer overflow in English. (2a73342)
- Extension detail status no longer prints raw update-check error strings; the "Extensions" settings nav item is back (it was hidden when the market page shipped). (bd21660, 6d26f83)
- Idle sends no longer wrongly enter the send queue; the "back to latest" button in the chat list no longer fails while tail-following. (b2a56a3, 6a1dfb1)

### Improvements

- Memory usage: decoded-bitmap cache entries are now evicted lazily (root fix for image-heavy long sessions where memory only grew); idle reclamation now retires runtime entities too. (1f66410, b655602)
- Completed Traditional Chinese / English translations for the model page and "Add Provider" texts. (2042423, 271b653, 2cb104a)
- Shortcuts page simplified: inline explanatory notes removed, leaving titles and keycaps. (af86124, 65fe2da)
- Removed the "Reset" button from the session content width setting. (d64e64e)
## [0.2.0] - 2026-10-18

This release focuses on: performance — the giant-session lag is fixed at its root (a 688-message session drops from O(turns) to O(viewport) per frame, composer typing no longer repaints the whole window per keystroke, and the send freeze is gone); three major features — session pinning, Pi extension update detection, and session auto-cleanup; free tab drag & drop on the topbar (Zed-style); and mid-session RPC stops are no longer silent.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip portable build, extract and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

**On 0.1.11 or later, the in-app updater works** (Settings → Check for updates). **If you are still on 0.1.10 or earlier, you must use the npm command above** (the old in-app updater is broken and cannot install new builds).

### New
- Session pinning (020): hover a session row for the pin slot, or use the pin button on the right-click card; pinned sessions form a group at the top (folder-bookmark header); the original project group filters by the pin list so entries never show twice. (c1f811f, d68112d, 42eaaf9, f652ad0)
- Pi extension update detection & updates (082): the extensions page detects available updates and updates all in one click; the detail card's [Update] button only appears when an update exists. (4fe2aeb, f3e860c, 02bb266)
- Session auto-cleanup (052): a day-based stepper in Settings → Other (0/5/…/100, default 0 = off); a background task moves expired sessions to the recycle bin. (609924e, d5451eb, 15799c7)
- Adjustable session content width: one content column for the message list and the composer capsule (capped at 1200 / step 20). (041bdee, a258cd0)
- Free tab drag & drop on the topbar (Zed pane parity): file tabs reorder freely (the pinned session-tab segment stays fixed); the tab strip follows the active tab; the tab area stretches to 20px left of the minimize button; drag ghosts carry file-type icons and grab-hand cursors. (4b6596a, 46497cc, ac3b2ef, b2a5996, 801db0a, c5a394d)
- Panic logs written to disk (diag): crashes leave evidence behind. (e06c777)
- All UI strings moved into the i18n tables: zero hardcoded strings across 26 files. (1702292)

### Fixes
- Giant-session lag fixed at the root: a 688-message session drops from O(turns) to O(viewport) per frame; composer typing removes the per-keystroke O(n) passes and redundant per-frame work and no longer repaints the whole window, with the input crash fixed; the send freeze (two O(session-size) scans on the main thread) is gone; input history capped. (89ac76e, 3b326ec, e06c777, 3540725)
- RPC: stopping a session mid-run is no longer silent — EOF now completes turn-final semantics and session events are parsed in full. (775150e)
- Single-semantics regression: current project ≡ the active session's project; removed a vestigial send-gate check. (ff29615, 12544df)
- Registered projects with zero sessions no longer create empty groups — no "no sessions" placeholder projects in the panel. (2d1a5c0)
- Root cause of "sticky" tab drags: non-unique tab element ids (ported from zed pane.rs). (258185a, bf58439)
- Shortcuts page restored to the centered index layout (2 groups, 9 entries) with its tab moved after "About"; a batch of acceptance rework on the new-session page (notification strip bottom-anchoring, divider, card layout, zero-width extension card deformation, etc.). (f85eb3a, 928763d, b8f962b, 3eef399, 4a3ef19, 294a712)
- Minimum window height relaxed to 600 (restore size and minimum size split into four constants). (1cfbd1b)
## [0.1.13] - 2026-10-17

This release focuses on: a reworked startup targeting — the app opens on the "most recently active project" and no longer fabricates project state; the "update handover pollutes the project registry with the payload directory" issue exposed by real-machine testing of 0.1.12 is fixed for good; a new "latte" theme; two hard bugs fixed (project-switch crash and duplicate queued sends); file-tree and dock state now survive restarts.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip portable build, extract and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

**On 0.1.11 or later, the in-app updater works** (Settings → Check for updates). **If you are still on 0.1.10 or earlier, you must use the npm command above** (the old in-app updater is broken and cannot install new builds).

### New
- New "latte" theme (Catppuccin Latte port, accent aligned to the Obsidian misty-violet #5F5FAB); nord-light removed; unknown theme names now fall back to the first registry theme instead of a blank screen. (479b0d2, 606359f, e3916de)
- File-tree state survives restarts: expand/collapse memory, Pin favorites view restored per project. (23a1f8a)
- Dock maximized state survives restarts: a maximized file tree / session list stays maximized after reopening. (038d5dc)
- Settings group-header master toggles get a "partially selected" intermediate state (skills / extensions / MCP). (f1ed223)

### Fixes
- Project-switch crash: Pin favorites follow the project switch, and gitignore matching no longer panics on non-prefix paths. (77aa69e)
- Duplicate queued sends eradicated: sends now go through prompt+streamingBehavior, so a stuck queue entry is never replayed. (37919a1)
- Startup targeting rework: the app opens on the "most recently active project" instead of the globally last session (cwd is a session attribute; the app never fabricates projects); root cause of "every startup lands in the payload directory" found during real-machine testing of 0.1.12 — the cwd inherited by the update handover polluted the project registry — is fixed. (8cb95b4, 81aff88, 0be0ae6, f02bbf8, 452c91a)
- Two dead switches on the skills page; SKILL.md frontmatter no longer grows an extra line on every write. (5944907)
- Skill paths no longer carry the Windows `\\?\` verbatim prefix. (8aff9a2)
- Navigation panel: flyout panel bottom edge aligns with the input panel baseline (no longer sticks to the window bottom when dragged down); flyout card area and summary bar background now match the function panel. (516371c, 3a03336)
## [0.1.12] - 2026-10-17

This release focuses on: the PF project registry (opened projects are registered automatically, zero-session projects show up in both panels); keyboard shortcuts fixes round 3 & 4 (consecutive Ctrl+←/→ switching, terminal no longer swallows the keys, window control buttons fixed); a batch of session bubble scroll and file-tree interaction fixes; no more stray terminal window on Windows startup.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip portable build, extract and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

**On 0.1.11 or later, the in-app updater works** (Settings → Check for updates): the new "versioned directory extraction + startup handover" chain took over in 0.1.11, and this release is its first real-machine upgrade target. **If you are still on 0.1.10 or earlier, you must use the npm command above** (the old in-app updater is broken and cannot install new builds).

### New
- PF project registry: opened projects are registered automatically (`~/.pi-flash/projects.json`); zero-session projects now appear in the function-panel project list and the session directory — projects no longer depend on having sessions to be visible. (ee82d0c)

### Fixes
- Shortcuts (082 rounds 3/4): Ctrl+←/→ reworked to the Zed Pane model — ancestor-context anchoring + focusable anchor, so consecutive switching no longer stalls; tab switching is now shell-exclusive (the terminal no longer swallows the keys, Markdown preview is keyboard-reachable); window control buttons (minimize/maximize/close) fixed (track_focus anchor moved down to content-main). (8af1b26, 16fdfba, 47cbfcd)
- Session scrolling batch: very tall user bubbles were unscrollable (gpui List wheel registration timing); scrolling inside a bubble to its edge no longer bleeds through and moves the session list in the same frame. (65d03ec, a238cb3)
- File tree batch: inline create/rename caret no longer blinks off (initial focus now goes through InputState::focus); newly created entries and the committed row scroll into view. (5dbb6e8, 8e92ec1)
- Windows startup no longer pops a stray terminal window. (3be6deb)
- Tools capsule menu now right-anchored, right edge flush with the button. (f96ca70)

### Improvements
- Deleting large directories in the file tree moved to a background thread (trash on background_spawn) — no more main-thread stalls. (ff89733)
- Settings → Interface: removed the "Markdown WYSIWYG" toggle. (2732556)
## [0.1.11] - 2026-10-17

This release focuses on: a reworked in-app update staging — versioned payload directory + startup handover (powershell swap removed), fixing the root cause of the 0.1.10 endless redownload loop; two new themes ("kitchen" and "pine"); faster session open and project switching; Ctrl+L global file search on the shortcuts page.

### Install & Update

```bash
npm install -g pi-flash@latest   # same command for first install and updates
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip portable build, extract and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

**In-app update is broken on 0.1.10 and earlier — please update via the npm command above (or re-download the zip)**: the updater shipped with those versions uses a flawed whole-directory swap and cannot install new builds (the 0.1.10 endless redownload loop was one symptom); only from 0.1.11 does the new "versioned directory extraction + startup handover" chain take over, and in-app updates work again from this release on. Zip portable users should likewise reinstall via npm or re-download the zip instead of relying on the old in-app updater.

### New
- In-app update rework: after download the payload is extracted into a versioned directory; at startup a self-verifying handover (directory name version must equal the process version, preventing spawn storms) launches the new build, and the powershell swap is gone entirely; the 0.1.10 endless redownload root cause (the swap racing into antivirus scanning) is fixed for good; machines upgrading from older builds clean up legacy leftovers at startup; extraction cost is paid once at install time, and stampless half-extracted payloads are removed; the real-machine update pipeline is scripted into tests (with three failure injections)
- Two new themes: "kitchen" (MiMo 014 cream-paper letterpress feel) and "pine" (Pine Forest Green port); kitchen moves to the front of the theme list, ayu-light removed — light themes back to one row of 5
- Shortcuts page: Ctrl+L global file search
- The compaction locked-state hint now shows a spinner up front

### Fixes
- Shortcuts page vertical centering actually works (centering moved up to the mc-body flex layer)
- Session toolbar icons 13→16 spec size, aligned with the left control bar small icons
- Detail cards / search popups no longer tick seconds (time_ago minimum granularity is now minutes)
- Turn-summary user lines no longer cut in half on the third line (line_clamp(3))
- Compaction locked-state hint gets a 12px left inset, aligned with the placeholder
- Pine accent toned down (2ecc40 → 29a83c)

### Improvements
- Deep session open-time optimization: leaf full-text reread and on-disk counting fully backgrounded
- Project-switch git refresh backgrounded: main thread 190-313ms → 106-126ms
## [0.1.10] - 2026-10-16

This release focuses on: the keyboard shortcuts system (082), file-tree Pin favorites and cross-project switching, drag-to-reorder project tabs, a consolidated usage panel; the npm shell now pre-fetches the real latest version before downloading the payload (registry mirror lag no longer ships old versions); built-in pi upgraded to 1.3.0. If you are still on ≤ 0.1.8, please reinstall via npm or the zip — the in-app update chain has been fixed since 0.1.9.

- **Shortcuts (082)**: Alt+1 / Alt+2 maximize the left/right sub-panel; Ctrl+←/→ switch to the adjacent tab; F2 renames files in the file tree; a new "Shortcuts" settings page lists every binding in a centered index layout
- **File tree**: Pin favorites — toolbar button + right-click pin/unpin, favorites as a standalone view, persisted per project; project dropdown in the title for cross-project switching (↑↓/Enter keyboard navigable); activating a file tab syncs the tree to that project
- **Project drag & drop**: drag-to-reorder project tabs (order persisted; tabs collapse while dragging); hand-grab cursors drawn in-house (vendored gpui now implements Windows OpenHand/ClosedHand)
- **Usage panel**: system prompt / session tools entries moved into the panel (equally spaced with compact on one row); the compact button gets a double-arrow icon with tri-state coloring
- **Other features**: session summary bar now shows four icon+count stats (messages/user/assistant/tools); new "session directory" toolbar button (opens the project's session group in Explorer); Enter is the only send key and all sends go through the queue; "free only" filter for the model list; click Markdown preview to return to editing; bolder, faster-blinking editor caret
- **Auto-update chain**: the npm shell now resolves the true latest version from the GitHub Releases API before building payload URLs — mirror lag behind the shell version no longer installs outdated payloads; end-to-end pipeline tests for the updater are now part of the regular gates (every 0.1.6/0.1.8 incident is pinned; no more relying on real users as the test bench)
- **Built-in pi 1.2.0 → 1.3.0**: wire protocol verified byte-for-byte; behavior changes recorded in pi-rpc.md (model switch drops other-model thinking, resume keeps tools, two tool-arg parsing fixes, wider retry list)
- **Fixes**: editor jumping to the bottom when clicking a visible line; file tabs keep a stable open order (MRU reordering removed); pending_echoes no longer accumulates (64-entry dead-letter cap); usage-panel cache hit rate display ×100 corrected (97.2% showed as 1.0%); shortcut page modifier keycap colors fixed (swapped mix_rgb args); project/session context cards widened to 338px with full path wrapping, delete consolidated into the detail card
## [0.1.9] - 2026-10-15

The ask_user_question full-survey card lands; in-app updates get the swap dead-loop fix and faster extraction; the WeChat bridge no longer auto-starts (pre-pluginization).

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

**On ≤ 0.1.8, prefer the npm command above or a fresh zip download this time**: the staging/extraction code that runs during an in-app update belongs to the OLD build (the fixes ship in this one); the command-line/zip path bypasses that entirely. From 0.1.9 on, in-app updates run the new logic.

### New
- ask_user_question survey card: multi-question surveys from the agent now render as one tabbed card — switch tabs freely (custom answers follow along), answered questions go ●→✓, confirm is gated by [n/]N (grey until complete), with a Tab/Enter/number/Esc keyboard model and an × in the corner to cancel the whole survey; a selected single-choice option with a preview upgrades to a side preview pane, and custom answers to single-choice go back as plain text. Confirming auto-answers the queued requests silently and clears itself when the stream ends. (e5fd391, 277fcab, b8fc012, bc03faf, 6a065b0, 8fb285f)

### Bug fixes
- Update staging dead loop (observed on 0.1.8): clicking "restart to update" flashed console windows forever without starting — when the swap was blocked by orphaned processes the staging marker survived, so the relaunched old build saw a valid staged update and started another round; the swap now clears this app's orphaned sidecars first and consumes the marker on failure (retried on next launch), crash-recovery semantics unchanged. (6126664)
- Context usage popup cache-hit rate displayed ×100 (97.2% showed as 1.0%). (a00be40)

### Improvements
- In-app update experience: after download completes the pill switches to "Extracting & installing…" (no more frozen-looking wait); extraction is now parallel — the same package measured 26.9s → 10.1s. (02cd7a1)
- The WeChat bridge no longer auto-starts with the app (the "another poller holds the lock" error on multi-instance is gone), as a prelude to pluginization; see module doc 060 in the repo for how to re-enable. (b1b5ac0)
## [0.1.8] - 2026-10-15

Text selection & copy in the message area and drag-and-drop moves in the file tree land, plus a batch of interaction fixes around composer scrolling, the session scroll area and in-place file renaming.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Message text selection (phase 1): finalized agent message blocks now render through TextView with mouse selection & copy, plus a right-click Copy menu; clickable file paths get link styling (link color + underline, visible on light themes); a batch of table rendering fixes (column widths weighted by display width, column drift, in-cell wrapping, bold headers). (eea59ce, dfa56dd, ef2d66c, 2b075ba, b013e6d, 585c594, 08d7051, 9c0bee6, 144fdd7)
- File tree drag-and-drop moves: drag a file/folder onto a target folder to move it; hovering a collapsed folder auto-expands it after 500ms (ported from Zed's project_panel DnD). (e695eab)
- Settings' document-font sizes gain 16/18/20/22 (other slots stay 15/16/17/18); all font-size slots now clamp to 10–30. (907a8b7)

### Bug fixes
- Composer multi-line cursor-movement jitter: in short viewports the scroll position flip-flopped on every keypress and the line count alternated 3↔4 (the vendor scroll_to top/bottom safe areas overlapped and never converged); also fixes the first line being clipped out of view when the cursor sits on the bottom line. (79910c6)
- Session scroll wheel failure: with short content a small scroll jumped straight to the bottom and the scroll margin collapsed to zero; the wheel now only pauses the bottom-pinning — scrolling back to the bottom re-arms follow, and reading history no longer gets dragged along by streaming output. (386896b)
- New sessions created inside a collapsed project group vanished: binding a session now auto-expands its group (fork and WeChat-created sessions take the same path). (26057ea)
- Four in-place file-rename visual fixes: 1px jitter (the row border is now always mounted as a transparent placeholder), the text jumping up 1px, the font/size changing mid-rename (follows the panel font slot), and the text being indented 4px too far. (b0b6224, b686892, fec33d0, 08f1c31, 09a8437)
- The editor body font now follows the settings' document-font slot (was hardcoded JetBrains Mono); line height aligns with Zed's Comfortable (1.618, was a fixed 1.25rem — too dense). (d5eddae, 0323612)

### Improvements
- The session-row detail card is now summoned by right-click: the hover auto-popup mechanism was removed entirely (the interaction couldn't be smoothed out — owner's call); right-click opens the card, clicking outside dismisses it, and the card never sits under the cursor. (64ab3f4)
- The composer plug (extensions) icon went 13→16 (the standard middle size). (0a1dd18, 2d3a36e)
## [0.1.7] - 2026-10-15

The left dock becomes an integrated sessions + file-tree panel (draggable divider, mutually-collapsing maximize), the composer gains a right-click menu; a self-swap fix ends the update dead loop for zip / direct-launch users; dot files are visible in the file tree by default; a batch of file-search and icon-alignment fixes.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Integrated left dock: sessions (top) + file tree (bottom) in one panel — drag the divider to resize (double-click resets, ratio persisted), a single maximize button collapses the other side; the session control bar is three-left two-right (Projects / Sessions / Search + list toggle / maximize), and the status bar keeps a single "Projects" tab. The project-row hover buttons come along: the trash can opens the delete confirmation directly, + becomes a compact new-session entry (the ⋯ menu is gone). (b864750, 6391e36, 57207f6)
- Composer right-click menu: undo / redo / select all + cut / copy / paste / delete (pasted images are attachment-ized first, same path as Ctrl+V; no shortcut column — the system handles those). (4046977)

### Bug fixes
- Update staging dead loop (observed on 0.1.6): users who double-click the payload exe directly, or run the zip build, could never apply a downloaded update ("Please restart to switch to x.x.x" forever) — the exe now self-swaps: on launch it detects a fresh staging mark, swaps it in and starts the new build; the "download complete" notice is now clickable to restart into the update immediately, so an update completes under every launch method. (e6a0d15)
- Dot files visible in the file tree: .gitignore / .beads and friends were hidden by a "dot-prefixed means hidden" rule mislabeled as Zed semantics; now only Zed's default scan exclusions (.git / .DS_Store etc.) stay out of the tree, gitignored entries still render dimmed. (ba65eb6)
- File-search panel batch: fixed the broken row file icons (asset path was double-prefixed); the panel widens to 700 (92% in small windows), row content aligns with the input text, over-long paths wrap, and the alignment baseline moved to the input box's left edge. (15c9fba, d0a7916, f5e1af1)
- Project-row hover button column alignment: the 10px double-inset that shifted the whole group left is offset back — trash ↔ list-toggle and new-session ↔ maximize now share x per column. (b516dfa)

### Improvements
- Icon & chrome alignment batch (owner-decided): removed icon_hover's +2px draw inflation (the root cause of "icons look random" — same nominal size painted 2px larger than icon()), all sites back to the design-spec size tiers; the control bar's right pair aligns column-wise with the file-tree action bar (26×26 / 2 gap); the "Sessions" icon gets an 18→19 optical compensation; the status-bar settings button / projects tab move up to the large icon tier; the project-row path hover bar is turned off. (ed419c0, 8ec6754, edf5267, 9257cd5)
## [0.1.6] - 2026-10-14

An editor open-capability batch: images open directly, legacy encodings like GBK/UTF-16 open and save; a tab context menu and a changelog entry point; fixes for frozen large single-line files and CJK crashes; scrolling feel aligned with Zed.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Images open directly: the open route sniffs file headers (previously any file containing NUL bytes went gray-screen, so png and friends never got rendered); png/jpg/gif/webp/bmp etc. render in an image tab, and with tiff/ico/pnm added the set matches Zed's eight formats; svg opens as source (preview stays a separate action for later). (f8046cd, b8ba388)
- Legacy encodings open and save: opening text now runs an encoding-detection pipeline (BOM / UTF-16 NUL distribution / chardetng sniffing + magic header table, ported line-by-line from Zed's file_content), so GBK and UTF-16LE files like .reg open, and saving writes back in the original encoding, round-trip-safe. (f8046cd)
- Tab context menu: Close / Close Others / Close Left / Close Right / Close All (same as Zed); batch-closing folds multiple dirty files into a single confirmation (Save & Close / Close Without Saving applies to the whole batch); the first session tab can never be closed. (11331e6)
- Click the version number on the new-session page to open the changelog: the dimmed idle version label is clickable — it reads the local cache first and fetches by tag if missing; a failed fetch now times out at 15s and shows "暂时无法连接 GitHub" (can't reach GitHub right now), and clicking again retries, instead of waiting 30s and landing on a misleading "no changelog". (e423e6b, 4a480f6)

### Bug fixes
- Large single-line files froze: opening minified frontend bundles (e.g. echarts.min.js, a 940k-character last line) froze for minutes per frame — syntax highlighting and text shaping are now clipped to the viewport byte window, back to milliseconds. (1d30077)
- Crashes and misplaced highlights on CJK files: after viewport clipping, style spans no longer covered the whole visible text, so files containing Chinese were sliced mid-multibyte-character and crashed outright (0xc0000409), while ASCII files got silently misaligned highlights — default-style fillers before and after the window restore the tiling invariant. (17138f2)
- Markdown soft-wrap regression: turning WYSIWYG off used to drag soft-wrap down with it; the two are decoupled and source editing wraps again (consistent with the preview state). (b654ae8)
- First-launch-after-update popup accounting: dev/smoke builds no longer write last_seen — previously a single run polluted the ledger and swallowed the real update's first-launch popup. (dab6fe7)

### Improvements
- Scrolling feel aligned with Zed: per-frame tree-sitter re-queries and per-capture heap allocations inside the viewport are gone (verified equal by a differential test), the double frame per wheel tick is eliminated, and line heights snap to whole device pixels (fixing sub-pixel shimmer at 1.5× scaling); app-side overhead for large-file scrolling is essentially zero. (35836ff)
## [0.1.5] - 2026-10-13

In-app updates gain mirror failover and a download percentage, the context usage popup gets a redesign, plus a batch of chrome alignment tweaks.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- In-app update mirror failover: payload downloads speed-test the direct connection (abandoned after a 3s average below 128KB/s) and walk through mirrors until one hits; checksums are pinned to the official hash over a direct connection to prevent cross-packed downloads. `PI_FLASH_MIRROR` / `PI_FLASH_MIRRORS` share the installer's rules. (6734db6)
- In-app update download percentage: the version slot now refreshes in place with NN% (omitted when the server sends no content-length). (8e82205)
- Context usage popup redesign: a title line (used / window · %) with an accent progress bar, a per-category breakdown row (7-bucket estimate, descending color dots) and the cache-hit rate, in a 420px two-column grid with thousand-separated token counts. (bf03158, c17247c, 6b6c827, a618b1c)

### Bug fixes
- Phantom keybinding hints: the tooltips for Ctrl+P / N / K could show fake keys like Win+P (gpui's cmd is a platform modifier); the cmd-* twin bindings were removed. (d63039e)

### Improvements
- A batch of chrome alignment (owner-decided): topbar and statusbar are now equal height at 40px (window control buttons follow at 42×40); bar tabs fit the bar height; the statusbar settings button's right edge aligns with the list right line and the first tab card's left edge sits on the icon alignment line; the icon alignment line collapses into a single token (11→12px); composer right-group button spacing matches the left group (15px). (d2760c5, c100b22, 61981c5, 418512c, d00de94, e015300, 189008a)
## [0.1.4] - 2026-10-13

A UI polish batch: bundled pi upgraded to 1.2.0, global shortcuts and keybinding hints, a set of completion-menu / cross-project fixes, and several owner-decided UI tweaks.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Global shortcuts: Ctrl+P open project, Ctrl+N new session, Ctrl+K search sessions — available anywhere in the app. (ec16a1e)
- Keybinding hints: sidebar header and project-row buttons now have tooltips with a keybinding chip that follows rebinds automatically; tooltip delay shortened to 350ms. (ec16a1e, 670869a, c55c993)
- Binary file handling: unparseable files open a tab with a gray page showing the detected type plus an "open with default app" fallback (Zed-style). (25e9965)
- Markdown WYSIWYG toggle: new switch on the Settings > Interface page, off by default. (bcb8e04)
- Session rename box upgraded: three auto-growing lines, selects all on open with the cursor anchored at the start, so typing replaces the whole name. (04cbbb2)

### Bug fixes
- @ / slash completion menu: menu items were not clickable (clicking did nothing and the raw query was sent, losing the directory prefix), and Enter accepted item 0 regardless of the selection. Both fixed. (7913e03, 3fe693c)
- Cross-project session switching: opening a session from another project left the file tree / changes panel on the previous project (empty tree, wrong changes); ghost-tab clicks and the automation entry are covered too. (5d708ff, 1e46aaa)
- Session rename box opened blank (text scrolled horizontally off-screen); the first frame now shows the full text selected. (72e0dfc)
- About page author name went missing (a call site dropped in the semantic-key migration). (63516a3)

### Improvements
- Bundled pi upgraded from 1.1.0 to 1.2.0, with all protocol review points passing. (3695715)
- Panels decoupled from the content area: switching the left dock no longer swaps the content view — switching to the file tree on a chat page no longer replaces the conversation with a document. (a7eca88)
- A batch of UI tweaks (owner-decided): composer extensions button becomes a plug icon + [n] count; dock collapse button aligned with the list icon line; terminal icon unified to the boxed style; "more" icon switched to a bare lucide ellipsis; eye/search toolbar buttons brought up to spec; v5 wordmark enlarged and the welcome logo +20%. (1a2121a, b7e7a71, 0583b77, 7c2024b, 9c03115, 3d3b656, dd985f6, f84e8c5, 91c51d0, c0ab7fa)
## [0.1.3] - 2026-10-13

Instant sidebar feedback + a faster download path: ghost tabs appear the moment you send, and slow downloads switch mirrors automatically.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Sidebar ghost tabs: the moment a new session's first message is sent, a tab appears in the sidebar immediately (spinner + first-line preview) and turns into the real tab once the session file lands; rejected messages, dead processes or no session file remove the placeholder instead of leaving a tab that never becomes real. (5914900)
- Download speed-test with automatic mirror fallback: payload downloads for install/update measure the direct connection and switch through the gh-proxy.com / ghfast.top / ghproxy.net mirrors when slow; the download line refreshes percentage and speed in place, with a 30s no-activity timeout. `PI_FLASH_MIRROR` still pins a single source. (8b2048e)

### Bug fixes
- Startup restore: closing the app without sending anything no longer loses the last session (the "phantom path" — pi reporting the session file during construction before it exists on disk — is no longer bound). (5914900)

### Improvements
- Download residue cleanup: partial downloads (payload.tmp-* / update.tmp-*) are removed on launch and before downloads based on whether the owning process is alive; stale leftovers are always cleaned. Checksums come from the official source over a direct connection while the zip goes through mirrors, preventing cross-packed downloads. (8b2048e)
## [0.1.2] - 2026-10-12

A terminal & file-editing fix batch: copy/paste entries for the terminal, a set of field-reported UI fixes, and HTML files now open as source in the editor.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19.
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.
Windows x64 only.

### New
- Terminal copy/paste entries: a context menu (copy / paste / select all) plus Windows-style keys — Ctrl+C copies when there is a selection (still sends ^C interrupt without one), Ctrl+Shift+C / Ctrl+Insert to copy, Shift+Insert to paste, Ctrl+Shift+A to select all. (9daa12c)
- Terminal selection: double-click selects a word, triple-click a whole (logical) line, and dragging past the terminal edge auto-scrolls. (1c68a5b)
- Terminal editing with a selection: Backspace / Delete removes the whole selection at once, and pasting replaces it. (3afb8a3)
- New "auto-collapse after" setting: 1 / 3 / 7-day options; project groups inactive beyond the threshold start collapsed. (e03659e)

### Bug fixes
- Terminal: with multiple terminals open, switching tabs no longer sends keystrokes to the background terminal; clicking a tab focuses it, no extra click on the terminal needed. (80ede11)
- Terminal: "Open in terminal" no longer switches the left dock to the file tree; a project can have multiple terminals instead of jumping to the existing one. (73173bd)
- Sessions: switching to or creating a session brings the content area back to the chat view instead of staying on a terminal / file tab. (badaed6)
- Sessions: a new session appears in the sidebar as soon as its first message is sent, not after the whole turn finishes. (23506b7)
- Sessions: tightened end-of-turn notification dots — an errored turn no longer shows the "completed" blue dot, and a single tool error no longer marks the whole turn red. (faee211)
- Session list: titles showing "(empty)" — when a long system-prompt line or a huge paste pushed the first user message out of the index, the first 50 characters are now recovered as the preview. (fff7f8a)
- Sessions: during the auto-retry backoff window (2–8s) the UI wrongly showed idle; it now stays "running" and the status line reports "error, retrying in Ns (attempt x/y)". (0747542)
- Markdown rendering: inline `code`, bold and links inside list items were dropped entirely (only punctuation remained). (cd7528c)
- Editor: syntax highlighting for large HTML files (an 118KB design file in testing) went from ~8s per frame to smooth. (382ab0b)
- Images: result / large image previews scale proportionally, no more vertical padding. (05317a0)
- Settings: the "show thinking" description showed Chinese on Traditional Chinese / English UI. (0f50b2c)
- Project card: clicking outside the card during rename now cancels it instead of forcing a rename. (2bc46de)
- The taskbar icon had a ring of padding around it; the .ico was regenerated full-bleed at all nine sizes. (7ad6c63)

### Improvements
- HTML files now open as source in the editor (syntax highlighting, editable, autosave), with "Open in browser" kept as the first action in the context menu. (8fd3bcf, e3e3dd5)
- The completion sound is now an original warm marimba two-tone (A4→E5). (4cba884)
- New i18n missing-translation guard: UI copy without a Traditional Chinese / English translation now fails tests instead of silently falling back to Chinese. (ed2e126)

## [0.1.1] - 2026-10-12

First official public release of pi-flash: a fast pi coding agent desktop client built with Rust + GPUI.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19. 
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.

### New
- Agent sessions
- File management and editing
- Pi configuration: models / skills / extensions / MCP
- Other settings

### Bug fixes
- The npm package installs correctly: the thin shell fetches the payload from the GitHub Release by its own version and verifies SHA-256
## [0.1.0] - 2026-10-12

First official public release of pi-flash: a fast pi coding agent desktop client built with Rust + GPUI.

### Install & Update

```bash
npm install -g pi-flash@latest   # first install; re-run the same command to update
pi-flash
```

Requires Node.js ≥ 22.19. 
Or download the zip, unzip it and double-click `pi-flash.exe` — no Node needed.

### New
- Agent sessions
- File management and editing
- Pi configuration: models / skills / extensions / MCP
- Other settings
