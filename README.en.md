# MouseKeyAssistant (键鼠精灵)

[中文](README.md) | **English**

A small Windows 10/11 x64 desktop utility that does exactly two things:

1. **Auto-clicker** — clicks the left / middle / right mouse button at the current cursor position at a configurable interval.
2. **Input recorder & player** — records mouse and keyboard actions *only inside the one window you select*, saves them to `.mka`, replays them at a chosen speed and loop count, and can "compile" a recording into a standalone player EXE that needs neither this program nor a Rust toolchain.

Current version: **v1.0.0** (finalized 2026-12-14). Features, scheduling accuracy, the standalone player and the UI have all been accepted, and every item on the test checklist was verified on a clean Windows virtual machine.

**Download**: grab `MouseKeyAssistant_v1.0.0_x64.zip` from the [Releases](../../releases) page, unzip and double-click `MouseKeyAssistant.exe`. No installer needed.

**License**: GPL-3.0-only (see `LICENSE`). Build instructions in section 9; `tools/release.ps1` produces a distributable build in one go.

Offline, portable, runs with normal user privileges. No account, no telemetry, no driver, no silent background recording, no autostart, no script execution, no cloud sync, no arbitrary-code plugins.

---

## Screenshots

| Auto-clicker | Recorder |
|---|---|
| ![Auto-clicker](docs/screenshots/01-clicker.png) | ![Recorder](docs/screenshots/02-recorder.png) |

Standalone player exported by "Compile" (runs without the main program):

![Standalone player](docs/screenshots/03-player.png)

---

## 1. Requirements

| Item | Requirement |
|---|---|
| OS | Windows 10 / 11 x64 (build target `x86_64-pc-windows-msvc`) |
| Runtime | None (no VC++ redistributable, no WebView2, no Qt) |
| Privileges | Normal user. If the target window runs elevated, Windows blocks input injection from a lower-privilege process (UIPI); start this program with the same privileges in that case |
| Display | 100%–200% DPI scaling and multiple monitors (including negative coordinates when a secondary display sits to the left) |

---

## 2. Quick start

```
F6               start / stop clicking
F8               start / stop recording (hotkey start targets the current foreground window)
F9               start / stop playback
Ctrl+Alt+F11     emergency stop (cancels any task immediately and releases keys)
```

1. **Clicking**: pick button and mode → click "Start clicking · F6" (a 2-second cancellable countdown lets you move the pointer away) → press F6 or "Stop" to finish. Pressing F6 directly starts immediately.
2. **Recording**: "Select window" first (bring the target to the foreground within 3 seconds) → click "Record · F8" or press F8 → operate inside the target window → press F8 again to stop. Stopping only produces an in-memory document; nothing is written to disk automatically.
3. **Saving**: click "Save" (choose a path the first time, then it saves in place) or "Save as". A `*` next to the file name means unsaved changes.
4. **Playback**: set speed and loop count → click "Play · F9" or press F9. Before playing, the program confirms the target window is in the foreground.
5. **Compiling**: open a document with the release build → "Compile" → choose output path, speed, count, play/stop hotkeys → "Start compiling". The result is a single EXE; double-clicking it only opens the player and **never runs the macro automatically**.

---

## 3. UI

A single main window, roughly 760×560 logical pixels, two tabs, and an always-visible bottom status bar (state, hotkeys, emergency stop, stop). Switching tabs never stops a running task, and the running state stays visible.

- Light / dark follows the system theme; system Chinese fonts; every state is also described in words, never by colour alone.
- Tab navigation, window resizing and high DPI are supported.
- While recording, the toolbar shows a blinking red dot, and the notice bar names the recording target.

### Clicker parameters

| Mode | Interval | Theoretical rate |
|---|---|---|
| Efficient | 0.100 s | 10 clicks/s |
| Turbo | 0.010 s | 100 clicks/s |
| Custom | 0.001–3600.000 s, up to 3 decimals | `1000 / interval_ms` |

- The interval is defined as **the time between the start of two consecutive clicks**.
- Custom values are entered as text and parsed as fixed-point decimal milliseconds; empty, zero, negative, non-finite, out-of-range and over-precision values are all rejected at start with the reason shown next to the field — values are never silently changed.
- 1 ms can be configured, but the program does not promise 1000 actual clicks per second (system and target throughput limit that).
- Clicks follow the current cursor position rather than locking coordinates; clicks are skipped while the pointer is over this program's own window.
- F6 works while the window is minimised; holding the hotkey does not toggle repeatedly (`MOD_NOREPEAT` is used).

---

## 4. Hotkeys

| Action | Default |
|---|---|
| Toggle clicking | F6 |
| Toggle recording | F8 |
| Toggle playback | F9 |
| Emergency stop | Ctrl+Alt+F11 |

Rules:

- Only function keys or combinations that include a modifier are accepted; **bare letters/digits are rejected** (they would swallow normal typing).
- **F12 is reserved for debuggers** and cannot be used.
- Changing hotkeys registers the whole set first; if any registration fails the entire set rolls back to the previous one, and only a successful set is written to the settings file.
- All hotkeys are unregistered on exit.
- Tasks are not started unless a valid emergency-stop hotkey exists (the program explains why instead of silently disabling it).

