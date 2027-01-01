### Fixed

- **Windows: VST2 plugins that bring their own DLLs load.** A plugin whose extra
  DLL files sit in the same folder no longer fails with "Module not found".
