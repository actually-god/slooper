### Fixed

- **Exports play your tempo automation.** Synced effects and plugins now follow
  a tempo curve, and later time sections, in every export scope, as they do in
  playback. An export used to keep the first tempo for the whole file. Clips and
  notes stay where they are on the timeline.
- **Plugin effects keep their place in the song during an export.** In longer
  files, the beat position a plugin effect was given started over several times
  a second, which could upset tempo-synced effects.
- **Instrument plugins follow a tempo curve on time.** In playback they got each
  new tempo one audio block late.
