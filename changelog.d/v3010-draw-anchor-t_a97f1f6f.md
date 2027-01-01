### Changed

- **Pitch curves start where you start drawing.** A stroke on a piano roll note
  used to begin at the start of the note and replace the whole curve. It now
  covers only the part between press and release, in either direction, so you can
  zoom in and redraw one section without losing the rest.
- **A pitch curve can hold more than 16 points**, so a detailed curve still has
  room when you redraw part of it. Slooper 0.26.0 and older drop the extra
  points when they open such a project.
