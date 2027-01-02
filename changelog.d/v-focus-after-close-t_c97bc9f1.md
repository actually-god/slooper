### Fixed

- **Closing a separate window gives the keyboard back to the main window.** On
  Wayland, closing the asset rack, command palette, window menu, value menu,
  value picker or load options with the title-bar button could leave no window
  active, so keys did nothing until you clicked.
