### Fixed

- **Removing a sample no longer changes what a synth plays.** Sampler and
  granular tracks keep their sample when another one is removed from the
  project. A granular track, or a sampler whose window was never opened, plays
  nothing when its own sample is removed, not the next one in the list.
