//! CutCraft without the window. Every command reads a library file, does one thing and, when it
//! changed the library, writes the file back in one step.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod agent;

use clap::{Parser, Subcommand};
use craft_timeline::Report;
use cutcraft_doc::interchange::{self, Document as TimelineDocument};
use cutcraft_doc::{Asset, AudioInfo, Document, Edit, Event, Format, FrameRate, Library, Sequence, SequenceRef, VideoInfo};

#[derive(Parser)]
#[command(name = "cutcraft-cli", version, about = "CutCraft without the window")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Make an empty library file. Refuses to replace a file that exists.
    New {
        library: PathBuf,
        #[arg(long, default_value = "Untitled")]
        name: String,
    },
    /// List the events, media and sequences of a library.
    Info {
        library: PathBuf,
        /// Print the whole library as JSON instead.
        #[arg(long)]
        json: bool,
    },
    /// Add an event.
    AddEvent { library: PathBuf, name: String },
    /// Add a sequence to an event.
    AddSequence {
        library: PathBuf,
        name: String,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 1920)]
        width: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
        /// Frames per second, as a whole number or a fraction such as 30000/1001.
        #[arg(long, default_value = "24")]
        rate: String,
    },
    /// Mark media while sorting it: as a favourite or rejected, and with keywords to find it by.
    Sort {
        library: PathBuf,
        /// The media's number, as `info` prints it.
        media: u64,
        #[arg(long, default_value_t = 0)]
        event: usize,
        /// favourite, rejected or none.
        #[arg(long)]
        rating: Option<String>,
        /// The media's keywords, with commas between them. An empty text takes them all away.
        #[arg(long)]
        keywords: Option<String>,
    },
    /// Keep a colour look in an event, read from a look-up table file (.cube, .3dl or .look), and print its number.
    /// A node is put through it with the `setColour` edit's `look`.
    AddLook {
        library: PathBuf,
        file: PathBuf,
        /// The look's name: the table's title, or the file's name, when left out.
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value_t = 0)]
        event: usize,
    },
    /// Write a smaller movie of a piece of media for the window's preview to show in its place, and remember it as
    /// the media's proxy. What is written as a movie always comes from the media's own file.
    Proxy {
        library: PathBuf,
        /// The media's number, as `info` prints it.
        media: u64,
        /// The proxy to write, an .mp4 movie.
        movie: PathBuf,
        /// The proxy's width in pixels, at most.
        #[arg(long, default_value_t = 640)]
        wide: u32,
        #[arg(long, default_value_t = 0)]
        event: usize,
    },
    /// List the media of an event that a search finds: every word in its name or its keywords. The search can be
    /// kept with the event to be made again, or a kept one forgotten.
    Find {
        library: PathBuf,
        /// The words to search for.
        words: String,
        #[arg(long, default_value_t = 0)]
        event: usize,
        /// Keep the search with the event.
        #[arg(long, conflicts_with = "forget")]
        keep: bool,
        /// Forget the search, if it was kept.
        #[arg(long)]
        forget: bool,
    },
    /// Point media at another file: one found again after it was moved, or a better copy of the same thing.
    Relink {
        library: PathBuf,
        /// The media's number, as `info` prints it.
        media: u64,
        /// The file the media is now.
        file: PathBuf,
        #[arg(long, default_value_t = 0)]
        event: usize,
    },
    /// Group media as angles of one moment, such as several cameras' takes of it, and print the group's number. A
    /// node on the group shows one angle and can be switched to another with the `setAngle` edit.
    Group {
        library: PathBuf,
        name: String,
        /// The numbers of the media to group, as `info` prints them.
        #[arg(required = true)]
        media: Vec<u64>,
        /// How many seconds into each piece of media the group starts, in the same order, with commas between:
        /// what lines them up. All 0 when left out.
        #[arg(long, conflicts_with = "by_sound")]
        offsets: Option<String>,
        /// Line the media up by its sound instead: for recordings of the same moment that all have sound.
        #[arg(long)]
        by_sound: bool,
        #[arg(long, default_value_t = 0)]
        event: usize,
    },
    /// Make a sequence usable as media in the other sequences of its event, and print the media's number.
    Nest {
        library: PathBuf,
        /// The sequence, by its place in the event.
        sequence: usize,
        #[arg(long, default_value_t = 0)]
        event: usize,
    },
    /// Add a media file to an event. An MP4 or QuickTime file is read for its length, picture and sound.
    /// With `--seconds`, the file is not opened and the media is as described.
    AddMedia {
        library: PathBuf,
        path: String,
        #[arg(long, default_value_t = 0)]
        event: usize,
        /// Length in seconds, to describe the media instead of reading the file.
        #[arg(long)]
        seconds: Option<f64>,
        /// The picture, as WIDTHxHEIGHT. Leave out for sound only.
        #[arg(long)]
        picture: Option<String>,
        #[arg(long, default_value = "24")]
        rate: String,
        /// Sound channels. 0 for none.
        #[arg(long, default_value_t = 2)]
        channels: u32,
    },
    /// Apply one edit, given as JSON, to a sequence. `cutcraft-cli edits` lists the edits.
    Edit {
        library: PathBuf,
        edit: String,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
    },
    /// Print an example of every edit as JSON.
    Edits,
    /// Read a timeline document (.otio, .fcpxml, .xml or .edl) into a new event.
    Import {
        library: PathBuf,
        document: PathBuf,
        /// The event's name. The document's file name when left out.
        #[arg(long)]
        name: Option<String>,
    },
    /// Write a sequence as a movie in an MP4 file: H.264 picture and, when it has any, AAC sound. A file name ending
    /// in .wav gets the sound alone.
    Render {
        library: PathBuf,
        movie: PathBuf,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
        /// The movie's width in pixels, when narrower than the sequence. The height keeps the shape.
        #[arg(long)]
        wide: Option<u32>,
        /// How closely the picture is kept: small, good or best. A closer one is a larger file.
        #[arg(long, default_value = "good")]
        quality: String,
        /// Where in the sequence the movie starts, in seconds.
        #[arg(long, default_value_t = 0.0)]
        from: f64,
        /// Where it ends, in seconds: the sequence's end when left out.
        #[arg(long)]
        until: Option<f64>,
    },
    /// Measure how loud a sequence is, heard whole: its loudness in LUFS, its highest peak and its range.
    Loudness {
        library: PathBuf,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
    },
    /// Write the picture a sequence shows at one time as a PNG file.
    Frame {
        library: PathBuf,
        picture: PathBuf,
        /// The time in the sequence, in seconds.
        #[arg(long, default_value_t = 0.0)]
        seconds: f64,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
        /// The picture's width in pixels, when narrower than the sequence. The height keeps the shape.
        #[arg(long)]
        wide: Option<u32>,
    },
    /// Serve the Model Context Protocol on standard input and output, for an agent to work with libraries. Files are
    /// read only inside the read roots and written only inside the write roots; it does not start without both.
    Mcp {
        /// A folder files may be read in. May be given more than once.
        #[arg(long = "automation-read-root")]
        read: Vec<PathBuf>,
        /// A folder files may be written in. May be given more than once.
        #[arg(long = "automation-write-root")]
        write: Vec<PathBuf>,
    },
    /// Read a caption file (.srt, .vtt and others) as a sequence's captions, in place of those it has.
    Captions {
        library: PathBuf,
        file: PathBuf,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
    },
    /// Write a sequence as a timeline document (.otio, .fcpxml, .xml or .edl), or its captions as a caption file
    /// (.srt, .vtt and others), by the output's extension.
    Export {
        library: PathBuf,
        document: PathBuf,
        #[arg(long, default_value_t = 0)]
        event: usize,
        #[arg(long, default_value_t = 0)]
        sequence: usize,
    },
}

