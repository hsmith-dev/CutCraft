//! CutCraft for an agent: the Model Context Protocol on standard input and output.
//!
//! Every tool names the library file it works on, does one thing and, when it changed the library, writes the file
//! back in one step, as the commands do. Files are read only inside the read roots and written only inside the write
//! roots: the library, media, timeline documents and movies alike, and the media a library names before any of it is
//! opened to draw a frame or write a movie.

use std::path::{Path, PathBuf};

use craft_mcp::roots::{Access, Roots};
use craft_mcp_server::{Effect, Info, Server, Tools, image_result, object, string, text_result, tool};
use craft_timeline::Report;
use cutcraft_doc::interchange;
use cutcraft_doc::{Asset, Document, Edit, Event, Format, Library, Sequence, SequenceRef, Tick};
use serde_json::{Value, json};

/// The widest frame a tool draws, in pixels: a picture for an agent to look at, not a movie.
const WIDEST: u64 = 1920;

/// Serves until standard input ends. Refuses to start without a read root and a write root.
pub fn serve(read: &[PathBuf], write: &[PathBuf]) -> Result<(), String> {
    let roots = Roots::required(read, write).map_err(|error| {
        format!("{error}. Give the folders files may be read in with --automation-read-root and written in with --automation-write-root")
    })?;
    let info = Info { name: "cutcraft", title: "CutCraft", version: env!("CARGO_PKG_VERSION"), max_line: 4 << 20 };
    let mut server = Server::new(info, Agent { roots });
    server.serve(std::io::stdin().lock(), std::io::stdout().lock()).map_err(|error| error.to_string())
}

pub struct Agent {
    roots: Roots,
}

impl Agent {
    /// An agent over roots already checked, for trials.
    #[cfg(test)]
    pub fn new(roots: Roots) -> Agent {
        Agent { roots }
    }

    fn path(&self, args: &Value, key: &str, access: Access) -> Result<PathBuf, String> {
        let Some(text) = args[key].as_str() else { return Err(format!("`{key}` must be a file path")) };
        self.roots.check(Path::new(text), access).map_err(|error| error.to_string())
    }

    fn library(&self, args: &Value) -> Result<(PathBuf, Library), String> {
        let path = self.path(args, "library", Access::Read)?;
        Ok((path.clone(), super::read(&path)?))
    }

    /// Writes a library that was read from `args`' path back to it.
    fn keep(&self, args: &Value, library: &Library) -> Result<(), String> {
        super::write(&self.path(args, "library", Access::Write)?, library)
    }

    /// The media files `event` names, every one of which must be inside the read roots before a frame is drawn.
    fn media_allowed(&self, event: &Event) -> Result<(), String> {
        for asset in &event.assets {
            if let Some(path) = &asset.path {
                self.roots.check(Path::new(path), Access::Read).map_err(|error| format!("the media \"{}\": {error}", asset.name))?;
            }
        }
        Ok(())
    }

