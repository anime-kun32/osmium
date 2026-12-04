winit 0.30.13 from crates.io (Apache-2.0, see LICENSE), with one change for osmium:

- `src/platform_impl/android/mod.rs`: `EventLoop::pen_event` (and its `pen_button` field) reports a stylus / eraser as the mouse
  instead of as touches, so a hovering pen moves the cursor (upstream drops hover events): every pen event but leaving hover range is a
  `CursorMoved`, contact is the left button, the barrel button the right (Android 6+ stylus button, the secondary button before that,
  or older Samsung devices' own pen actions 211 / 212 / 213 while it is held).

To update winit: copy the new release here and carry the change over.
