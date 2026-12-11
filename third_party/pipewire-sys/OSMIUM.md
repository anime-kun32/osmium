pipewire-sys 0.10.1 from crates.io (MIT, see LICENSE), with one change for osmium:

- libpipewire-0.3 is opened at run time (`dlopen`) instead of linked, so osmium starts on systems without PipeWire or with one older
  than the functions cpal uses (`pw_stream_get_time_n` is 0.3.50+); `available()` tells whether it can be used (osm-audio falls back to
  ALSA otherwise). `build.rs` turns each function bindgen declares into a wrapper that looks the symbol up once (cached) and calls it;
  variadic functions get a wrapper with only their fixed arguments. Headers are found with `pkg-config` (no link flags emitted).

To update pipewire-sys: copy the new release here and carry the change over.
