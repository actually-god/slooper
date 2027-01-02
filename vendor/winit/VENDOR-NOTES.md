# `vendor/winit` — provenance and patch

Vendored from **winit 0.30.13** (crates-io, Apache-2.0/MIT, `LICENSE` ships
next to this file). The deviations, every site marked `SLOOPER PATCH`:

* `src/platform_impl/linux/x11/event_processor.rs` — the `FocusIn`/`FocusOut`
  handlers `.expect()` that focusing/unfocusing the X input context succeeds.
  slooper hosts plugin editor windows as top-level X windows, so the window
  manager delivers aggressive focus switches; libX11's local-XIM plumbing can
  report a stale `BadMatch` from those calls (reproduced on KWin/Xwayland by
  closing a plugin GUI and re-opening it — coredump:
  `Failed to unfocus input context: XError { BadMatch, request_code: 73 }`).
  Under `panic = "abort"` that panic killed the entire application. The patch
  logs the error and continues; keyboard input without an IME is unaffected.
* `src/platform_impl/linux/x11/ime/context.rs` — same policy for the
  `XVaCreateNestedList` expects on the IC-creation and `set_spot` event
  paths, and lossy (instead of panicking) UTF-8 handling of IME payloads.
* `src/platform_impl/linux/x11/event_processor.rs` (`XdndPosition`) and
  `src/platform_impl/windows/drop_handler.rs` (`DragOver`, `Drop`) send
  `CursorMoved` while a file from another program is dragged over the window,
  and `CursorLeft` when the drag leaves it.
  The system sends no pointer motion then, so a drop was handled where the
  pointer had been before the drag.
* `src/platform_impl/linux/x11/monitor.rs` (`select_xrandr_input`) — Xlib
  throws away events of an extension no one registered with it, so the RandR
  events asked for through XCB never arrived and the cached monitor list stayed
  as it was at start. The patch registers a converter that keeps the event
  type, which is all the event loop reads. To check by hand: two displays on
  `Xvfb -crtcs 2@1600x1200`, turn one off with `xrandr`, and a slooper window
  that was on it moves to the other.
* `src/platform_impl/linux/wayland/types/xdg_session.rs` (new) — a Wayland
  program can't read or set window positions, so the compositor has to put a
  window back. `name_next_window` in `platform/wayland.rs` names the next
  window for `xdg-session-management` (`protocols/`, copied from
  wayland-protocols 0.32.13, whose crate has no Rust module for it yet). The
  name includes the display the window belongs to (`set_window_home`) and the
  layout of the displays, because KWin keeps one position per
  name and ignores it in any other layout. For a layout without a spot,
  `org_kde_plasma_shell` puts the window in the middle of the display it was on
  (`window_display` tells which). A compositor that can't name windows (Sway)
  gets a fullscreen request for that display, taken back after the first image;
  `window/state.rs` keeps the window's own size meanwhile. Needs `wayland-scanner`. Hooks:
  `state.rs`, `window/mod.rs`, `window/state.rs`, `output.rs`. `new_output` in
  `state.rs` also no longer lists the displays there at start twice.
  Tests: `src/v3950_wayland_restore_tests.rs`. By hand: `kwin_wayland --virtual
  --output-count 2` in its own D-Bus session, with `kscreen-doctor` to unplug.

* `src/platform_impl/linux/wayland/` — upstream has no `wl_data_device` code,
  so a native Wayland window got no file drops. `seat/file_drop.rs` (new) sends
  `HoveredFile`, `HoveredFileCancelled` and `DroppedFile` for a dragged
  `text/uri-list`, and `CursorMoved`/`CursorLeft` as the drag moves, because the
  compositor sends no pointer motion then. It accepts a copy only, and reads the
  list on the event loop without blocking. `seat/mod.rs` and `state.rs` make one
  data device per seat. Mutter (GNOME) only serves the device a program made
  last, so there must be no second one: `seat/clipboard.rs` (new) hands it to
  the clipboard, see `vendor/smithay-clipboard/VENDOR-NOTES.md`. KWin chooses
  the action for each device when Shift or Ctrl changes, so `selected_action`
  asks for the copy again, in case another library makes one. The `wayland`
  feature in `Cargo.toml` adds `percent-encoding`.
  Tests: `src/v2690_wayland_file_drop_tests.rs` and
  `src/v2810_wayland_clipboard_tests.rs`.

* `src/platform_impl/linux/wayland/` — upstream's `Window::focus_window` is
  empty, so closing a second window left no window with the keyboard. It now
  asks for the focus over `xdg_activation_v1`, naming the last key press, click
  or keyboard focus one of our windows got (`LastInput` in
  `types/xdg_activation.rs`, filled in `seat/keyboard` and `seat/pointer`).
  Without such an input nothing is asked. Test: `src/v3960_wayland_focus_tests.rs`.

* `src/platform_impl/linux/wayland/seat/` — when the compositor takes a device
  away (a mouse is unplugged, a remote-desktop client leaves), events that were
  already queued still come after its release. wayland-client has no data for
  the device then, and upstream's `.expect()` ended the program. `pointer`,
  `touch` and `file_drop` now drop such events. `keyboard` drops those of a
  keyboard that was replaced: the new one may have no keymap yet.
  Test: `src/v3970_wayland_device_gone_tests.rs`.

`tests/` and `images/` trimmed from the vendored copy. Re-derive by copying
a fresh `~/.cargo/registry/src/*/winit-0.30.13` and re-applying the
`SLOOPER PATCH` sites.
