### Fixed

- **Every plugin you add opens its own window.** Adding a second copy of an
  effect plugin while a window of the first was open left the new one closed.
  Several plugins added in quick succession now all open too. Loading a project
  closes the plugin windows of the chains it replaces and opens none.
