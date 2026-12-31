### Fixed

- **A removed sample stays removed.** Removing a sample that a sampler key map
  or a drum pad used loaded it again at once, and it kept playing. Now its
  key-map slots are dropped and its pads go silent, on every track, and the
  status line says how many. Deleting the file does the same.
- **A sample with unsaved edits is no longer loaded twice** when a key map or a
  drum pad uses it.
