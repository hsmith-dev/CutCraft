# CutCraft

A video editor with a trackless, rippling sequence, written from scratch in Rust on the [Craft libraries](https://github.com/storytold/craft-libs).

CutCraft is early. Today it has the editing engine, a command line, a plain window, timeline interchange, the picture and sound of MP4 and QuickTime files, PNG and JPEG stills, WAV, AIFF and MP3 sound files, titles, placement, crop, colour, speed, fades and dissolves, and export of a sequence as an MP4 movie with H.264 picture and AAC sound. The window plays the sequence's sound as it plays. [docs/roadmap.md](docs/roadmap.md) says exactly what is built.

It is one Rust code base for macOS, Windows and Linux, with no code for one system only: the codecs, the drawing and the window are the same everywhere.

## The idea

A sequence has no tracks. Its **spine** is a row of nodes that touch end to end, so putting something in or taking it out moves everything after it. A hole is a node too, a **gap**. Anything that plays over or under the spine is **attached** to a spine node in a **lane** and travels with it, so cutaways, titles and music stay where they belong when the story is rearranged.

## Build and run

Rust 1.95 or later, on macOS, Windows or Linux.

```
cargo run -p cutcraft                    # the window, on an untitled library
cargo run -p cutcraft -- film.cutcraft   # the window, on a library file
cargo run -p cutcraft-cli -- --help      # the command line
cargo test --workspace
```

- **macOS** and **Windows** need nothing more than Rust (on Windows, the MSVC toolchain that `rustup` sets up).
- **Linux** needs the headers the window and sound are built against. On Debian or Ubuntu:

  ```
  sudo apt install pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev \
    libxcursor-dev libxrandr-dev libxi-dev libfontconfig1-dev libfreetype-dev
  ```

Each run of the [CI workflow](.github/workflows/ci.yml) checks, tests and builds on all three systems, and keeps the built `cutcraft` and `cutcraft-cli` of each as a download on the run's page.

The window's menus (File, Edit, Mark, Sequence, View) hold everything it does; files are opened, saved and exported through the system's file chooser, and files dropped on the window are added too. Where no chooser can be shown, **View → Type file names** shows a row to type them in.

To look at the window where there is no screen, one trial draws it to a picture: `CUTCRAFT_TEST_PICTURE=window.png cargo test -p cutcraft picture_file` (with `CUTCRAFT_TEST_LIBRARY=film.cutcraft` to draw it on a library, and `CUTCRAFT_TEST_CLICK=Sequence` to click something first, such as a menu).

## Command line

```
cutcraft-cli new film.cutcraft --name "Film"
cutcraft-cli add-event film.cutcraft "Day 1"
cutcraft-cli add-media film.cutcraft /media/take1.mov
cutcraft-cli sort film.cutcraft 1 --rating favourite --keywords "night, harbour"
cutcraft-cli relink film.cutcraft 1 /new/place/clip.mp4   # the media's file moved
cutcraft-cli proxy film.cutcraft 1 proxies/clip.mp4       # a smaller movie for the preview to show
cutcraft-cli import film.cutcraft cut.edl               # or .otio, .fcpxml, .xml
cutcraft-cli group film.cutcraft "Scene 4" 1 2 --offsets 0,1.5   # two cameras' media as angles
cutcraft-cli group film.cutcraft "Scene 5" 3 4 --by-sound        # lined up by what their sound has in common
cutcraft-cli add-sequence film.cutcraft "First cut"
cutcraft-cli add-look film.cutcraft warm.cube   # a colour look for the event's nodes
cutcraft-cli loudness film.cutcraft             # LUFS, highest peak and range
cutcraft-cli edits                       # an example of every edit, as JSON
cutcraft-cli edit film.cutcraft '{"edit":"cut","at":254016000000,"all":true}'
cutcraft-cli export film.cutcraft cut.fcpxml   # or .otio, .xml, .edl
cutcraft-cli captions film.cutcraft words.srt  # a caption file as the sequence's captions
cutcraft-cli export film.cutcraft words.vtt    # the captions as another kind of caption file
cutcraft-cli render film.cutcraft cut.mp4
cutcraft-cli render film.cutcraft cut.wav   # the sound alone
cutcraft-cli frame film.cutcraft still.png --seconds 1.5
cutcraft-cli import film.cutcraft other.otio
cutcraft-cli info film.cutcraft
```

For an agent, `cutcraft-cli mcp --automation-read-root <folder> --automation-write-root <folder>` serves the same work as Model Context Protocol tools, and a frame of a sequence as a picture. It reads files only inside the read roots, writes only inside the write roots, and does not start without both.

`add-media` reads an MP4, QuickTime, PNG, JPEG, WAV, AIFF or MP3 file for its length, picture and sound; with `--seconds` it records what you tell it instead. An import or export prints a note for everything the document could not carry.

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