---

## 5. `.mka` file format

UTF-8 JSON, editable by hand. Example (1 second, one left click, 800 ms of trailing wait):

```json
{
  "version": 1,
  "name": "left click test",
  "duration_us": 1000000,
  "client": {"width_px": 800, "height_px": 600, "dpi": 96},
  "desktop": {"x": 0, "y": 0, "width_px": 1920, "height_px": 1080},
  "events": [
    {"t_us": 0, "kind": "move", "x": 240, "y": 160},
    {"t_us": 120000, "kind": "button_down", "button": "left", "x": 240, "y": 160},
    {"t_us": 200000, "kind": "button_up", "button": "left", "x": 240, "y": 160}
  ]
}
```

| `kind` | Other fields |
|---|---|
| `move` | `x, y` (client-area physical pixels) |
| `button_down` / `button_up` | `button`: `left` / `middle` / `right`, plus `x, y` |
| `wheel` | `axis`: `vertical` / `horizontal`, `delta` signed raw amount, plus `x, y` |
| `key_down` / `key_up` | `scan_code`, `extended`; `key_down` also carries `repeat` for auto-repeat. **Decoded text is never stored** |

Validation order (any failure rejects the file with a reason and an event index):

1. file size ≤ 64 MiB;
2. version, fields, enum whitelist (undefined fields — including any script field — are rejected outright);
3. at most 500,000 events, total duration ≤ 24 hours;
4. timestamps non-decreasing and within the total duration;
5. sane client size/DPI, coordinates inside the client area, press/release pairing, valid auto-repeat markers;
6. no conflict with the currently registered control hotkeys.

Saving is atomic: a temporary file in the same directory is written, flushed, then swapped in. On failure the old file stays untouched. Settings live in `%LOCALAPPDATA%\MouseKeyAssistant\settings.json` (a corrupt file is preserved as a copy and defaults are loaded).

---

## 6. Speed and looping

- Speed is a fraction `p/q`: `0.5×` = `1/2`, `1×` = `1/1`, `2×` = `2/1`, `100×` = `100/1`. Presets are 0.5× / 1× / 2× / 100×; custom is an **integer from 1 to 100**.
- For round `k` (zero-based) the scheduled offset of event `t` is `floor((k * duration_us + t) * q / p)` microseconds, computed with 128-bit intermediates; equal timestamps keep array order.
- With looping off the macro runs once; with it on you can set 1–99999 9 total plays (the first round counts), or enable infinite looping (the count field is then disabled).
- Empty documents and zero-length documents refuse to play.
- 100× only scales the timeline; it does not guarantee the target application can consume input that fast.
- When far behind schedule the player never reorders events or drops keys — it stretches the actual duration and says so in the UI. Infinite loops that would wait almost zero time get a minimum interval to avoid a busy loop.

---

## 7. "Compile" = export a standalone player EXE

- Produces one Windows x64 EXE containing the playback engine, the macro data and the chosen playback configuration (speed, count/infinite, play and stop hotkeys).
- **Does not need** the main program, an external `.mka`, a Rust toolchain or a network connection.
- Double-clicking only opens the player UI (title, summary, target selection, start/stop) and **never executes the macro automatically**.
- Export flow: copy the fixed template → write PE resources → read back and verify (identical content and successful decode) → replace the destination. A failure in any step leaves existing files intact.
- Payload format: magic `MKAPKG` + version + length + CRC32 checksum + JSON payload. The checksum only detects corruption; it is **not** a trusted signature.
- Writing resources changes the file, so **the exported EXE does not inherit the template's digital signature**; sign the exported file afterwards if you need one. Unsigned files may trigger SmartScreen.
- The player registers only two hotkeys: play and emergency stop. If they are taken (for example by the main program) it reports the conflict, falls back to `Ctrl+Alt+F9` / `Ctrl+Alt+F10`, and shows the **actually registered** keys in the UI. Playback cannot start when the emergency stop failed to register.
- Clicking "Start playing" enters a 3-second countdown (switch to the target window); after it the foreground window and size are checked again before playing really starts. Starting via the play hotkey requires the target to be in the foreground already.

---

## 8. Scope and known limits

- Recording happens **only inside the single foreground window you explicitly select**; losing focus, closing the target, or entering a sensitive input stops recording immediately and keeps the verified part.
- Sensitive-input detection is a **whitelist with denial by default**: standard Win32 password fields (`ES_PASSWORD`) are recognised reliably; known non-text controls (buttons, lists, static text…) and plain text controls record normally; **any control that cannot be classified reliably stops keyboard recording with a notice**. The trade-off is that some custom-drawn UIs (games, self-drawn inputs in web wrappers) cannot record the keyboard — that is intentional, protection is not lowered for compatibility.
- Clicks and wheel events that happen **outside** the target client area are dropped, and the program reports how many were ignored when recording stops (moves are clamped to the edge and never turned into clicks), so a replay cannot hit neighbouring controls.
- No whole-desktop silent capture, no password logging, no clipboard access.
- Only the raw timeline is stored: no text recognition, no merging of discrete keys or wheel steps; consecutive moves are merged within a bound (at most one point every 4 ms, key boundary coordinates always kept).
- Identical text across keyboard layouts or IMEs is not guaranteed; `scan_code` replays physical keys.
- Playback requires the target client size and DPI to match the recording, otherwise it refuses (to avoid clicking elsewhere). Moving the window is fine — coordinates are translated once using the current client origin.
- A recording may reproduce ordinary typing; review the content before saving or exporting.
- If the target runs elevated, this normal-privilege program cannot inject input into it.

