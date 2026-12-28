# Bundled themes

Slooper ships two themes inside the binary; both are selectable in
**Settings ▸ GUI ▸ ui theme**. Each has a ledger: what the theme changes,
and the path that restores the un-themed look.

| theme | look | ledger | source |
| --- | --- | --- | --- |
| `minimal` | flat buttons, one accent, quieter hairlines, folded secondary chrome | [minimal.md](minimal.md) | [themes/minimal.theme.jsonc](../../themes/minimal.theme.jsonc) |
| `analog` | warm hardware-console mixer: textured faders, switch plates, lamps, VU needle, patch cables over the real routing | [analog.md](analog.md) | [themes/analog.theme.jsonc](../../themes/analog.theme.jsonc) |

Choosing **built-in** restores the compiled-in look exactly.

The analog theme's overhaul plan (audit + slices): [analog-overhaul.md](analog-overhaul.md).

## Writing your own

- The author tour (tokens, surfaces, `layout.scale_interactables`, the
  custom-element layer, a minimal "add a decoration" example) is
  [THEMING.md](../THEMING.md).
- `overlay-cap.theme.jsonc` in this folder is a small standalone example of
  the overlay and skin blocks. It is not loaded by the build; copy it into
  your themes folder to try it.
- A bundled theme is copied into the binary: edits to the disk copy do
  nothing. Copy the file to your own id (`<id>.theme.jsonc`) and edit that.
