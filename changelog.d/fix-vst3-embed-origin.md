### Fixed

- **Windows: plugin editors docked inside slooper stay in their frame.** With
  plugin editors set to open inside the main window, a VST3 editor could jump
  to the window's top left corner, and every docked editor sat too high and
  covered its own title bar. Editors in their own window no longer jump to the
  corner of the screen when the plugin changes size.
