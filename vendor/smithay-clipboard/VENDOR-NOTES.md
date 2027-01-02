# `vendor/smithay-clipboard` — provenance and patch

Vendored from **smithay-clipboard 0.7.3** (crates-io, MIT, `LICENSE` ships next
to this file). egui uses it to copy and paste on Wayland. Every changed site is
marked `SLOOPER PATCH`:

* `src/state.rs` — it makes no `wl_data_device` of its own any more. It copies
  and pastes through the one winit made for the seat (`seat_clipboard`), which
  `vendor/winit` hands out as `winit::platform::wayland::SeatClipboard`. Mutter
  (GNOME) serves only the data device a program made last, so with two of them
  either pasting or dragged files stopped working.
* `src/state.rs` — events of a pointer or seat that is gone are dropped.
  Upstream panics, which ended the program.
* `Cargo.toml` — depends on `winit`; the dev-dependencies are gone.

The primary selection (middle click) is unchanged.

The clipboard thread finds the seat by its name. Winit hands the device out when
one of its windows gets the keyboard focus, which copying and pasting need
anyway. What the clipboard holds is read from winit's event queue: a paste sees
the state as of the last event the window handled.

`examples/`, `.github/` and `doc_index.html` are not in the vendored copy.
Re-derive by copying `src/` from a fresh
`~/.cargo/registry/src/*/smithay-clipboard-0.7.3` and re-applying the
`SLOOPER PATCH` sites. If egui moves to another version, the patch in the root
`Cargo.toml` no longer applies; `v2810_egui_uses_the_vendored_clipboard` fails.

Test: `src/v2810_wayland_clipboard_tests.rs`.
