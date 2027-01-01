### Changed

- **Editing a library automation curve no longer changes the library file.**
  The edited curve becomes the project's own asset, listed under project
  assets, and is stored with the project when you save it.

### Fixed

- Automation nodes dragged, added, deleted or bent in the grid are now kept
  when you save and reopen the project.
- Saving a project now stops with a message if an automation curve cannot be
  written. Before, the project was saved without the curve.
- If a curve's own file cannot be written, **Save (overwrite asset)** says so
  and no longer adds a second asset and clip.
- After you removed an asset, saving a new one of the same name could overwrite
  the file of an older asset. Each asset now gets its own file.
