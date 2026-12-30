# Attribution

What CutCraft ships that others made, beyond its Cargo dependencies' own licence files.

| What | Where from | Licence | Used for |
| --- | --- | --- | --- |
| Ubuntu Light (`Ubuntu-Light.ttf`), unmodified | The `epaint_default_fonts` crate of storytold/egui, which carries the font and its `UFL.txt` | `Ubuntu-font-1.0` (the crate is `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0`) | The letters of titles in rendered frames (`crates/cutcraft-render/src/text.rs`) |
| `skrifa` | crates.io | `MIT OR Apache-2.0` (MIT used) | Reading glyph outlines and advances from the font |
| `raw-window-handle` | crates.io | `MIT OR Apache-2.0 OR Zlib` (MIT used) | Asking for a file chooser that belongs to no window (`apps/cutcraft/src/app.rs`) |
| `cpal` | crates.io | `Apache-2.0` | Sound out of the machine's speakers (`apps/cutcraft/src/sound.rs`) |
