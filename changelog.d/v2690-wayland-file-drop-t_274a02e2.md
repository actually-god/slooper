### Fixed

- **Files dragged from a file manager now work on Wayland.** The slooper window
  ignored them unless it was started with `SLOOPER_FORCE_X11=1`. A file now
  drops where the pointer is, as it does on X11 and Windows.

### Known limitations

- On GNOME with Wayland, dragged files are still ignored. Start slooper with
  `SLOOPER_FORCE_X11=1` to use them there.
