# CutCraft

A video editor with a trackless, rippling sequence, written from scratch in Rust on the [Craft libraries](https://github.com/storytold/craft-libs).

CutCraft is early. Today it has the editing engine, a command line, a plain window, timeline interchange, the picture of MP4 and QuickTime files in the preview, and export of a sequence as an MP4 movie with H.264 picture and AAC sound. The window plays the sequence's sound as it plays. [docs/roadmap.md](docs/roadmap.md) says exactly what is built.

## The idea

A sequence has no tracks. Its **spine** is a row of nodes that touch end to end, so putting something in or taking it out moves everything after it. A hole is a node too, a **gap**. Anything that plays over or under the spine is **attached** to a spine node in a **lane** and travels with it, so cutaways, titles and music stay where they belong when the story is rearranged.

## Build and run

Rust 1.95 or later.

```
cargo run -p cutcraft                    # the window, on an untitled library
cargo run -p cutcraft -- film.cutcraft   # the window, on a library file
cargo run -p cutcraft-cli -- --help      # the command line
cargo test --workspace
```

## Command line

```
cutcraft-cli new film.cutcraft --name "Film"
cutcraft-cli add-event film.cutcraft "Day 1"
cutcraft-cli add-media film.cutcraft /media/take1.mov
cutcraft-cli add-sequence film.cutcraft "First cut"
cutcraft-cli edits                       # an example of every edit, as JSON
cutcraft-cli edit film.cutcraft '{"edit":"cut","at":254016000000,"all":true}'
cutcraft-cli export film.cutcraft cut.fcpxml
cutcraft-cli render film.cutcraft cut.mp4
cutcraft-cli import film.cutcraft other.otio
cutcraft-cli info film.cutcraft
```

`add-media` reads an MP4 or QuickTime file for its length, picture and sound; with `--seconds` it records what you tell it instead. An import or export prints a note for everything the document could not carry.

## Layout

- `crates/cutcraft-doc`: the document, the edits, undo, and interchange. No GUI, no file access.
- `crates/cutcraft-media`: what a media file holds, and its pictures.
- `crates/cutcraft-render`: the frame a sequence shows at a time, and a sequence written as a movie file.
- `apps/cutcraft-cli`: the command line.
- `apps/cutcraft`: the window.

## Clean room

CutCraft contains no code, artwork, wording or layout from any other editor, and nobody who writes it inspects one. The rule and the record are in [docs/clean-room.md](docs/clean-room.md). Final Cut Pro, Premiere Pro and other product names appear here only to name the file formats CutCraft exchanges with; CutCraft is not affiliated with or endorsed by their owners.

## Licence

MIT OR Apache-2.0, at your option.
