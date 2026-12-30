//! Sequences to and from the timeline documents other editors read: FCPXML and OpenTimelineIO.
//!
//! The documents themselves are read and written by `craft-timeline`, which describes an edit as
//! tracks. This module turns a trackless sequence into tracks and back:
//!
//! - the spine is video track 1, and a gap is a hole in it;
//! - a node attached in lane `n` above the spine is on video track `n + 1`;
//! - a node attached below the spine is on a sound track past the ones the picture's sound uses;
//! - media with picture and sound is one clip on a video track linked to one on the sound track
//!   of the same number.
//!
//! Whatever a document cannot hold, or holds that a sequence cannot, is named in the [`Report`].

use std::collections::{BTreeMap, BTreeSet};

use craft_time::Tick;
use craft_timeline::build::{Imported, param, set_param};
use craft_timeline::fx::{OPACITY, Standard};
use craft_timeline::interchange::{
    AudioStreamInfo, Catalog, ClipId, ItemId, ItemKind, Label, Marker as TrackMarker, MarkerId, MarkerKind, MediaClip, MediaInfo, MediaKind,
    MediaRef, Param, ParamValue, Project, Sequence as TrackSequence, SequenceSettings, Track, TrackId, TrackItem, TrackKind, VideoStreamInfo,
};
use craft_timeline::{ExportOptions, FcpxmlVersion, Format as DocFormat, ImportOptions, Report};

use crate::edit::{Edit, MediaLengths};
use crate::model::{
    Asset, AssetId, AudioInfo, Colour, Content, Crop, Event, Format, Keyframe, Library, Marker, Node, Placement, Sequence, VideoInfo,
};
use crate::model::{TitleStyle, Transition};

/// The name CutCraft's own data goes under in documents that can carry it.
const NAMESPACE: &str = "cutcraft";

/// The document formats CutCraft reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    Fcpxml,
    Otio,
    /// The older XML interchange of track-based editors, whose root element is `xmeml`. Files end in `.xml`.
    Xmeml,
    /// A CMX 3600 edit decision list. Written, not read; it carries the spine's media and little else.
    Edl,
}