    fn run(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let text = |text: String| Ok(text_result(text, false));
        match name {
            "library_new" => {
                let path = self.path(args, "library", Access::Write)?;
                let made = Library::new(args["name"].as_str().unwrap_or("Library")).to_json().map_err(|error| error.to_string())?;
                craft_atomic::write_new(&path, made.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))?;
                text(format!("Made {}", path.display()))
            }
            "library_info" => {
                let (_, mut library) = self.library(args)?;
                // A colour look's table is thousands of numbers that say nothing to a reader: its name and size do.
                library.events.iter_mut().flat_map(|event| &mut event.looks).for_each(|look| look.data.clear());
                text(library.to_json().map_err(|error| error.to_string())?)
            }
            "add_event" => {
                let (_, mut library) = self.library(args)?;
                library.events.push(Event::new(args["name"].as_str().unwrap_or("Event")));
                self.keep(args, &library)?;
                text(format!("event {}", library.events.len() - 1))
            }
            "add_sequence" => {
                let (_, mut library) = self.library(args)?;
                let side = |key: &str, default: u32| match args[key].as_u64() {
                    None => Ok(default),
                    Some(side) if (2..=16_384).contains(&side) => Ok(side as u32),
                    Some(side) => Err(format!("{side} is not a picture size")),
                };
                let format = Format {
                    width: side("width", 1920)?,
                    height: side("height", 1080)?,
                    rate: super::rate(args["rate"].as_str().unwrap_or("24"))?,
                    ..Format::default()
                };
                let event = event_mut(&mut library, args)?;
                event.sequences.push(Sequence::new(args["name"].as_str().unwrap_or("Sequence"), format));
                let made = event.sequences.len() - 1;
                self.keep(args, &library)?;
                text(format!("sequence {made}"))
            }
            "add_media" => {
                let (_, mut library) = self.library(args)?;
                let file = self.path(args, "file", Access::Read)?;
                let (duration, video, audio) = super::facts(&file)?;
                if video.is_none() && audio.is_none() {
                    return Err(format!("{}: no picture and no sound", file.display()));
                }
                let id = library.take_asset_id();
                let name = file.file_name().and_then(|name| name.to_str()).unwrap_or("Media").to_string();
                let Some(path) = file.to_str().map(str::to_string) else { return Err("the file's path is not text".into()) };
                event_mut(&mut library, args)?.assets.push(Asset {
                    id,
                    name,
                    path: Some(path),
                    duration,
                    video,
                    audio,
                    keywords: Vec::new(),
                    rating: Default::default(),
                    sequence: None,
                    angles: Vec::new(),
                    proxy: None,
                });
                self.keep(args, &library)?;
                text(format!("media {} ({:.2} s)", id.0, duration.seconds()))
            }
            "sort_media" => {
                let (_, mut library) = self.library(args)?;
                let Some(media) = args["media"].as_u64() else { return Err("`media` must be the media's number".into()) };
                let said = super::sort(event_mut(&mut library, args)?, media, args["rating"].as_str(), args["keywords"].as_str())?;
                self.keep(args, &library)?;
                text(format!("media {media}: {said}"))
            }
            "add_look" => {
                let (_, mut library) = self.library(args)?;
                let file = self.path(args, "file", Access::Read)?;
                let said = super::add_look(event_mut(&mut library, args)?, &file, args["name"].as_str())?;
                self.keep(args, &library)?;
                text(said)
            }
            "make_proxy" => {
                let (_, mut library) = self.library(args)?;
                let Some(media) = args["media"].as_u64() else { return Err("`media` must be the media's number".into()) };
                let movie = self.path(args, "movie", Access::Write)?;
                let wide = args["wide"].as_u64().unwrap_or(640).clamp(16, WIDEST) as u32;
                let event = event_mut(&mut library, args)?;
                self.media_allowed(event)?;
                let said = super::proxy(event, media, &movie, wide)?;
                self.keep(args, &library)?;
                text(said)
            }
            "find_media" => {
                let (_, mut library) = self.library(args)?;
                let (keep, forget) = (args["keep"] == true, args["forget"] == true);
                if keep && forget {
                    return Err("give `keep` or `forget`, not both".into());
                }
                let said = super::find(event_mut(&mut library, args)?, args["words"].as_str().unwrap_or(""), keep, forget)?;
                if keep || forget {
                    self.keep(args, &library)?;
                }
                text(said)
            }
            "relink_media" => {
                let (_, mut library) = self.library(args)?;
                let Some(media) = args["media"].as_u64() else { return Err("`media` must be the media's number".into()) };
                let file = self.path(args, "file", Access::Read)?;
                let said = super::relink(event_mut(&mut library, args)?, media, &file)?;
                self.keep(args, &library)?;
                text(said)
            }
            "group_media" => {
                let (_, mut library) = self.library(args)?;
                let numbers = |key: &str| args[key].as_array().map(|list| list.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>());
                let Some(Some(media)) = numbers("media") else { return Err("`media` must be a list of media numbers".into()) };
                let media: Vec<u64> = media.into_iter().map(|number| number as u64).collect();
                let offsets = match numbers("offsets") {
                    None if args["bySound"] == true => {
                        let allowed = |path: &Path| self.roots.check(path, Access::Read).map(|_| ()).map_err(|error| error.to_string());
                        super::by_sound_of(&library, index(args, "event")?, &media, allowed)?
                    }
                    None => Vec::new(),
                    Some(_) if args["bySound"] == true => return Err("give `offsets` or `bySound`, not both".into()),
                    Some(Some(offsets)) => offsets,
                    Some(None) => return Err("`offsets` must be a list of numbers of seconds".into()),
                };
                let id = super::group(&mut library, index(args, "event")?, args["name"].as_str().unwrap_or("Angles"), &media, &offsets)?;
                self.keep(args, &library)?;
                text(format!("media {}", id.0))
            }
            "sequence_as_media" => {
                let (_, mut library) = self.library(args)?;
                let id = library.take_asset_id();
                let sequence = index(args, "sequence")?;
                let Some(id) = event_mut(&mut library, args)?.media_of_sequence(sequence, id) else {
                    return Err(format!("the event has no sequence {sequence}"));
                };
                self.keep(args, &library)?;
                text(format!("media {}", id.0))
            }
            "edit" => {
                let (_, library) = self.library(args)?;
                let edit: Edit = serde_json::from_value(args["edit"].clone()).map_err(|error| format!("the edit is not valid: {error}"))?;
                let mut document = Document::new(library);
                let at = SequenceRef { event: index(args, "event")?, sequence: index(args, "sequence")? };
                document.edit(at, edit).map_err(|error| error.to_string())?;
                self.keep(args, document.library())?;
                text("Done".into())
            }
            "edit_examples" => {
                let mut lines = vec![format!("Times are in ticks: {} to the second. One of every edit:", craft_timeline::TICKS_PER_SECOND)];
                for example in super::examples() {
                    lines.push(serde_json::to_string(&example).map_err(|error| error.to_string())?);
                }
                text(lines.join("\n"))
            }
            "loudness" => {
                let (_, library) = self.library(args)?;
                let (event, sequence) = sequence_of(&library, args)?;
                self.media_allowed(event)?;
                text(super::loudness_of(event, sequence))
            }
            "frame" => {
                let (_, library) = self.library(args)?;
                let (event, sequence) = sequence_of(&library, args)?;
                self.media_allowed(event)?;
                let seconds = seconds(args, "seconds")?.unwrap_or(0.0);
                let wide = args["wide"].as_u64().unwrap_or(640).clamp(16, WIDEST) as u32;
                let (png, frame) = super::frame_png(event, sequence, seconds, wide)?;
                let mut said = format!("\"{}\" at {seconds:.2} s, {}x{}", sequence.name, frame.width, frame.height);
                for note in &frame.notes {
                    said.push_str(&format!("\nnot shown: {note}"));
                }
                Ok(image_result(&png, "image/png", said))
            }
            "write_movie" => {
                let (_, library) = self.library(args)?;
                let (event, sequence) = sequence_of(&library, args)?;
                self.media_allowed(event)?;
                let movie = self.path(args, "movie", Access::Write)?;
                if cutcraft_render::written_as(&movie).is_none() {
                    return Err(format!("{}: {}", movie.display(), cutcraft_render::WRITTEN));
                }
                let delivery = cutcraft_render::Delivery {
                    wide: args["wide"].as_u64().map(|wide| wide.clamp(16, 16_384) as u32),
                    quality: super::quality_of(args["quality"].as_str().unwrap_or("good"))?,
                    from: Tick::from_seconds_f64(seconds(args, "from")?.unwrap_or(0.0)),
                    until: seconds(args, "until")?.map(Tick::from_seconds_f64),
                };
                let done = cutcraft_render::export_as(event, sequence, &movie, delivery, |_, _| true)
                    .map_err(|error| format!("{}: {error}", movie.display()))?;
                let mut said = format!("Wrote {}: {}", movie.display(), done.said());
                for (note, frames) in &done.notes {
                    said.push_str(&format!("\nnot in the movie: {note} ({frames} frames)"));
                }
                text(said)
            }
            "read_captions" => {
                let (_, mut library) = self.library(args)?;
                let file = self.path(args, "file", Access::Read)?;
                let (event, sequence) = (index(args, "event")?, index(args, "sequence")?);
                let Some(into) = library.events.get_mut(event).and_then(|event| event.sequences.get_mut(sequence)) else {
                    return Err(format!("the library has no sequence {sequence} in event {event}"));
                };
                let said = super::captions_in(into, &file)?;
                self.keep(args, &library)?;
                text(said)
            }
            "write_timeline" => {
                let (_, library) = self.library(args)?;
                let (event, sequence) = sequence_of(&library, args)?;
                let document = self.path(args, "document", Access::Write)?;
                if super::caption_ending(&document).is_some() {
                    return text(super::captions_out(sequence, &document)?);
                }
                let format = super::document_format(&document)?;
                let mut report = Report::default();
                let written = interchange::write(event, sequence, format, &mut report).map_err(|error| error.to_string())?;
                craft_atomic::atomic_write(&document, written.as_bytes()).map_err(|error| format!("{}: {error}", document.display()))?;
                text(format!("Wrote {}{}", document.display(), notes(&report)))
            }
            "read_timeline" => {
                let (_, mut library) = self.library(args)?;
                let document = self.path(args, "document", Access::Read)?;
                let format = super::document_format(&document)?;
                let bytes = std::fs::read(&document).map_err(|error| format!("{}: {error}", document.display()))?;
                let name = args["name"].as_str().map(str::to_string);
                let name =
                    name.or_else(|| document.file_stem().and_then(|stem| stem.to_str()).map(str::to_string)).unwrap_or_else(|| "Imported".into());
                let mut report = Report::default();
                let event = interchange::read(&craft_timeline::decode_text(&bytes), format, &name, &mut library, &mut report)
                    .map_err(|error| format!("{}: {error}", document.display()))?;
                let said =
                    format!("event {}: {} media, {} sequences{}", library.events.len(), event.assets.len(), event.sequences.len(), notes(&report));
                library.events.push(event);
                self.keep(args, &library)?;
                text(said)
            }
            other => Err(format!("unknown tool `{other}`")),
        }
    }
}

