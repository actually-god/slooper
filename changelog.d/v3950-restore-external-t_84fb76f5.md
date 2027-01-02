### Added

- **Separate windows come back where you left them.** A window you moved
  outside the main window reopens on the same display, at the same spot and
  size. If that display is unplugged or its scaling changed, the window opens
  where you can reach it, and returns when the display is back. On Wayland
  this needs a desktop that can restore windows, such as KDE Plasma 6.8;
  elsewhere, such as Sway, the window comes back on its display at its size,
  but the desktop picks the position on it.

### Fixed

- **Hiding a separate window no longer freezes slooper on Wayland.**
  Minimizing it, or putting it on another workspace, stopped the whole
  window until you brought it back.