fn read(path: &Path) -> Result<Library, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Library::from_json(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn write(path: &Path, library: &Library) -> Result<(), String> {
    let text = library.to_json().map_err(|error| error.to_string())?;
    craft_atomic::atomic_write(path, text.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

fn rate(text: &str) -> Result<FrameRate, String> {
    let (num, den) = text.split_once('/').unwrap_or((text, "1"));
    match (num.trim().parse::<i64>(), den.trim().parse::<i64>()) {
        (Ok(num), Ok(den)) if num > 0 && den > 0 && num / den <= 1000 => Ok(FrameRate::new(num, den)),
        _ => Err(format!("\"{text}\" is not a frame rate")),
    }
}

fn document_format(path: &Path) -> Result<TimelineDocument, String> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .and_then(TimelineDocument::from_extension)
        .ok_or_else(|| format!("{}: the extension must be .otio, .fcpxml, .xml or .edl", path.display()))
}

/// How loud `sequence` is, in words, with what should be heard and is not.
fn loudness_of(event: &Event, sequence: &Sequence) -> String {
    match cutcraft_render::loudness(event, sequence, |_, _| true) {
        Some(loudness) => {
            let notes: String = loudness.notes.iter().map(|note| format!("\nnot heard: {note}")).collect();
            format!("\"{}\": {}{notes}", sequence.name, loudness.said())
        }
        None => "stopped".to_string(),
    }
}

/// The ending of `path`'s name, if it is that of a caption file.
fn caption_ending(path: &Path) -> Option<String> {
    let ending = path.extension()?.to_str()?.to_ascii_lowercase();
    cutcraft_doc::captions::endings().contains(&ending.as_str()).then_some(ending)
}

/// Reads the caption file at `file` as `sequence`'s captions, in place of those it has, and says what was read.
fn captions_in(sequence: &mut Sequence, file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let (captions, notes) = cutcraft_doc::captions::read(&bytes, file.extension().and_then(|ending| ending.to_str()))
        .map_err(|error| format!("{}: {error}", file.display()))?;
    let count = captions.len();
    match sequence.apply(Edit::SetCaptions { captions }, &cutcraft_doc::MediaLengths::new()) {
        Ok(_) | Err(cutcraft_doc::EditError::NothingToDo) => {}
        Err(error) => return Err(error.to_string()),
    }
    let notes: String = notes.iter().map(|note| format!("\nnote: {note}")).collect();
    Ok(format!("{count} captions{notes}"))
}

/// Writes `sequence`'s captions as the caption file at `file`, of the kind its name ends in.
fn captions_out(sequence: &Sequence, file: &Path) -> Result<String, String> {
    if sequence.captions.is_empty() {
        return Err(format!("\"{}\" has no captions to write", sequence.name));
    }
    let ending = caption_ending(file).ok_or_else(|| format!("{}: not the name of a caption file", file.display()))?;
    let bytes = cutcraft_doc::captions::write(&sequence.captions, &ending, sequence.format.rate)?;
    craft_atomic::atomic_write(file, &bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(format!("Wrote {} captions to {}", sequence.captions.len(), file.display()))
}

fn print_report(report: &Report) {
    for entry in &report.entries {
        let times = if entry.count > 1 { format!(" ({} times)", entry.count) } else { String::new() };
        eprintln!("note: {}{times}", entry.message);
    }
}

/// Groups media of an event as angles, each starting `offsets` seconds into its media (0 where none is given).
fn group(library: &mut Library, event: usize, name: &str, media: &[u64], offsets: &[f64]) -> Result<cutcraft_doc::AssetId, String> {
    if offsets.len() > media.len() || offsets.iter().any(|offset| !offset.is_finite() || *offset < 0.0) {
        return Err("give one offset for each piece of media at most, each 0 seconds or more".into());
    }
    let angles = media.iter().enumerate().map(|(index, media)| cutcraft_doc::Angle {
        asset: cutcraft_doc::AssetId(*media),
        offset: cutcraft_doc::Tick::from_seconds_f64(offsets.get(index).copied().unwrap_or(0.0)),
    });
    let angles: Vec<_> = angles.collect();
    let id = library.take_asset_id();
    let Some(into) = library.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
    into.group_media(id, name, angles).ok_or_else(|| {
        "the media could not be grouped: each must be media of the event that is not itself a group, and all must have a moment in common".to_string()
    })
}

/// How many seconds into each piece of `media` the stretch they all hold begins, found by their sound. `allowed`
/// is asked about each file before it is read.
fn by_sound_of(library: &Library, event: usize, media: &[u64], allowed: impl Fn(&Path) -> Result<(), String>) -> Result<Vec<f64>, String> {
    let Some(event) = library.events.get(event) else { return Err(format!("the library has no event {event}")) };
    let mut files = Vec::new();
    for number in media {
        let Some(asset) = event.asset(cutcraft_doc::AssetId(*number)) else { return Err(format!("the event has no media {number}")) };
        let Some(path) = asset.path.as_deref().filter(|_| asset.audio.is_some()) else {
            return Err(format!("\"{}\" has no file with sound to line it up by", asset.name));
        };
        allowed(Path::new(path))?;
        files.push(Path::new(path));
    }
    cutcraft_media::files_lined_up(&files)
}

/// Marks media of `event` as the words say, and says how it is marked now.
fn sort(event: &mut Event, media: u64, rating: Option<&str>, keywords: Option<&str>) -> Result<String, String> {
    let rating = match rating {
        None => None,
        Some("favourite" | "favorite") => Some(cutcraft_doc::Rating::Favorite),
        Some("rejected") => Some(cutcraft_doc::Rating::Rejected),
        Some("none") => Some(cutcraft_doc::Rating::Unrated),
        Some(other) => return Err(format!("\"{other}\" is not a rating: favourite, rejected or none")),
    };
    if rating.is_none() && keywords.is_none() {
        return Err("give a rating, keywords, or both".into());
    }
    let id = cutcraft_doc::AssetId(media);
    if !event.sort_media(id, rating, keywords.map(Asset::keywords_of)) {
        return Err(format!("the event has no media {media}"));
    }
    Ok(event.asset(id).map(sorted).unwrap_or_default())
}

/// Reads the look-up table file at `file` and keeps it in `event` as a colour look, and says its number.
fn add_look(event: &mut Event, file: &Path, name: Option<&str>) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let file_name = file.file_name().and_then(|name| name.to_str()).unwrap_or("");
    let (title, size, data) = cutcraft_doc::looks::read(file_name, &bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    let stem = file.file_stem().and_then(|stem| stem.to_str()).unwrap_or("Look");
    let name = name.map(str::to_string).or(Some(title).filter(|title| !title.trim().is_empty())).unwrap_or_else(|| stem.to_string());
    let id = event.add_look(&name, size, data).ok_or_else(|| format!("{}: not a table CutCraft can keep", file.display()))?;
    Ok(format!("look {id}: {name} ({size} steps)"))
}

/// Writes a proxy of `media` to `movie`, remembers it as the media's, and says what was written.
fn proxy(event: &mut Event, media: u64, movie: &Path, wide: u32) -> Result<String, String> {
    let id = cutcraft_doc::AssetId(media);
    let Some(path) = movie.to_str().map(str::to_string) else { return Err("the movie's path is not text".into()) };
    let done = cutcraft_render::make_proxy(event, id, movie, wide, |_, _| true).map_err(|error| format!("{}: {error}", movie.display()))?;
    if !event.set_proxy(id, Some(path)) {
        return Err(format!("the event has no media {media} with a file of its own"));
    }
    Ok(format!("media {media} has the proxy {} ({})", movie.display(), done.said()))
}

/// The media of `event` that `words` find, one to a line, after keeping or forgetting the search if asked.
fn find(event: &mut Event, words: &str, keep: bool, forget: bool) -> Result<String, String> {
    if keep && !event.keep_search(words) {
        return Err("the search has no words, is kept already, or the event keeps as many as it can".into());
    }
    if forget && !event.forget_search(words) {
        return Err("no such search is kept".into());
    }
    let found: Vec<String> = event
        .assets
        .iter()
        .filter(|asset| asset.found_by(words))
        .map(|asset| format!("media {}: {} ({})", asset.id.0, asset.name, sorted(asset)))
        .collect();
    Ok(if found.is_empty() { "nothing found".to_string() } else { found.join("\n") })
}

/// Points media at `file`, and says what it is now.
fn relink(event: &mut Event, media: u64, file: &Path) -> Result<String, String> {
    let (duration, video, audio) = facts(file)?;
    let Some(path) = file.to_str().map(str::to_string) else { return Err("the file's path is not text".into()) };
    event.relink(cutcraft_doc::AssetId(media), path, duration, video, audio)?;
    Ok(format!("media {media} is {} ({:.2} s)", file.display(), duration.seconds()))
}

/// How a piece of media is marked, in a few words.
fn sorted(asset: &Asset) -> String {
    let rating = match asset.rating {
        cutcraft_doc::Rating::Unrated => "not rated",
        cutcraft_doc::Rating::Favorite => "favourite",
        cutcraft_doc::Rating::Rejected => "rejected",
    };
    if asset.keywords.is_empty() { rating.to_string() } else { format!("{rating}, keywords: {}", asset.keywords.join(", ")) }
}

fn info(library: &Library) {
    println!("{} ({} events)", library.name, library.events.len());
    for (index, event) in library.events.iter().enumerate() {
        println!("event {index}: {}", event.name);
        for asset in &event.assets {
            let picture = asset.video.map_or("no picture".to_string(), |video| format!("{}x{} at {}", video.width, video.height, video.rate.label()));
            let sound = asset.audio.map_or("no sound".to_string(), |audio| format!("{} channels", audio.channels));
            let proxy = if asset.proxy.is_some() { "; has a proxy" } else { "" };
            println!("  media {}: {} ({:.2} s, {picture}, {sound}; {}{proxy})", asset.id.0, asset.name, asset.duration.seconds(), sorted(asset));
        }
        for search in &event.searches {
            println!("  kept search: {search}");
        }
        for look in &event.looks {
            println!("  look {}: {} ({} steps)", look.id, look.name, look.size);
        }
        for (at, sequence) in event.sequences.iter().enumerate() {
            let format = sequence.format;
            println!(
                "  sequence {at}: {} ({}x{} at {}, {:.2} s)",
                sequence.name,
                format.width,
                format.height,
                format.rate.label(),
                sequence.extent().seconds()
            );
            for placed in sequence.placed() {
                let lane = if placed.lane == 0 { "spine".to_string() } else { format!("lane {:+}", placed.lane) };
                println!(
                    "    node {}: {} [{lane}] at {:.2} s for {:.2} s",
                    placed.node.id.0,
                    placed.node.name,
                    placed.start.seconds(),
                    placed.node.duration.seconds()
                );
            }
        }
    }
}

/// One of every edit, to show how each is written.
fn examples() -> Vec<Edit> {
    use cutcraft_doc::{AssetId, Content, Edge, Node, NodeId, Tick};
    let second = Tick::from_seconds_f64(1.0);
    let node = Node::new("Clip", Content::Media { asset: AssetId(1), source_in: Tick::ZERO }, second);
    let id = NodeId(1);
    vec![
        Edit::Append { node: node.clone() },
        Edit::Insert { at: second, node: node.clone() },
        Edit::Overwrite { at: second, node: node.clone() },
        Edit::Attach { at: second, lane: 1, node: Node::new("Title", Content::Title { text: "Hello".into() }, second) },
        Edit::Delete { id },
        Edit::Lift { id },
        Edit::Cut { at: second, all: false },
        Edit::Trim { id, edge: Edge::End, delta: second },
        Edit::Roll { id, delta: second },
        Edit::Slip { id, delta: second },
        Edit::Freeze { at: second, duration: second },
        Edit::RemoveRange { from: second, until: second + second, close: true },
        Edit::Slide { id, delta: second },
        Edit::Reorder { id, to: 0 },
        Edit::MoveAttached { id, at: second, lane: -1 },
        Edit::SetEnabled { id, enabled: false },
        Edit::SetGain { id, gain_db: -6.0 },
        Edit::Fit { from: second, until: second + second + second, node: node.clone() },
        Edit::SetCaptions { captions: vec![cutcraft_doc::Caption { start: second, end: second + second, text: "Hello".into() }] },
        Edit::BurnCaptions { on: true },
        Edit::SetEffects {
            id,
            effects: vec![
                cutcraft_doc::Effect::Blur { amount: 0.5 },
                cutcraft_doc::Effect::Key { colour: [0, 200, 0], reach: 0.3, soft: 0.1 },
                cutcraft_doc::Effect::Mask { square: false, x: 0.0, y: 0.0, width: 0.6, height: 0.6, feather: 0.1, outside: false },
            ],
        },
        Edit::SetTone { id, tone: cutcraft_doc::Tone { pan: -0.5, low_cut: 80.0, mid_db: 3.0, even: 0.5, ..Default::default() } },
        Edit::SetOpacity { id, opacity: 0.5 },
        Edit::SetPlacement { id, placement: cutcraft_doc::Placement { x: 0.25, y: -0.25, scale: 0.5, rotation: 15.0 } },
        Edit::SetCrop { id, crop: cutcraft_doc::Crop { left: 0.1, top: 0.0, right: 0.1, bottom: 0.0 } },
        Edit::SetColour {
            id,
            colour: cutcraft_doc::Colour {
                exposure: 0.5,
                contrast: 1.1,
                saturation: 0.9,
                warmth: 0.2,
                highlights: [1.1, 1.0, 0.9],
                ..Default::default()
            },
        },
        Edit::SetSpeed { id, speed: 2.0 },
        Edit::SetBackwards { id, backwards: true },
        Edit::SetAngle { id, angle: 1, sound: Some(0) },
        Edit::SetKeyframe { id, keyframe: cutcraft_doc::Keyframe { offset: Tick::ZERO, placement: Default::default(), opacity: 1.0 } },
        Edit::RemoveKeyframe { id, offset: Tick::ZERO },
        Edit::SetSmooth { id, smooth: true },
        Edit::AddTake { id, take: cutcraft_doc::Take { name: "Take 2".into(), content: Content::Title { text: "Again".into() } } },
        Edit::ChooseTake { id, take: 0 },
        Edit::RemoveTake { id, take: 0 },
        Edit::SetLevel { id, level: cutcraft_doc::Level { offset: second, gain_db: -12.0 } },
        Edit::RemoveLevel { id, offset: second },
        Edit::SetFades { id, fade_in: second, fade_out: Tick::ZERO },
        Edit::SetDissolve { id, duration: second },
        Edit::SetTransition { id, transition: cutcraft_doc::Transition::Wipe },
        Edit::SetRole { id, role: "dialogue".into() },
        Edit::Rename { id, name: "Wide".into() },
        Edit::SetTitle { id, text: "Hello".into() },
        Edit::SetTitleStyle {
            id,
            style: cutcraft_doc::TitleStyle { colour: [255, 220, 0], align: cutcraft_doc::Align::Left, backing: 0.5, outline: 0.5, shadow: 0.5 },
        },
        Edit::AddMarker { id, offset: Tick::ZERO, name: "Here".into() },
        Edit::RemoveMarker { id, offset: Tick::ZERO },
    ]
}

/// The length, picture and sound of the media file at `path`.
fn facts(path: &Path) -> Result<(cutcraft_doc::Tick, Option<VideoInfo>, Option<AudioInfo>), String> {
    let facts = cutcraft_media::probe(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let video = facts.picture.map(|(width, height, rate)| VideoInfo { width, height, rate });
    let audio = facts.sound.map(|(sample_rate, channels)| AudioInfo { sample_rate, channels });
    Ok((facts.duration, video, audio))
}

/// The frame `sequence` shows at `seconds`, no wider than `wide`, and that frame as a PNG file's bytes.
fn frame_png(event: &Event, sequence: &Sequence, seconds: f64, wide: u32) -> Result<(Vec<u8>, cutcraft_render::Frame), String> {
    let frame = cutcraft_render::Renderer::new().frame_within(event, sequence, cutcraft_doc::Tick::from_seconds_f64(seconds), wide);
    Ok((cutcraft_render::png(&frame)?, frame))
}

fn quality_of(name: &str) -> Result<cutcraft_render::Quality, String> {
    match name {
        "small" => Ok(cutcraft_render::Quality::Small),
        "good" => Ok(cutcraft_render::Quality::Good),
        "best" => Ok(cutcraft_render::Quality::Best),
        other => Err(format!("{other}: the quality is small, good or best")),
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Mcp { read, write } => agent::serve(&read, &write),
        Command::Loudness { library, event, sequence } => {
            let loaded = read(&library)?;
            let Some(from) = loaded.events.get(event) else { return Err(format!("the library has no event {event}")) };
            let Some(sequence) = from.sequences.get(sequence) else { return Err(format!("event {event} has no sequence {sequence}")) };
            println!("{}", loudness_of(from, sequence));
            Ok(())
        }
        Command::Frame { library, picture, seconds, event, sequence, wide } => {
            if picture.extension().and_then(|extension| extension.to_str()).is_none_or(|extension| !extension.eq_ignore_ascii_case("png")) {
                return Err(format!("{}: the extension must be .png", picture.display()));
            }
            if !seconds.is_finite() || seconds < 0.0 {
                return Err("the time must be a number of seconds, 0 or more".into());
            }
            let loaded = read(&library)?;
            let Some(from) = loaded.events.get(event) else { return Err(format!("the library has no event {event}")) };
            let Some(sequence) = from.sequences.get(sequence) else { return Err(format!("event {event} has no sequence {sequence}")) };
            let (png, frame) = frame_png(from, sequence, seconds, wide.unwrap_or(u32::MAX))?;
            craft_atomic::atomic_write(&picture, &png).map_err(|error| format!("{}: {error}", picture.display()))?;
            for note in &frame.notes {
                eprintln!("note: {note}");
            }
            println!("{}x{}", frame.width, frame.height);
            Ok(())
        }
        Command::New { library, name } => {
            let text = Library::new(name).to_json().map_err(|error| error.to_string())?;
            craft_atomic::write_new(&library, text.as_bytes()).map_err(|error| format!("{}: {error}", library.display()))
        }
        Command::Info { library, json } => {
            let library = read(&library)?;
            if json {
                println!("{}", library.to_json().map_err(|error| error.to_string())?);
            } else {
                info(&library);
            }
            Ok(())
        }
        Command::AddEvent { library, name } => {
            let mut loaded = read(&library)?;
            loaded.events.push(Event::new(name));
            write(&library, &loaded)
        }
        Command::Sort { library, media, event, rating, keywords } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            println!("{}", sort(into, media, rating.as_deref(), keywords.as_deref())?);
            write(&library, &loaded)
        }
        Command::AddLook { library, file, name, event } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            println!("{}", add_look(into, &file, name.as_deref())?);
            write(&library, &loaded)
        }
        Command::Proxy { library, media, movie, wide, event } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            println!("{}", proxy(into, media, &movie, wide)?);
            write(&library, &loaded)
        }
        Command::Find { library, words, event, keep, forget } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            println!("{}", find(into, &words, keep, forget)?);
            if keep || forget { write(&library, &loaded) } else { Ok(()) }
        }
        Command::Relink { library, media, file, event } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            println!("{}", relink(into, media, &file)?);
            write(&library, &loaded)
        }
        Command::Group { library, name, media, offsets, by_sound, event } => {
            let mut loaded = read(&library)?;
            let offsets = match offsets {
                None if by_sound => {
                    let found = by_sound_of(&loaded, event, &media, |_| Ok(()))?;
                    println!("offsets {}", found.iter().map(|offset| format!("{offset:.3}")).collect::<Vec<_>>().join(","));
                    found
                }
                None => Vec::new(),
                Some(text) => text
                    .split(',')
                    .map(|part| part.trim().parse::<f64>().map_err(|_| format!("\"{part}\" is not a number of seconds")))
                    .collect::<Result<_, _>>()?,
            };
            let id = group(&mut loaded, event, &name, &media, &offsets)?;
            println!("media {}", id.0);
            write(&library, &loaded)
        }
        Command::Nest { library, sequence, event } => {
            let mut loaded = read(&library)?;
            let id = loaded.take_asset_id();
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            let Some(id) = into.media_of_sequence(sequence, id) else { return Err(format!("event {event} has no sequence {sequence}")) };
            println!("media {}", id.0);
            write(&library, &loaded)
        }
        Command::AddSequence { library, name, event, width, height, rate: frames } => {
            let mut loaded = read(&library)?;
            let format = Format { width, height, rate: rate(&frames)?, ..Format::default() };
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            into.sequences.push(Sequence::new(name, format));
            write(&library, &loaded)
        }
        Command::AddMedia { library, path, event, seconds, picture, rate: frames, channels } => {
            let mut loaded = read(&library)?;
            let (duration, video, audio) = match seconds {
                None => facts(Path::new(&path))?,
                Some(seconds) => {
                    if !seconds.is_finite() || seconds <= 0.0 || seconds > 1.0e6 {
                        return Err("the length must be more than 0 seconds".into());
                    }
                    let frames = rate(&frames)?;
                    let video = match picture {
                        None => None,
                        Some(size) => match size.split_once('x').map(|(width, height)| (width.parse::<u32>(), height.parse::<u32>())) {
                            Some((Ok(width), Ok(height))) if width > 0 && height > 0 => Some(VideoInfo { width, height, rate: frames }),
                            _ => return Err(format!("\"{size}\" is not a picture size such as 1920x1080")),
                        },
                    };
                    let audio = (channels > 0).then_some(AudioInfo { sample_rate: 48_000, channels });
                    (frames.snap_nearest(cutcraft_doc::Tick::from_seconds_f64(seconds)), video, audio)
                }
            };
            if video.is_none() && audio.is_none() {
                return Err("media needs a picture, sound or both".into());
            }
            let id = loaded.take_asset_id();
            let name = Path::new(&path).file_name().and_then(|name| name.to_str()).unwrap_or(&path).to_string();
            let Some(into) = loaded.events.get_mut(event) else { return Err(format!("the library has no event {event}")) };
            into.assets.push(Asset {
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
            println!("media {}", id.0);
            write(&library, &loaded)
        }
        Command::Edit { library, edit, event, sequence } => {
            let edit: Edit = serde_json::from_str(&edit).map_err(|error| format!("the edit is not valid: {error}"))?;
            let mut document = Document::new(read(&library)?);
            document.edit(SequenceRef { event, sequence }, edit).map_err(|error| error.to_string())?;
            write(&library, document.library())
        }
        Command::Edits => {
            println!("Times are in ticks: {} to the second.", craft_timeline::TICKS_PER_SECOND);
            for example in examples() {
                println!("{}", serde_json::to_string(&example).map_err(|error| error.to_string())?);
            }
            Ok(())
        }
        Command::Import { library, document, name } => {
            let format = document_format(&document)?;
            let mut loaded = read(&library)?;
            let bytes = std::fs::read(&document).map_err(|error| format!("{}: {error}", document.display()))?;
            let text = craft_timeline::decode_text(&bytes);
            let name = name.or_else(|| document.file_stem().and_then(|stem| stem.to_str()).map(str::to_string)).unwrap_or_else(|| "Imported".into());
            let mut report = Report::default();
            let event =
                interchange::read(&text, format, &name, &mut loaded, &mut report).map_err(|error| format!("{}: {error}", document.display()))?;
            print_report(&report);
            println!("event {}: {} media, {} sequences", loaded.events.len(), event.assets.len(), event.sequences.len());
            loaded.events.push(event);
            write(&library, &loaded)
        }
        Command::Render { library, movie, event, sequence, wide, quality, from: starts, until } => {
            let quality = quality_of(&quality)?;
            if !starts.is_finite() || until.is_some_and(|until| !until.is_finite()) {
                return Err("the times must be numbers of seconds".into());
            }
            let delivery = cutcraft_render::Delivery {
                wide,
                quality,
                from: cutcraft_doc::Tick::from_seconds_f64(starts),
                until: until.map(cutcraft_doc::Tick::from_seconds_f64),
            };
            if cutcraft_render::written_as(&movie).is_none() {
                return Err(format!("{}: {}", movie.display(), cutcraft_render::WRITTEN));
            }
            let loaded = read(&library)?;
            let Some(from) = loaded.events.get(event) else { return Err(format!("the library has no event {event}")) };
            let Some(sequence) = from.sequences.get(sequence) else { return Err(format!("event {event} has no sequence {sequence}")) };
            let mut last = 0;
            let done = cutcraft_render::export_as(from, sequence, &movie, delivery, |frame, of| {
                let percent = frame * 100 / of.max(1);
                if percent / 10 != last / 10 {
                    eprintln!("{percent}%");
                }
                last = percent;
                true
            })
            .map_err(|error| format!("{}: {error}", movie.display()))?;
            for (note, frames) in &done.notes {
                eprintln!("note: {note} ({frames} frames)");
            }
            println!("{}", done.said());
            Ok(())
        }
        Command::Captions { library, file, event, sequence } => {
            let mut loaded = read(&library)?;
            let Some(into) = loaded.events.get_mut(event).and_then(|event| event.sequences.get_mut(sequence)) else {
                return Err(format!("the library has no sequence {sequence} in event {event}"));
            };
            println!("{}", captions_in(into, &file)?);
            write(&library, &loaded)
        }
        Command::Export { library, document, event, sequence } => {
            let loaded = read(&library)?;
            let Some(from) = loaded.events.get(event) else { return Err(format!("the library has no event {event}")) };
            let Some(sequence) = from.sequences.get(sequence) else { return Err(format!("event {event} has no sequence {sequence}")) };
            if caption_ending(&document).is_some() {
                println!("{}", captions_out(sequence, &document)?);
                return Ok(());
            }
            let format = document_format(&document)?;
            let mut report = Report::default();
            let text = interchange::write(from, sequence, format, &mut report).map_err(|error| error.to_string())?;
            print_report(&report);
            craft_atomic::atomic_write(&document, text.as_bytes()).map_err(|error| format!("{}: {error}", document.display()))
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cutcraft-cli: {error}");
            ExitCode::FAILURE
        }
    }
}