fn notes(report: &Report) -> String {
    report.entries.iter().map(|entry| format!("\nnote: {}", entry.message)).collect()
}

/// A place in a list, 0 when left out.
fn index(args: &Value, key: &str) -> Result<usize, String> {
    match &args[key] {
        Value::Null => Ok(0),
        value => value.as_u64().and_then(|index| usize::try_from(index).ok()).ok_or_else(|| format!("`{key}` must be a whole number, 0 or more")),
    }
}

/// A time in seconds, `None` when left out.
fn seconds(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match &args[key] {
        Value::Null => Ok(None),
        value => match value.as_f64() {
            Some(seconds) if seconds.is_finite() && (0.0..=1.0e6).contains(&seconds) => Ok(Some(seconds)),
            _ => Err(format!("`{key}` must be a number of seconds, 0 or more")),
        },
    }
}

fn event_mut<'a>(library: &'a mut Library, args: &Value) -> Result<&'a mut Event, String> {
    let event = index(args, "event")?;
    library.events.get_mut(event).ok_or_else(|| format!("the library has no event {event}"))
}

fn sequence_of<'a>(library: &'a Library, args: &Value) -> Result<(&'a Event, &'a Sequence), String> {
    let (event, sequence) = (index(args, "event")?, index(args, "sequence")?);
    let Some(from) = library.events.get(event) else { return Err(format!("the library has no event {event}")) };
    let Some(sequence) = from.sequences.get(sequence) else { return Err(format!("event {event} has no sequence {sequence}")) };
    Ok((from, sequence))
}

