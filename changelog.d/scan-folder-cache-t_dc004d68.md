### Fixed

- **Rescan reuses plugin folders.** A plugin that is a folder (`.vst`, and
  `.vst3` on Windows) is no longer loaded again by every rescan while it is
  unchanged. Loading a plugin no longer changes how the next rescan lists it.
