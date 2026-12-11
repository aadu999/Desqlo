# Task: Fullscreen Easy Monitor Switcher (`web/`)

**Target Workspace:** `/home/adarsh/Work/Desqlo/.worktrees/mvp`
**Owner:** OpenCode agent
**Scope:** `web/desktop.js`, `web/styles.css`, `tests/e2e/desqlo.spec.mjs` (and any new `tests/web/` unit tests if extracted). Keep zero external CDN/script dependencies and maintain Playwright E2E green.

## Problem
In [`web/desktop.js`](../../../web/desktop.js), `DesktopPanel.toggleFullscreen()` calls `this.stage.requestFullscreen()`, while `.toolbar` (which holds `this.monitorSelect`, Keyframe, Paste text, and Fullscreen) lives outside `this.stage`. In fullscreen mode with 2+ monitors, the user cannot see or switch monitors without exiting fullscreen.

## Requirements
1. **Floating Fullscreen HUD (`this.stage`):**
   - Add a compact floating pill/bar inside `this.stage` that is visible **only** when `.desktop-stage.fullscreen` is active (`display: none` otherwise).
   - Auto-hide after ~2.5s of pointer inactivity while in fullscreen; reveal immediately on pointer move into the top edge (e.g. top ~48px of `this.stage`), HUD hover/focus, or when switching monitors.
   - Include:
     - Direct monitor pills/buttons (`M1`, `M2`, ... with active highlight + `title` tooltip showing resolution and primary `★` badge) OR segmented quick-switch buttons for 1-click switching (plus compact `<select>` fallback if >4 monitors). Show monitor switcher controls whenever `this.displays.length >= 2`.
     - Quick **Keyframe** (`⟳`) and **Exit Fullscreen** (`✕` / `⛶`) buttons in the same HUD.
   - Keep `pointermove` / `pointerdown` / `keydown` on the HUD isolated from the remote canvas: clicking or focusing HUD controls must **not** send stray clicks/keys to the remote machine, and switching monitors must return keyboard focus to `this.canvas`.
2. **Keyboard Shortcut & Edge Cases:**
   - Support an explicit in-app shortcut (e.g. `Ctrl+Alt+1..9` or `Ctrl+Alt+Left/Right` inside `onKey` when `this.displays.length >= 2`, or a subtle HUD hint badge) **without** breaking `Ctrl+Alt` combos needed inside the remote OS unless documented, OR provide clickable HUD pills + Next/Prev (`◀` / `▶`) buttons cleanly so standard remote shortcuts remain unaffected. Prefer clicking HUD pills + optional top-bar switcher buttons (avoid stealing common remote shortcuts like `Ctrl+Tab` or `Alt+Tab`; if adding a shortcut, make it explicit or opt-in/documented).
   - Release held keys/buttons (`releaseAll()`) if focus leaves the canvas to interact with a `<select>`, and re-focus `this.canvas` (`preventScroll: true`) immediately after clicking a monitor pill.
   - Do not break `this.toFramePoint(e)` coordinate mapping (`canvas.getBoundingClientRect()`), `Keyboard.lock()` behavior on `fullscreenchange`, or `destroy()` cleanup.
3. **Verification:**
   - Update `tests/e2e/desqlo.spec.mjs` (or add a dedicated test/unit check) verifying:
     - Monitor pills sync with `DISPLAY_LIST` and `activeIdx`.
     - Clicking a monitor pill sends `Kind.SELECT_DISPLAY` (`{ display_idx }`) without forwarding mouse events at those coordinates to `Channel.Input`.
   - Rebuild `desqlo-server` (since `rust-embed` embeds `web/`) and run:
     - `cargo test --workspace`
     - `node --test tests/web/*.test.mjs`
     - `./tests/e2e/run.sh`