impl Document {
    /// The format of a file with this extension, with or without its dot.
    pub fn from_extension(extension: &str) -> Option<Document> {
        match DocFormat::from_extension(extension)? {
            DocFormat::Fcpxml => Some(Document::Fcpxml),
            DocFormat::Otio => Some(Document::Otio),
            DocFormat::Fcp7Xml => Some(Document::Xmeml),
            DocFormat::Edl => Some(Document::Edl),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// What a node keeps in a document's application data.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Extra {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crop: Option<Crop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colour: Option<Colour>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keyframes: Vec<Keyframe>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    smooth: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    levels: Vec<crate::model::Level>,
    #[serde(default, skip_serializing_if = "is_zero")]
    fade_in: Tick,
    #[serde(default, skip_serializing_if = "is_zero")]
    fade_out: Tick,
    #[serde(default, skip_serializing_if = "is_zero")]
    dissolve: Tick,
    #[serde(default, skip_serializing_if = "is_dissolve")]
    transition: Transition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    style: Option<TitleStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tone: Option<crate::model::Tone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    /// Not called `effects`: OpenTimelineIO did not hand back a value kept under that name.
    picture_effects: Vec<crate::model::Effect>,
}

fn is_dissolve(transition: &Transition) -> bool {
    *transition == Transition::Dissolve
}

fn is_zero(time: &Tick) -> bool {
    *time == Tick::ZERO
}

fn extra_of(node: &Node) -> Option<String> {
    let title = match &node.content {
        Content::Title { text } => Some(text.clone()),
        _ => None,
    };
    let extra = Extra {
        role: node.role.clone(),
        title,
        placement: (node.placement != Placement::default()).then_some(node.placement),
        crop: (node.crop != Crop::default()).then_some(node.crop),
        colour: (node.colour != Colour::default()).then_some(node.colour),
        keyframes: node.keyframes.clone(),
        smooth: node.smooth,
        levels: node.levels.clone(),
        fade_in: node.fade_in,
        fade_out: node.fade_out,
        dissolve: node.dissolve,
        transition: node.transition,
        style: (node.style != TitleStyle::default()).then_some(node.style),
        tone: (node.tone != crate::model::Tone::default()).then_some(node.tone),
        picture_effects: node.effects.clone(),
    };
    let text = serde_json::to_string(&extra).ok()?;
    (text != "{}").then_some(text)
}

fn track_item(project: &mut Project, item: ItemId, kind: TrackKind, node: &Node, start: Tick, link: Option<u64>) -> TrackItem {
    let source_in = match &node.content {
        Content::Media { source_in, .. } => *source_in,
        _ => Tick::ZERO,
    };
    let mut out = TrackItem {
        id: ClipId(project.alloc_id()),
        item,
        name: node.name.clone(),
        label: Label::Iris,
        start,
        duration: node.duration,
        source_in,
        speed: node.speed,
        reverse: node.backwards,
        enabled: node.enabled,
        link,
        group: None,
        effects: Standard.intrinsic(kind),
        markers: node
            .markers
            .iter()
            .map(|marker| TrackMarker {
                id: MarkerId(project.alloc_id()),
                start: source_in + marker.offset,
                duration: Tick::ZERO,
                name: marker.name.clone(),
                comment: String::new(),
                kind: MarkerKind::Comment,
                color: Label::Iris,
                url: String::new(),
                author: String::new(),
                ext: None,
            })
            .collect(),
        gain_db: node.gain_db,
        frame_hold: node.held.then_some(source_in),
        scale_to_frame: false,
        source_channels: Vec::new(),
        ext: extra_of(node),
    };
    if kind == TrackKind::Video && node.opacity < 1.0 {
        set_param(&Standard, &mut out, OPACITY, "opacity", Param::new(ParamValue::Float(node.opacity * 100.0)));
    }
    out
}

/// Puts `item` on the first track at or after `from` where it overlaps nothing, and returns that track's index.
fn place(project: &mut Project, tracks: &mut Vec<Track>, kind: TrackKind, from: usize, item: TrackItem) -> usize {
    let mut index = from;
    loop {
        while tracks.len() <= index {
            let name = format!("{}{}", if kind == TrackKind::Video { "V" } else { "A" }, tracks.len() + 1);
            tracks.push(Track::new(TrackId(project.alloc_id()), kind, name));
        }
        if !tracks[index].items.iter().any(|other| other.range().overlaps(&item.range())) {
            tracks[index].items.push(item);
            return index;
        }
        index += 1;
    }
}

/// The sequence as a track project, and the sequence's item in it.
pub fn to_tracks(event: &Event, sequence: &Sequence, report: &mut Report) -> (Project, ItemId) {
    let mut project = Project::new(&sequence.name);
    let mut items: BTreeMap<AssetId, ItemId> = BTreeMap::new();
    let mut title_item = None;
    let mut video: Vec<Track> = Vec::new();
    let mut audio: Vec<Track> = Vec::new();
    let top_lane = sequence.placed().iter().map(|placed| placed.lane).max().unwrap_or(0).max(0) as usize;

    for placed in sequence.placed() {
        let node = placed.node;
        let lane_up = placed.lane.max(0) as usize;
        match &node.content {
            Content::Gap => {}
            Content::Title { .. } => {
                let format = sequence.format;
                let item = *title_item.get_or_insert_with(|| {
                    let kind = ItemKind::Uncarried {
                        what: "Title".into(),
                        width: format.width,
                        height: format.height,
                        rate: format.rate,
                        duration: Tick::ZERO,
                    };
                    project.add_item("Title", Label::Iris, kind, None)
                });
                if placed.lane < 0 {
                    report.warn(format!("the title \"{}\" is below the spine and was left out", node.name));
                    continue;
                }
                let clip = track_item(&mut project, item, TrackKind::Video, node, placed.start, None);
                place(&mut project, &mut video, TrackKind::Video, lane_up, clip);
            }
            Content::Media { asset, source_in } => {
                let Some(asset) = event.asset(*asset) else {
                    report.warn(format!("\"{}\" uses media the event does not have and was left out", node.name));
                    continue;
                };
                // Grouped angles go out as the media of the angle shown, from where the group lines it up.
                let shown;
                let (asset, node) = if asset.angles.is_empty() {
                    (asset, node)
                } else {
                    let Some((angle, later)) = event.played(asset.id, node.angle) else {
                        report.warn(format!("\"{}\" is set to an angle its media does not have and was left out", node.name));
                        continue;
                    };
                    report.warn(format!("\"{}\" keeps only the angle it shows, as \"{}\"", node.name, angle.name));
                    shown = Node { content: Content::Media { asset: angle.id, source_in: *source_in + later }, ..node.clone() };
                    (angle, &shown)
                };
                let item = *items.entry(asset.id).or_insert_with(|| {
                    let info = MediaInfo {
                        name: asset.name.clone(),
                        kind: if asset.video.is_some() { MediaKind::Movie } else { MediaKind::AudioOnly },
                        duration: asset.duration,
                        video: asset.video.map(|video| VideoStreamInfo {
                            width: video.width,
                            height: video.height,
                            frame_rate: video.rate,
                            par: (1, 1),
                        }),
                        audio_streams: asset
                            .audio
                            .map(|audio| AudioStreamInfo { sample_rate: audio.sample_rate, channels: audio.channels, bits_per_sample: None })
                            .into_iter()
                            .collect(),
                        start_timecode: None,
                    };
                    let media = MediaRef::File { path: asset.path.clone().unwrap_or_else(|| asset.name.clone()) };
                    let clip = MediaClip { media, info, interpret_frame_rate: None, markers: Vec::new(), offline: asset.path.is_none() };
                    project.add_item(&asset.name, Label::Iris, ItemKind::Media(Box::new(clip)), None)
                });
                let picture = asset.video.is_some() && placed.lane >= 0;
                if asset.video.is_some() && placed.lane < 0 && asset.audio.is_none() {
                    report.warn(format!("\"{}\" is a picture below the spine and was left out", node.name));
                    continue;
                }
                let sound = asset.audio.is_some() || asset.video.is_none();
                let link = (picture && sound).then(|| project.alloc_id());
                let mut track = lane_up;
                if picture {
                    let clip = track_item(&mut project, item, TrackKind::Video, node, placed.start, link);
                    track = place(&mut project, &mut video, TrackKind::Video, lane_up, clip);
                }
                if sound {
                    let from = if placed.lane < 0 { top_lane + placed.lane.unsigned_abs() as usize } else { track };
                    let clip = track_item(&mut project, item, TrackKind::Audio, node, placed.start, link);
                    place(&mut project, &mut audio, TrackKind::Audio, from, clip);
                }
            }
        }
    }
    for track in video.iter_mut().chain(audio.iter_mut()) {
        track.sort();
    }
    let format = sequence.format;
    let mut tracks = TrackSequence::new(SequenceSettings {
        width: format.width,
        height: format.height,
        frame_rate: format.rate,
        par: (1, 1),
        sample_rate: format.sample_rate,
        drop_frame: false,
    });
    tracks.video_tracks = video;
    tracks.audio_tracks = audio;
    let id = project.add_item(&sequence.name, Label::Iris, ItemKind::Sequence(Box::new(tracks)), None);
    (project, id)
}

/// The sequence as the text of a document.
pub fn write(event: &Event, sequence: &Sequence, document: Document, report: &mut Report) -> Result<String, Error> {
    let (project, id) = to_tracks(event, sequence, report);
    let options = ExportOptions {
        relative_to: None,
        name: Some(&sequence.name),
        catalog: &Standard,
        namespace: NAMESPACE,
        xmeml_version: 5,
        fcpxml_version: FcpxmlVersion::default(),
    };
    let looked = sequence.placed().iter().filter(|placed| placed.node.colour.look.is_some()).count();
    if looked > 0 {
        report.warn(format!("the colour looks of {looked} nodes are not in the document"));
    }
    if !sequence.captions.is_empty() {
        report.warn(format!("the {} captions are not in the document: write them as a caption file", sequence.captions.len()));
    }
    if document == Document::Edl {
        report.warn("an edit decision list keeps which media plays when on the spine, its speed and its markers, and nothing else".to_string());
    }
    if matches!(document, Document::Fcpxml | Document::Xmeml) {
        // Those documents have no place for an application's own data, which is where these are kept.
        for placed in sequence.placed() {
            let node = placed.node;
            let fades = [node.fade_in, node.fade_out, node.dissolve].iter().any(|time| *time > Tick::ZERO);
            let picture = node.placement != Placement::default() || node.crop != Crop::default() || node.colour != Colour::default();
            let sound = !node.levels.is_empty() || node.tone != crate::model::Tone::default();
            if picture || fades || sound || !node.role.is_empty() || !node.keyframes.is_empty() || !node.effects.is_empty() {
                report.warn(format!(
                    "the placement, crop, colour, effects, keyframes, levels, sound shape, fades, dissolve and role of \"{}\" are not kept",
                    node.name
                ));
            }
        }
    }
    for placed in sequence.placed() {
        if !placed.node.takes.is_empty() {
            report.warn(format!("the other takes of \"{}\" are not kept", placed.node.name));
        }
    }
    match document {
        Document::Fcpxml => craft_timeline::fcpxml::export(&project, id, &options, report),
        Document::Otio => craft_timeline::otio::export(&project, id, &options, report),
        Document::Xmeml => craft_timeline::fcp7::export(&project, id, &options, report),
        Document::Edl => return Ok(decision_list(event, sequence, report)),
    }
    .map_err(|error| Error(error.to_string()))
}

/// The spine as a CMX 3600 edit decision list, its record times starting at one hour. The list has one row of
/// pictures and no place for most of what a node is: what is left out is reported.
fn decision_list(event: &Event, sequence: &Sequence, report: &mut Report) -> String {
    use craft_timeline::edl::{Channel, OutEvent, OutHeader, OutLine, channel_code, sanitize_reel};
    let rate = sequence.format.rate;
    let frames = |time: Tick| rate.frame_at(time.max(Tick::ZERO));
    let hour = frames(Tick::from_seconds_f64(3600.0));
    let mut events = Vec::new();
    let mut start = Tick::ZERO;
    let mut left_out = 0;
    for node in &sequence.spine {
        let at = start;
        start += node.duration;
        left_out += node.attached.len();
        let Content::Media { asset, source_in } = &node.content else {
            if !node.is_gap() {
                report.warn(format!("\"{}\" is not media and is left out of the list", node.name));
            }
            continue;
        };
        let Some((media, later)) = event.played(*asset, node.angle) else {
            report.warn(format!("\"{}\" uses media or an angle the event does not have and is left out of the list", node.name));
            continue;
        };
        if node.dissolve > Tick::ZERO || node.fade_in > Tick::ZERO || node.fade_out > Tick::ZERO {
            report.warn(format!("\"{}\" comes in as a cut: its fades and transition are not in the list", node.name));
        }
        let mut channels = std::collections::BTreeSet::new();
        if media.video.is_some() {
            channels.insert(Channel::V);
        }
        if let (Some(audio), false) = (media.audio, node.held) {
            channels.extend((1..=audio.channels.clamp(1, 2)).map(|channel| Channel::A(channel as _)));
        }
        let Some(chan) = channel_code(&channels) else {
            report.warn(format!("\"{}\" has neither picture nor sound and is left out of the list", node.name));
            continue;
        };
        let reel = sanitize_reel(&media.name, 8);
        let first = frames(*source_in + later);
        let used = if node.held { 1 } else { frames(node.source_of(node.duration)).max(1) };
        let line = OutLine {
            reel: reel.clone(),
            chan: chan.to_string(),
            trans: "C".into(),
            dur: None,
            src: (first, first + used),
            rec: (hour + frames(at), hour + frames(at + node.duration)),
        };
        // Another speed, backwards or a held frame is a motion line: frames a second, from which frame.
        let speed = if node.held { 0.0 } else { rate.as_f64() * node.speed * if node.backwards { -1.0 } else { 1.0 } };
        let moves = node.held || node.backwards || node.speed != 1.0;
        let mut comments = vec![format!("FROM CLIP NAME: {}", node.name)];
        if let Some(path) = &media.path {
            comments.push(format!("SOURCE FILE: {path}"));
        }
        events.push(OutEvent {
            lines: vec![line],
            m2: moves.then(|| (reel, speed, if node.backwards { first + used - 1 } else { first })),
            comments,
            locators: node.markers.iter().map(|marker| (hour + frames(at + marker.offset), "RED".to_string(), marker.name.clone())).collect(),
        });
    }
    if left_out > 0 {
        report.warn(format!("{left_out} attached nodes are left out: the list has one row, the spine"));
    }
    craft_timeline::edl::write(&OutHeader { title: sequence.name.clone(), rate, drop_frame: false, reel_len: 8 }, &events)
}

/// Reads a CMX 3600 edit decision list into a new event with one sequence. A list names its media by reel and says
/// little about it, so the media here is as long as the list uses of it and may have no file; what the list has
/// that is not kept is reported.
fn read_decision_list(text: &str, name: &str, library: &mut Library, report: &mut Report) -> Result<Event, Error> {
    use craft_timeline::edl::{Channel, Transition as Kind, guess_rate, looks_like_edl, parse};
    let list = parse(text, report);
    if list.events.iter().all(|event| event.lines.is_empty()) || !looks_like_edl(text) {
        return Err(Error("not an edit decision list: no event lines".into()));
    }
    // A list does not say its rate.
    let rate = guess_rate(&list);
    report.warn(format!("a list does not say its frame rate: {} frames a second is taken from its timecodes", rate.as_f64()));
    let format = Format { rate, ..Format::default() };
    let tick = |frames: i64| rate.tick_of(frames.max(0));
    // What plays when: each line that has length, with its event.
    let mut lines = Vec::new();
    for event in &list.events {
        for line in &event.lines {
            let [source_in, source_out, start, end] = line.tcs.map(|time| time.frames(rate, event.df));
            if end > start {
                lines.push((event, line, source_in, source_out.max(source_in + 1), start, end));
            }
        }
    }
    let first = lines.iter().map(|line| line.4).min().unwrap_or(0);
    let pictures = lines.iter().any(|line| line.1.chans.contains(&Channel::V));
    lines.sort_by_key(|line| line.4);

    let mut event = Event::new(name);
    let mut sequence = Sequence::new(list.title.clone().unwrap_or_else(|| name.to_string()), format);
    let mut reels: BTreeMap<(String, Option<String>), AssetId> = BTreeMap::new();
    let unbounded = MediaLengths::new();
    let (mut not_cuts, mut odd_speeds, mut overlapping) = (0usize, 0usize, 0usize);
    for (listed, line, source_in, source_out, start, end) in lines {
        if line.trans != Kind::Cut {
            not_cuts += 1;
        }
        let file = listed.files.first().cloned();
        let id = *reels.entry((line.reel.clone(), file.clone())).or_insert_with(|| {
            let id = library.take_asset_id();
            let name = listed.from_clip.clone().filter(|_| file.is_some()).unwrap_or_else(|| line.reel.clone());
            event.assets.push(Asset {
                id,
                name,
                path: file,
                duration: Tick::ZERO,
                video: None,
                audio: None,
                keywords: Vec::new(),
                rating: Default::default(),
                sequence: None,
                angles: Vec::new(),
                proxy: None,
            });
            id
        });
        let picture = line.chans.contains(&Channel::V);
        let channels = line.chans.iter().filter(|channel| matches!(channel, Channel::A(_))).count() as u32;
        if let Some(asset) = event.assets.iter_mut().find(|asset| asset.id == id) {
            // The media is at least as long as what is used of it, and has what any line plays of it.
            asset.duration = asset.duration.max(tick(source_out));
            if picture && asset.video.is_none() {
                asset.video = Some(VideoInfo { width: format.width, height: format.height, rate });
            }
            if channels > asset.audio.map_or(0, |audio| audio.channels) {
                asset.audio = Some(AudioInfo { sample_rate: format.sample_rate, channels });
            }
        }
        let duration = tick(end) - tick(start);
        let mut node = Node::new(
            listed.from_clip.clone().unwrap_or_else(|| line.reel.clone()),
            Content::Media { asset: id, source_in: tick(source_in) },
            duration,
        );
        // A motion line says how many frames of the media play each second: none is a held frame, fewer than none backwards.
        if let Some((_, played)) = listed.m2.iter().find(|(reel, _)| *reel == line.reel).or(listed.m2.first()) {
            let speed = played.abs() / rate.as_f64();
            if *played == 0.0 {
                node.held = true;
            } else if speed.is_finite() && crate::SPEEDS.contains(&speed) {
                node.speed = speed;
                node.backwards = *played < 0.0;
            } else {
                odd_speeds += 1;
            }
        }
        for (at, _, marker) in &listed.locs {
            let offset = tick(at.frames(rate, listed.df)) - tick(start);
            if offset >= Tick::ZERO && offset < duration {
                node.markers.push(Marker { offset, name: marker.clone() });
            }
        }
        let at = tick(start) - tick(first);
        // Pictures make the spine, and sound alone lies under it; a list of sound alone makes the spine of that.
        let placed = if picture || !pictures {
            if at < sequence.duration() {
                overlapping += 1;
                continue;
            }
            sequence.apply(Edit::Insert { at, node }, &unbounded)
        } else {
            sequence.apply(Edit::Attach { at, lane: -1, node }, &unbounded)
        };
        if placed.is_err() {
            overlapping += 1;
        }
    }
    for (count, what) in [
        (not_cuts, "events are dissolves, wipes or keys, and came in as cuts"),
        (odd_speeds, "motion lines ask for a speed that cannot be set, and play at their own speed"),
        (overlapping, "events play over others, or where nothing can be put, and were left out"),
    ] {
        if count > 0 {
            report.warn(format!("{count} {what}"));
        }
    }
    report
        .warn("source times are taken as times into the media: media whose own timecode does not start at zero plays from another place".to_string());
    if event.assets.iter().any(|asset| asset.path.is_none()) {
        report.warn("the list names reels, not files: media without a file shows as missing until it is given one".to_string());
    }
    event.sequences.push(sequence);
    Ok(event)
}

fn node_of(project: &Project, clip: &TrackItem, assets: &BTreeMap<ItemId, AssetId>, report: &mut Report) -> Node {
    let extra: Extra = clip.ext.as_deref().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    let mut source_in = clip.source_in;
    let content = match project.resolve_media(clip.item) {
        Some((item, _, range)) => match assets.get(&item) {
            Some(asset) => {
                if let Some(range) = range {
                    source_in += range.start;
                }
                Content::Media { asset: *asset, source_in }
            }
            None => {
                report.warn(format!("\"{}\" is generated media and became a gap", clip.name));
                Content::Gap
            }
        },
        None => match extra.title.clone() {
            Some(text) => Content::Title { text },
            None => {
                report.warn(format!("\"{}\" is not media (a nested sequence or a generator) and became a gap", clip.name));
                Content::Gap
            }
        },
    };
    let mut node = Node::new(clip.name.clone(), content, clip.duration);
    if let (Some(held), Content::Media { source_in, .. }) = (clip.frame_hold, &mut node.content) {
        // Where the document says which frame is held, in the clip's own time, it is that far from the clip's start.
        *source_in = (*source_in + (held - clip.source_in)).max(Tick::ZERO);
        node.held = true;
    }
    node.enabled = clip.enabled;
    node.gain_db = if clip.gain_db.is_finite() { clip.gain_db.clamp(-96.0, 24.0) } else { 0.0 };
    node.opacity = param(clip, OPACITY, "opacity").and_then(|param| param.value.as_f64()).map_or(1.0, |percent| (percent / 100.0).clamp(0.0, 1.0));
    node.role = extra.role;
    // These come from a file anyone could have written: what is out of range is left at its usual setting.
    node.placement = extra.placement.filter(Placement::is_valid).unwrap_or_default();
    node.crop = extra.crop.filter(Crop::is_valid).unwrap_or_default();
    if matches!(node.content, Content::Media { .. }) && clip.speed.is_finite() && crate::SPEEDS.contains(&clip.speed) {
        node.speed = clip.speed;
    } else if clip.speed != 1.0 {
        report.warn(format!("\"{}\" plays at a speed CutCraft does not have, and plays at its own speed instead", node.name));
    }
    node.backwards = clip.reverse && matches!(node.content, Content::Media { .. });
    // A look is the event's, and the event read is a new one without it.
    node.colour = Colour { look: None, ..extra.colour.filter(Colour::is_valid).unwrap_or_default() };
    node.keyframes = extra.keyframes.into_iter().filter(Keyframe::is_valid).collect();
    node.keyframes.sort_by_key(|keyframe| keyframe.offset);
    node.keyframes.dedup_by_key(|keyframe| keyframe.offset);
    node.smooth = extra.smooth;
    node.effects = extra.picture_effects.into_iter().filter(crate::model::Effect::is_valid).take(crate::model::Effect::MOST).collect();
    node.tone = extra.tone.filter(|tone| tone.is_valid() && matches!(node.content, Content::Media { .. })).unwrap_or_default();
    node.levels = extra.levels.into_iter().filter(crate::model::Level::is_valid).collect();
    node.levels.sort_by_key(|level| level.offset);
    node.levels.dedup_by_key(|level| level.offset);
    if extra.fade_in >= Tick::ZERO && extra.fade_out >= Tick::ZERO && extra.fade_in.saturating_add(extra.fade_out) <= node.duration {
        (node.fade_in, node.fade_out) = (extra.fade_in, extra.fade_out);
    }
    node.dissolve = extra.dissolve.clamp(Tick::ZERO, node.duration);
    node.transition = extra.transition;
    node.style = extra.style.filter(TitleStyle::is_valid).unwrap_or_default();
    node.markers = clip
        .markers
        .iter()
        .map(|marker| Marker { offset: marker.start - clip.source_in, name: marker.name.clone() })
        .filter(|marker| marker.offset >= Tick::ZERO && marker.offset < clip.duration)
        .collect();
    node
}

/// What a document holds, as an event: its media, and a sequence for each of its timelines.
pub fn from_tracks(imported: &Imported, name: &str, library: &mut Library, report: &mut Report) -> Event {
    let project = &imported.project;
    let mut event = Event::new(name);
    let mut assets: BTreeMap<ItemId, AssetId> = BTreeMap::new();
    for (id, item) in &project.items {
        let Some(media) = item.as_media() else { continue };
        let MediaRef::File { path } = &media.media else { continue };
        let asset = library.take_asset_id();
        assets.insert(*id, asset);
        event.assets.push(Asset {
            id: asset,
            name: item.name.clone(),
            path: (!media.offline).then(|| path.clone()),
            duration: media.info.duration,
            video: media.info.video.as_ref().map(|video| VideoInfo { width: video.width, height: video.height, rate: video.frame_rate }),
            audio: media.info.audio().map(|audio| AudioInfo { sample_rate: audio.sample_rate, channels: audio.channels }),
            keywords: Vec::new(),
            rating: Default::default(),
            sequence: None,
            angles: Vec::new(),
            proxy: None,
        });
    }
    let unbounded = MediaLengths::new();
    for id in &imported.sequences {
        let (Some(item), Some(tracks)) = (project.item(*id), project.sequence(*id)) else { continue };
        let settings = &tracks.settings;
        let format = Format { width: settings.width, height: settings.height, rate: settings.frame_rate, sample_rate: settings.sample_rate };
        let mut sequence = Sequence::new(item.name.clone(), format);
        let transitions: usize = tracks.all_tracks().map(|track| track.transitions.len()).sum();
        if transitions > 0 {
            report.warn(format!("{transitions} transitions were not kept"));
        }
        // The sound of a picture is part of the picture's node.
        let with_picture: BTreeSet<u64> = tracks.video_tracks.iter().flat_map(|track| &track.items).filter_map(|clip| clip.link).collect();
        let mut failed = 0usize;
        if let Some(spine) = tracks.video_tracks.first() {
            let mut clips: Vec<&TrackItem> = spine.items.iter().collect();
            clips.sort_by_key(|clip| clip.start);
            for clip in clips {
                // A clip that starts after the spine's end goes in at its own time, which leaves a gap before it.
                let at = clip.start.max(sequence.duration());
                if sequence.apply(Edit::Insert { at, node: node_of(project, clip, &assets, report) }, &unbounded).is_err() {
                    failed += 1;
                }
            }
        }
        for (index, track) in tracks.video_tracks.iter().enumerate().skip(1) {
            for clip in &track.items {
                let node = node_of(project, clip, &assets, report);
                if sequence.apply(Edit::Attach { at: clip.start, lane: index as i32, node }, &unbounded).is_err() {
                    failed += 1;
                }
            }
        }
        for (index, track) in tracks.audio_tracks.iter().enumerate() {
            for clip in track.items.iter().filter(|clip| !clip.link.is_some_and(|link| with_picture.contains(&link))) {
                let node = node_of(project, clip, &assets, report);
                if sequence.apply(Edit::Attach { at: clip.start, lane: -(index as i32) - 1, node }, &unbounded).is_err() {
                    failed += 1;
                }
            }
        }
        if failed > 0 {
            report.warn(format!("{failed} clips of \"{}\" have no length and were left out", item.name));
        }
        event.sequences.push(sequence);
    }
    event
}

/// Reads a document into a new event named `name`. Media ids come from `library`; the event is not added to it.
pub fn read(text: &str, document: Document, name: &str, library: &mut Library, report: &mut Report) -> Result<Event, Error> {
    let options = ImportOptions { base_dir: None, name: Some(name), catalog: &Standard, namespace: NAMESPACE };
    let imported = match document {
        Document::Fcpxml => craft_timeline::fcpxml::import(text, &options, report),
        Document::Otio => craft_timeline::otio::import(text, &options, report),
        Document::Xmeml => craft_timeline::fcp7::import(text, &options, report),
        Document::Edl => return read_decision_list(text, name, library, report),
    }
    .map_err(|error| Error(error.to_string()))?;
    Ok(from_tracks(&imported, name, library, report))
}
