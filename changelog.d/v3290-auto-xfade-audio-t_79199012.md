### Changed

- **Overlapping audio clips crossfade with the root (equal power) curve.** The
  earlier clip fades out and the later one fades in over the part they share,
  in playback and in exports. This now includes a clip that paste or place had
  to move to a child lane, and merging clips keeps the crossfade. Two global
  settings, `auto_xf` and `auto_xf_curve`, turn it off or change the curve. A
  track can still have its own curve under **Clip crossfade**, and a fade you
  set by hand stays and plays on top of the automatic one.
- Tracks in older projects that already had overlapping clips on one lane keep
  their sine crossfade. Where three or more clips overlap at once, the mix can
  sound different.
