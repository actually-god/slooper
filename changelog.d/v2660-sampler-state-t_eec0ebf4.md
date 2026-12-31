### Fixed

- **Sampler windows no longer share their editing state.** Each one keeps its
  own selected layer, preset name and curve name. A key you preview in one
  sampler no longer cuts off or shortens the note of another, even when both
  sound on the same tracks, and closing a window ends only its own note.
- **A file dragged in from the file manager lands in the window under the
  pointer** on Windows and X11. It could go to where the pointer was before
  the drag.