---

## 9. Build

Toolchain: Rust stable (verified with 1.100.1, Edition 2024) plus the MSVC compiler and Windows SDK (`x86_64-pc-windows-msvc`).

```powershell
rustc -Vv
cargo -V
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -p mka-app --locked
```

Release (build the player first, then build the main program with the template as input, then produce `dist/`):

```powershell
pwsh -NoProfile -File ./tools/release.ps1
```

Artifacts:

```
dist/MouseKeyAssistant.exe     main program (player template embedded)
dist/示例.mka                  sample recording (1 second, one left click)
dist/示例播放器.exe            standalone player exported by the release build (2×, 3 plays)
```

Command-line helpers (used by the release script; ordinary users can ignore them):

```powershell
dist/MouseKeyAssistant.exe --export <input.mka> <output.exe> [--speed 2/1] [--count 3] [--infinite]
dist/MouseKeyAssistant.exe --inspect <player.exe>
```

A plain development build has no player template, so "Compile" is disabled with an explanation; a release build without a template fails outright instead of producing something that only looks usable.

---

## 9.5 UI and theme

- Compact desktop layout: 760×560 client area by default, 720×520 minimum, persistent bottom bar, emergency stop always visible.
- Theme: "Follow system / Light / Dark", persisted as `theme` (0/1/2) in `settings.json`; older configs stay compatible (out-of-range falls back to 0).
- The status dot only expresses task state (idle = green, running = blue) while notices carry their own severity, so "idle with a red dot" cannot happen.
- Dark mode is driven by the Slint palette, so inputs, combos, lists and checkboxes switch together. "Follow system" takes the colour scheme read at startup; changing the system theme while running needs a restart.
- The standalone player follows the system theme, reads only its own macro data and never touches the main program's private settings.
- The application icon (green tile with a white mouse and keyboard) is embedded in the EXE and used for the title bar and taskbar.

## 10. Test hooks (not present in release builds)

**Both release binaries (the main `MouseKeyAssistant.exe` and any exported player) contain no test-hook code at all** — the variable names cannot even be found by scanning the binaries. Target protection, sensitive-input protection and recording filters cannot be bypassed in release builds.

Only a separately built acceptance binary (`cargo build --features test-hooks`) honours these variables:

| Variable | Effect | Why acceptance-only |
|---|---|---|
| `MKA_DEBUG_LOG=<path>` | writes engine/hook lifecycle and event logs | release builds should not write extra files |
| `MKA_RECORD_INJECTED=1` | also records synthesized input | required by automated acceptance; normally it would pick up simulated input from other tools |
| `MKA_SKIP_TARGET_CHECK=1` | skips foreground/sensitive-input checks (window existence and size still checked) | weakens protection, only allowed in isolated offline tests |

The main window's minimum size is 720×520 logical pixels (initial 760×560); shrinking it never clips controls.

## 11. License and attribution

- This project is released as **GPL-3.0-only**; the full text is in `LICENSE`.
- The UI uses **Slint** (1.19.1). Slint is triple-licensed and this project takes its **GPLv3** path, which matches our GPL-3.0 license; redistribution (including the standalone player EXE produced by "Compile") therefore has to follow GPL-3.0.
- Both the main program and the player display **Powered by Slint · https://slint.dev** so the UI toolkit is easy to identify.
- If you need a **closed-source distribution**, obtain a Slint commercial license (or use the Slint Royalty-free license and comply with its attribution and device-count terms).
- Other dependencies and licenses are listed in `THIRD_PARTY_NOTICES.md`.

---

## 12. Troubleshooting

| Symptom | Cause and fix |
|---|---|
| F6/F8/F9 do nothing | The hotkey is taken by another program (registration failure is reported). Pick another function key: Settings → change → Apply |
| "Global hotkeys could not start" | The hotkey thread failed or every key is taken; the buttons still work |
| Clicks have no effect | The target runs elevated → start this program with the same privileges; or the pointer is over this program's window (clicks are skipped automatically) |
| Recording stops immediately | The target window lost focus or was closed, or focus is in a password field / an input control that cannot be classified |
| Playback refuses to start | The target client size or DPI differs from the recording; restore the window size or record again |
| The compile button is greyed out | A development build has no embedded player template; build with `tools/release.ps1` |
| The exported EXE is blocked by SmartScreen | Normal for unsigned files; a proper code-signing certificate is required |