impl Tools for Agent {
    fn instructions(&self) -> String {
        format!(
            "CutCraft edits video as libraries: a library file holds events, an event holds media and sequences, and a sequence is a spine of \
             nodes with others attached above and below it. Every tool names the library file it works on. Read `library_info` for the numbers \
             of events, media, sequences and nodes, and `edit_examples` for how each edit is written. Look at your work with `frame`. {}",
            self.roots.describe()
        )
    }

    fn list(&mut self) -> Vec<Value> {
        let library = || string("The library file, such as work.cutcraft");
        let place = |what: &str| json!({"type": "integer", "minimum": 0, "description": format!("Which {what}, counted from 0. 0 when left out")});
        let number = |what: &str| json!({"type": "number", "description": what});
        let whole = |what: &str| json!({"type": "integer", "description": what});
        vec![
            tool(
                "library_new",
                "New library",
                "Make an empty library file. Refused if the file exists.",
                object(json!({"library": library(), "name": string("The library's name")}), &["library", "name"]),
                Effect::Files,
            ),
            tool(
                "library_info",
                "Library",
                "Everything in a library, as JSON: its events, their media and sequences, and every node with its number and settings. A colour look is listed by its number, name and size, without its table.",
                object(json!({"library": library()}), &["library"]),
                Effect::ReadOnly,
            ),
            tool(
                "add_event",
                "Add event",
                "Add an event to a library.",
                object(json!({"library": library(), "name": string("The event's name")}), &["library", "name"]),
                Effect::Files,
            ),
            tool(
                "add_sequence",
                "Add sequence",
                "Add an empty sequence to an event.",
                object(
                    json!({
                        "library": library(),
                        "name": string("The sequence's name"),
                        "event": place("event"),
                        "width": whole("Picture width in pixels, 1920 when left out"),
                        "height": whole("Picture height in pixels, 1080 when left out"),
                        "rate": string("Frames per second, as a whole number or a fraction such as 30000/1001. 24 when left out"),
                    }),
                    &["library", "name"],
                ),
                Effect::Files,
            ),
            tool(
                "add_media",
                "Add media",
                "Add a movie, sound or still picture file to an event. The file is read for its length, picture and sound. Replies with the media's number.",
                object(json!({"library": library(), "file": string("The media file"), "event": place("event")}), &["library", "file"]),
                Effect::Files,
            ),
            tool(
                "sort_media",
                "Sort media",
                "Mark media as a favourite or rejected, and give it keywords to find it by. Replies with how it is marked now.",
                object(
                    json!({
                        "library": library(),
                        "media": {"type": "integer", "minimum": 0, "description": "The media's number, from `library_info`"},
                        "event": place("event"),
                        "rating": string("favourite, rejected or none. Left as it is when left out"),
                        "keywords": string("All the media's keywords, with commas between them. Left as they are when left out"),
                    }),
                    &["library", "media"],
                ),
                Effect::Files,
            ),
            tool(
                "add_look",
                "Add colour look",
                "Keep a colour look in an event, read from a look-up table file (.cube, .3dl or .look). Replies with its number, which the \
                 `setColour` edit's `look` puts a node through, as much as its `lookStrength` says.",
                object(
                    json!({
                        "library": library(),
                        "file": string("The look-up table file"),
                        "name": string("The look's name. The table's title or the file's name when left out"),
                        "event": place("event"),
                    }),
                    &["library", "file"],
                ),
                Effect::Files,
            ),
            tool(
                "make_proxy",
                "Make proxy",
                "Write a smaller movie of a piece of media for the window's preview to show in its place, and remember it as the media's \
                 proxy. Frames and movies made here always come from the media's own file.",
                object(
                    json!({
                        "library": library(),
                        "media": {"type": "integer", "minimum": 0, "description": "The media's number, from `library_info`"},
                        "movie": string("The proxy to write, ending in .mp4"),
                        "wide": whole("The proxy's width in pixels at most, 640 when left out"),
                        "event": place("event"),
                    }),
                    &["library", "media", "movie"],
                ),
                Effect::Files,
            ),
            tool(
                "find_media",
                "Find media",
                "The media of an event that a search finds: every word in its name or its keywords. The search can be kept with the event \
                 to be made again, or a kept one forgotten.",
                object(
                    json!({
                        "library": library(),
                        "words": string("The words to search for"),
                        "keep": {"type": "boolean", "description": "Keep the search with the event"},
                        "forget": {"type": "boolean", "description": "Forget the search, if it was kept"},
                        "event": place("event"),
                    }),
                    &["library", "words"],
                ),
                Effect::Files,
            ),
            tool(
                "relink_media",
                "Point media at another file",
                "Point media at another file: one found again after it was moved, or a better copy of the same thing. Refused when the file \
                 is shorter than what the sequences play of the media, or lacks the picture or sound the media had.",
                object(
                    json!({
                        "library": library(),
                        "media": {"type": "integer", "minimum": 0, "description": "The media's number, from `library_info`"},
                        "file": string("The media file"),
                        "event": place("event"),
                    }),
                    &["library", "media", "file"],
                ),
                Effect::Files,
            ),
            tool(
                "group_media",
                "Group media as angles",
                "Group media as angles of one moment, such as several cameras' takes of it. A node on the group shows one angle, and the \
                 `setAngle` edit switches it. Replies with the group's media number.",
                object(
                    json!({
                        "library": library(),
                        "name": string("The group's name"),
                        "media": {"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 1, "description": "The media numbers to group, from `library_info`"},
                        "offsets": {"type": "array", "items": {"type": "number", "minimum": 0}, "description": "How many seconds into each piece of media the group starts, in the same order: what lines them up. 0 for those left out"},
                        "bySound": {"type": "boolean", "description": "Line the media up by its sound instead of `offsets`: for recordings of the same moment that all have sound. Refused when the sound is not clearly the same"},
                        "event": place("event"),
                    }),
                    &["library", "media"],
                ),
                Effect::Files,
            ),
            tool(
                "sequence_as_media",
                "Sequence as media",
                "Make a sequence usable as media in the other sequences of its event. Replies with the media's number.",
                object(json!({"library": library(), "sequence": place("sequence"), "event": place("event")}), &["library"]),
                Effect::Files,
            ),
            tool(
                "edit",
                "Edit",
                "Make one edit to a sequence and write the library back. `edit_examples` shows how each edit is written.",
                object(
                    json!({
                        "library": library(),
                        "edit": {"type": "object", "description": "The edit, as `edit_examples` writes them"},
                        "event": place("event"),
                        "sequence": place("sequence"),
                    }),
                    &["library", "edit"],
                ),
                Effect::Files,
            ),
            tool("edit_examples", "Edit examples", "One of every edit a sequence takes, as JSON.", object(json!({}), &[]), Effect::ReadOnly),
            tool(
                "loudness",
                "Loudness",
                "How loud a sequence is, heard whole: its loudness in LUFS, its highest peak in dBTP and its range in LU, with what should \
                 be heard and is not. A long sequence takes a while.",
                object(json!({"library": library(), "event": place("event"), "sequence": place("sequence")}), &["library"]),
                Effect::ReadOnly,
            ),
            tool(
                "frame",
                "Frame",
                "The picture a sequence shows at a time, as a PNG, with what should be in it and is not.",
                object(
                    json!({
                        "library": library(),
                        "seconds": number("The time in the sequence, in seconds. 0 when left out"),
                        "event": place("event"),
                        "sequence": place("sequence"),
                        "wide": whole("The picture's width in pixels, 640 when left out"),
                    }),
                    &["library"],
                ),
                Effect::ReadOnly,
            ),
            tool(
                "write_movie",
                "Write movie",
                "Write a sequence as an MP4 file, H.264 picture and AAC sound, or its sound alone as a WAV file. Takes as long as the sequence is long, or longer.",
                object(
                    json!({
                        "library": library(),
                        "movie": string("The file to write: ending in .mp4 for a movie, in .wav for the sound alone"),
                        "event": place("event"),
                        "sequence": place("sequence"),
                        "wide": whole("The movie's width in pixels when narrower than the sequence"),
                        "quality": {"type": "string", "enum": ["small", "good", "best"], "description": "How closely the picture is kept. good when left out"},
                        "from": number("Where the movie starts in the sequence, in seconds"),
                        "until": number("Where it ends, in seconds: the sequence's end when left out"),
                    }),
                    &["library", "movie"],
                ),
                Effect::Files,
            ),
            tool(
                "read_captions",
                "Read captions",
                "Read a caption file (.srt, .vtt and others) as a sequence's captions, in place of those it has. The `setCaptions` edit sets \
                 them directly, and `burnCaptions` draws them into the picture.",
                object(
                    json!({
                        "library": library(),
                        "file": string("The caption file"),
                        "event": place("event"),
                        "sequence": place("sequence"),
                    }),
                    &["library", "file"],
                ),
                Effect::Files,
            ),
            tool(
                "write_timeline",
                "Write timeline document",
                "Write a sequence as a timeline document, or its captions as a caption file, by the file's extension. Replies with what the document does not keep.",
                object(
                    json!({
                        "library": library(),
                        "document": string("The file to write, ending in .otio, .fcpxml, .xml (XMEML) or .edl (an edit decision list, which keeps little); or in .srt, .vtt or another caption file's ending, for the captions alone"),
                        "event": place("event"),
                        "sequence": place("sequence"),
                    }),
                    &["library", "document"],
                ),
                Effect::Files,
            ),
            tool(
                "read_timeline",
                "Read timeline document",
                "Read an FCPXML or OpenTimelineIO document into a new event of the library. Replies with what was not kept.",
                object(
                    json!({
                        "library": library(),
                        "document": string("The file to read, ending in .otio, .fcpxml or .xml (XMEML)"),
                        "name": string("The new event's name: the file's name when left out"),
                    }),
                    &["library", "document"],
                ),
                Effect::Files,
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.run(name, args).unwrap_or_else(|error| text_result(error, true))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn said(result: &Value) -> String {
        result["content"].as_array().unwrap().iter().filter_map(|block| block["text"].as_str()).collect()
    }

    #[test]
    fn an_agent_builds_and_sees_a_sequence_and_touches_nothing_outside_its_roots() {
        let base = std::env::temp_dir().join(format!("cutcraft-agent-{}", std::process::id()));
        let (inside, outside) = (base.join("inside"), base.join("outside"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        // Without both kinds of root there is no agent.
        assert!(Roots::required(&[], std::slice::from_ref(&inside)).is_err() && Roots::required(std::slice::from_ref(&inside), &[]).is_err());
        let mut agent = Agent::new(Roots::required(std::slice::from_ref(&inside), std::slice::from_ref(&inside)).unwrap());
        let library = inside.join("work.cutcraft");
        let library = library.to_str().unwrap();
        let mut call = |name: &str, args: Value| {
            craft_mcp_server::check_arguments(&agent.list(), name, &args).unwrap();
            let result = agent.call(name, &args);
            (result["isError"] == true, said(&result), result)
        };

        assert!(!call("library_new", json!({"library": library, "name": "Work"})).0);
        assert!(!call("add_event", json!({"library": library, "name": "Day one"})).0);
        assert!(!call("add_sequence", json!({"library": library, "name": "Cut", "width": 320, "height": 180})).0);
        // One of the examples, as the agent would read and send it: a title appended to the spine.
        let examples = call("edit_examples", json!({})).1;
        let title = json!({"edit": "append", "node": {"id": 0, "name": "Words", "content": {"kind": "title", "text": "HELLO"},
            "duration": craft_timeline::TICKS_PER_SECOND, "enabled": true, "gainDb": 0.0, "opacity": 1.0}});
        assert!(examples.contains("\"edit\":\"append\""));
        let (failed, text, _) = call("edit", json!({"library": library, "edit": title}));
        assert!(!failed, "{text}");
        assert!(call("library_info", json!({"library": library})).1.contains("HELLO"));
        let (failed, text, frame) = call("frame", json!({"library": library, "seconds": 0.5, "wide": 160}));
        assert!(!failed && text.contains("160x90"), "{text}");
        assert_eq!(frame["content"][0]["mimeType"], "image/png");
        assert!(call("loudness", json!({"library": library})).1.contains("silent"), "a title makes no sound");
        // A wrong edit is said, and changes nothing.
        let (failed, text, _) = call("edit", json!({"library": library, "edit": {"edit": "delete", "id": 99}}));
        assert!(failed && text.contains("99"), "{text}");

        // Outside the roots: no library is made, no file is taken as media, no movie or document is written, and a
        // library that names media outside is not drawn.
        let secret = outside.join("secret.mp4");
        std::fs::write(&secret, b"not for the agent").unwrap();
        let elsewhere = outside.join("other.cutcraft");
        assert!(call("library_new", json!({"library": elsewhere.to_str().unwrap(), "name": "Out"})).0);
        assert!(!elsewhere.exists());
        assert!(call("add_media", json!({"library": library, "file": secret.to_str().unwrap()})).0);
        assert!(call("write_movie", json!({"library": library, "movie": outside.join("out.mp4").to_str().unwrap()})).0);
        assert!(call("write_timeline", json!({"library": library, "document": outside.join("out.otio").to_str().unwrap()})).0);
        assert!(call("library_info", json!({"library": inside.join("..").join("outside").join("other.cutcraft").to_str().unwrap()})).0);
        let mut named = super::super::read(Path::new(library)).unwrap();
        let id = named.take_asset_id();
        named.events[0].assets.push(Asset {
            id,
            name: "Secret".into(),
            path: Some(secret.to_str().unwrap().into()),
            duration: Tick::from_seconds_f64(1.0),
            video: None,
            audio: None,
            keywords: Vec::new(),
            rating: Default::default(),
            sequence: None,
            angles: Vec::new(),
            proxy: None,
        });
        super::super::write(Path::new(library), &named).unwrap();
        let (failed, text, _) = call("frame", json!({"library": library}));
        assert!(failed && text.contains("Secret"), "{text}");
        // Media is marked by its number; what cannot be done is said, and marks nothing.
        let (failed, text, _) =
            call("sort_media", json!({"library": library, "media": id.0, "rating": "rejected", "keywords": "night, , Night, rain"}));
        assert!(!failed && text.contains("rejected") && text.contains("night, rain"), "{text}");
        assert!(call("sort_media", json!({"library": library, "media": id.0, "rating": "splendid"})).0);
        assert!(call("sort_media", json!({"library": library, "media": 999, "rating": "favourite"})).0);
        assert!(call("sort_media", json!({"library": library, "media": id.0})).0);
        // A colour look comes from a table file inside the roots, and is listed with the library.
        let cube = inside.join("plain.cube");
        std::fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n").unwrap();
        let (failed, text, _) = call("add_look", json!({"library": library, "file": cube.to_str().unwrap()}));
        assert!(!failed && text.starts_with("look 1: plain"), "{text}");
        let info = call("library_info", json!({"library": library})).1;
        assert!(info.contains("\"name\": \"plain\"") || info.contains("\"name\":\"plain\""), "{info}");
        assert!(info.contains("\"data\": []") || info.contains("\"data\":[]"), "the table itself is left out: {info}");
        assert!(call("add_look", json!({"library": library, "file": secret.to_str().unwrap()})).0);
        // Captions come in from a file inside the roots and go out as another kind of file, and nowhere else.
        let subtitles = inside.join("words.srt");
        std::fs::write(&subtitles, "1\n00:00:00,000 --> 00:00:00,800\nHello\n").unwrap();
        let (failed, text, _) = call("read_captions", json!({"library": library, "file": subtitles.to_str().unwrap()}));
        assert!(!failed && text.starts_with("1 captions"), "{text}");
        assert!(!call("edit", json!({"library": library, "edit": {"edit": "burnCaptions", "on": true}})).0);
        let out = inside.join("words.vtt");
        assert!(!call("write_timeline", json!({"library": library, "document": out.to_str().unwrap()})).0);
        assert!(std::fs::read_to_string(&out).unwrap().contains("Hello"));
        assert!(call("write_timeline", json!({"library": library, "document": outside.join("words.vtt").to_str().unwrap()})).0);
        assert!(call("read_captions", json!({"library": library, "file": secret.to_str().unwrap()})).0);
        // No proxy is written outside the roots, nor for media whose file is outside them.
        assert!(call("make_proxy", json!({"library": library, "media": id.0, "movie": outside.join("small.mp4").to_str().unwrap()})).0);
        assert!(call("make_proxy", json!({"library": library, "media": id.0, "movie": inside.join("small.mp4").to_str().unwrap()})).0);
        assert!(!inside.join("small.mp4").exists());
        // Media is not pointed at a file outside the roots, nor at one that is not there.
        assert!(call("relink_media", json!({"library": library, "media": id.0, "file": secret.to_str().unwrap()})).0);
        assert!(call("relink_media", json!({"library": library, "media": id.0, "file": inside.join("gone.mp4").to_str().unwrap()})).0);
        // Media is found by its keywords, and the search kept once.
        let (failed, text, _) = call("find_media", json!({"library": library, "words": "RAIN", "keep": true}));
        assert!(!failed && text.contains("Secret"), "{text}");
        assert!(call("find_media", json!({"library": library, "words": "rain", "keep": true})).0, "kept already");
        assert_eq!(call("find_media", json!({"library": library, "words": "snow"})).1, "nothing found");
        // Media is grouped as angles by its numbers; a group of media there is not is refused.
        let (failed, text, _) = call("group_media", json!({"library": library, "name": "Scene", "media": [id.0, id.0], "offsets": [0, 0.5]}));
        assert!(!failed && text.starts_with("media "), "{text}");
        assert!(call("group_media", json!({"library": library, "media": [999]})).0);
        // Lined up by sound, a file outside the roots is not read.
        let (failed, text, _) = call("group_media", json!({"library": library, "media": [id.0, id.0], "bySound": true}));
        assert!(failed && text.contains("Secret"), "{text}");
        assert!(call("group_media", json!({"library": library, "media": [id.0], "offsets": [30]})).0, "past the media's end");
        let kept = &super::super::read(Path::new(library)).unwrap().events[0].assets[0];
        assert_eq!((kept.rating, kept.keywords.len()), (cutcraft_doc::Rating::Rejected, 2));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1, "nothing was written outside");
        let _ = std::fs::remove_dir_all(&base);
    }
}
