//! The behaviour of sequences under edits, and of documents written and read back.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_timeline::Report;
use cutcraft_doc::interchange::{self, Document as Doc};
use cutcraft_doc::{
    Asset, AssetId, AudioInfo, Content, Document, Edge, Edit, EditError, Event, Format, FrameRate, Library, MediaLengths, Node, NodeId, Place,
    Sequence, SequenceRef, Tick, VideoInfo,
};

const A: AssetId = AssetId(1);

fn frames(count: i64) -> Tick {
    FrameRate::FPS_24.tick_of(count)
}

fn clip(name: &str, from: i64, length: i64) -> Node {
    Node::new(name, Content::Media { asset: A, source_in: frames(from) }, frames(length))
}

fn media() -> MediaLengths {
    [(A, frames(1000))].into_iter().collect()
}

/// A, B and C on the spine, 48 frames each.
fn three() -> Sequence {
    let mut sequence = Sequence::new("Cut", Format::default());
    for (index, name) in ["A", "B", "C"].into_iter().enumerate() {
        sequence.apply(Edit::Append { node: clip(name, 100 * index as i64, 48) }, &media()).unwrap();
    }
    sequence
}

fn names(sequence: &Sequence) -> Vec<&str> {
    sequence.spine.iter().map(|node| node.name.as_str()).collect()
}

fn id(sequence: &Sequence, name: &str) -> NodeId {
    sequence.placed().iter().find(|placed| placed.node.name == name).unwrap().node.id
}

#[test]
fn insert_in_a_node_cuts_it_and_pushes_the_rest_later() {
    let mut sequence = three();
    let before = sequence.duration();
    let c_before = sequence.start_of_node(id(&sequence, "C")).unwrap();
    sequence.apply(Edit::Insert { at: frames(60), node: clip("X", 0, 24) }, &media()).unwrap();
    assert_eq!(names(&sequence), ["A", "B", "X", "B", "C"]);
    assert_eq!(sequence.duration(), before + frames(24));
    assert_eq!(sequence.start_of_node(id(&sequence, "C")).unwrap(), c_before + frames(24));
    // The second half of B goes on where the first half stops.
    let Content::Media { source_in, .. } = sequence.spine[3].content else { panic!() };
    assert_eq!(source_in, frames(100 + 12));
}

#[test]
fn overwrite_moves_nothing_after_it() {
    let mut sequence = three();
    let before = sequence.duration();
    sequence.apply(Edit::Overwrite { at: frames(24), node: clip("X", 0, 48) }, &media()).unwrap();
    assert_eq!(names(&sequence), ["A", "X", "B", "C"]);
    assert_eq!(sequence.duration(), before);
    assert_eq!(sequence.start_of_node(id(&sequence, "C")).unwrap(), frames(96));
}

#[test]
fn delete_closes_up_and_lift_leaves_a_gap() {
    let mut deleted = three();
    deleted.apply(Edit::Delete { id: id(&deleted, "B") }, &media()).unwrap();
    assert_eq!(deleted.start_of_node(id(&deleted, "C")).unwrap(), frames(48));

    let mut lifted = three();
    lifted.apply(Edit::Lift { id: id(&lifted, "B") }, &media()).unwrap();
    assert_eq!(lifted.start_of_node(id(&lifted, "C")).unwrap(), frames(96));
    assert!(lifted.spine[1].is_gap());
}

#[test]
fn an_attached_node_follows_its_parent() {
    let mut sequence = three();
    sequence.apply(Edit::Attach { at: frames(60), lane: 1, node: clip("Over", 0, 24) }, &media()).unwrap();
    let over = id(&sequence, "Over");
    assert_eq!(sequence.start_of_node(over).unwrap(), frames(60));
    // Something put in before the parent moves both.
    sequence.apply(Edit::Insert { at: Tick::ZERO, node: clip("X", 0, 24) }, &media()).unwrap();
    assert_eq!(sequence.start_of_node(over).unwrap(), frames(84));
    // The parent moved to the front takes it along.
    sequence.apply(Edit::Reorder { id: id(&sequence, "B"), to: 0 }, &media()).unwrap();
    assert_eq!(sequence.start_of_node(over).unwrap(), frames(12));
    // Deleting the parent deletes it; lifting would have kept it.
    sequence.apply(Edit::Delete { id: id(&sequence, "B") }, &media()).unwrap();
    assert!(sequence.node(over).is_none());
}

#[test]
fn a_cut_parent_keeps_each_attached_node_where_it_plays() {
    let mut sequence = three();
    sequence.apply(Edit::Attach { at: frames(80), lane: 1, node: clip("Late", 0, 8) }, &media()).unwrap();
    sequence.apply(Edit::Cut { at: frames(72), all: false }, &media()).unwrap();
    let late = id(&sequence, "Late");
    assert_eq!(sequence.start_of_node(late).unwrap(), frames(80));
    assert_eq!(sequence.place_of(late), Some(Place::Attached { parent: 2, index: 0 }));
}

#[test]
fn attaching_past_the_end_holds_the_place_with_a_gap() {
    let mut sequence = three();
    sequence.apply(Edit::Attach { at: frames(200), lane: -1, node: clip("Music", 0, 48) }, &media()).unwrap();
    assert_eq!(sequence.start_of_node(id(&sequence, "Music")).unwrap(), frames(200));
    assert!(sequence.extent() > sequence.duration());
    // The gap goes when nothing needs it.
    sequence.apply(Edit::Delete { id: id(&sequence, "Music") }, &media()).unwrap();
    assert_eq!(names(&sequence), ["A", "B", "C"]);
}

#[test]
fn trims_ripple_and_stop_at_the_media() {
    let mut sequence = three();
    let c = id(&sequence, "C");
    sequence.apply(Edit::Trim { id: id(&sequence, "B"), edge: Edge::End, delta: frames(-12) }, &media()).unwrap();
    assert_eq!(sequence.start_of_node(c).unwrap(), frames(84));
    // A starts at the head of its media: its start cannot go earlier.
    let a = id(&sequence, "A");
    assert_eq!(sequence.apply(Edit::Trim { id: a, edge: Edge::Start, delta: frames(-10) }, &media()), Err(EditError::NothingToDo));
    // An end cannot pass the end of the media, however far it is asked to go.
    sequence.apply(Edit::Trim { id: c, edge: Edge::End, delta: frames(5000) }, &media()).unwrap();
    let node = sequence.node(c).unwrap();
    let Content::Media { source_in, .. } = node.content else { panic!() };
    assert_eq!(source_in + node.duration, frames(1000));
    // A node never trims away to nothing.
    sequence.apply(Edit::Trim { id: a, edge: Edge::End, delta: frames(-5000) }, &media()).unwrap();
    assert!(sequence.node(a).unwrap().duration > Tick::ZERO);
}

#[test]
fn roll_and_slip_keep_the_length_of_the_sequence() {
    let mut sequence = three();
    let before = sequence.duration();
    let b = id(&sequence, "B");
    sequence.apply(Edit::Roll { id: id(&sequence, "A"), delta: frames(10) }, &media()).unwrap();
    assert_eq!(sequence.duration(), before);
    assert_eq!(sequence.start_of_node(b).unwrap(), frames(58));
    sequence.apply(Edit::Slip { id: b, delta: frames(20) }, &media()).unwrap();
    assert_eq!(sequence.duration(), before);
    let Content::Media { source_in, .. } = sequence.node(b).unwrap().content else { panic!() };
    assert_eq!(source_in, frames(130));
}

#[test]
fn a_refused_edit_changes_nothing() {
    let mut sequence = three();
    let before = sequence.clone();
    assert!(sequence.apply(Edit::Attach { at: frames(10), lane: 0, node: clip("X", 0, 10) }, &media()).is_err());
    assert!(sequence.apply(Edit::Append { node: clip("X", 0, 0) }, &media()).is_err());
    assert!(sequence.apply(Edit::Delete { id: NodeId(999) }, &media()).is_err());
    assert!(sequence.apply(Edit::SetOpacity { id: id(&sequence, "A"), opacity: f64::NAN }, &media()).is_err());
    assert_eq!(sequence, before);
}

fn library() -> Library {
    let mut library = Library::new("Test");
    let asset = library.take_asset_id();
    assert_eq!(asset, A);
    let mut event = Event::new("Shoot");
    event.assets.push(Asset {
        id: asset,
        name: "take1.mov".into(),
        path: Some("/media/take1.mov".into()),
        duration: frames(1000),
        video: Some(VideoInfo { width: 1920, height: 1080, rate: FrameRate::FPS_24 }),
        audio: Some(AudioInfo { sample_rate: 48_000, channels: 2 }),
        keywords: Vec::new(),
        rating: Default::default(),
        sequence: None,
        angles: Vec::new(),
        proxy: None,
    });
    let mut sequence = three();
    sequence.apply(Edit::Lift { id: id(&sequence, "B") }, &media()).unwrap();
    sequence.apply(Edit::Attach { at: frames(60), lane: 1, node: clip("Over", 300, 24) }, &media()).unwrap();
    event.sequences.push(sequence);
    library.events.push(event);
    library
}

#[test]
fn media_is_pointed_at_another_file_only_if_the_file_can_stand_in_for_it() {
    let mut library = library();
    let event = &mut library.events[0];
    // The sequence plays the media up to its 324th frame, where the attached node ends.
    assert_eq!(event.used_of(A), frames(324));
    let before = event.assets[0].clone();
    let (video, audio) = (before.video, before.audio);
    assert!(event.relink(A, "/found/short.mov".into(), frames(323), video, audio).is_err(), "too short for what plays");
    assert!(event.relink(A, "/found/silent.mov".into(), frames(1000), video, None).is_err(), "the sound would be gone");
    assert!(event.relink(A, "/found/blind.wav".into(), frames(1000), None, audio).is_err(), "the picture would be gone");
    assert!(event.relink(AssetId(99), "/found/take1.mov".into(), frames(1000), video, audio).is_err());
    assert_eq!(event.assets[0], before, "what is refused changes nothing");
    // A shorter copy that still holds all that plays is taken, and the sequences are as they were.
    let sequences = event.sequences.clone();
    event.relink(A, "/found/take1.mov".into(), frames(324), video, audio).unwrap();
    assert_eq!((event.assets[0].path.as_deref(), event.assets[0].duration), (Some("/found/take1.mov"), frames(324)));
    assert_eq!(event.sequences, sequences);
    // A group of angles has no file of its own.
    let id = library.take_asset_id();
    let group = library.events[0].group_media(id, "Scene", vec![cutcraft_doc::Angle { asset: A, offset: Tick::ZERO }]).unwrap();
    assert!(library.events[0].relink(group, "/found/take1.mov".into(), frames(1000), video, audio).is_err());
}

#[test]
fn undo_and_redo_restore_the_library() {
    let mut document = Document::new(library());
    let at = SequenceRef::default();
    let before = document.library().clone();
    document.edit(at, Edit::Append { node: clip("D", 0, 24) }).unwrap();
    let after = document.library().clone();
    assert_ne!(before, after);
    assert!(document.undo());
    assert_eq!(*document.library(), before);
    assert!(document.redo());
    assert_eq!(*document.library(), after);
    // A refused edit is not a step.
    assert!(document.undo());
    assert!(document.edit(at, Edit::Delete { id: NodeId(999) }).is_err());
    assert!(!document.can_undo());
}

#[test]
fn a_library_reads_back_what_it_wrote_and_refuses_a_later_format() {
    let library = library();
    let text = library.to_json().unwrap();
    assert_eq!(Library::from_json(&text).unwrap(), library);
    let later = text.replacen("\"version\": 1", "\"version\": 99", 1);
    assert!(Library::from_json(&later).is_err());
    assert!(Library::from_json("{").is_err());
}

/// What plays when: name, start, length, lane and where in the media, without ids.
fn plays(sequence: &Sequence) -> Vec<(String, Tick, Tick, i32, Option<Tick>)> {
    let mut out: Vec<_> = sequence
        .placed()
        .iter()
        .filter(|placed| !placed.node.is_gap())
        .map(|placed| {
            let source = match placed.node.content {
                Content::Media { source_in, .. } => Some(source_in),
                _ => None,
            };
            (placed.node.name.clone(), placed.start, placed.node.duration, placed.lane, source)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn documents_read_back_what_plays_when() {
    let library = library();
    let event = &library.events[0];
    for document in [Doc::Fcpxml, Doc::Otio, Doc::Xmeml] {
        let mut report = Report::default();
        let text = interchange::write(event, &event.sequences[0], document, &mut report).unwrap();
        if std::env::var_os("CUTCRAFT_DUMP").is_some() {
            println!("{text}");
        }
        let mut into = Library::new("Read");
        let read = interchange::read(&text, document, "Read", &mut into, &mut report).unwrap();
        assert_eq!(read.sequences.len(), 1, "{document:?}");
        assert_eq!(plays(&read.sequences[0]), plays(&event.sequences[0]), "{document:?}: {report:?}");
        assert_eq!(read.sequences[0].format, event.sequences[0].format);
        assert_eq!(read.assets.len(), 1);
        assert_eq!(read.assets[0].path.as_deref(), Some("/media/take1.mov"));
    }
    // A document with no place for a node's own settings says which nodes lose them.
    let mut sequence = event.sequences[0].clone();
    let a = id(&sequence, "A");
    sequence.apply(Edit::SetOpacity { id: a, opacity: 0.5 }, &media()).unwrap();
    sequence.apply(Edit::SetFades { id: a, fade_in: frames(4), fade_out: Tick::ZERO }, &media()).unwrap();
    for (document, says) in [(Doc::Xmeml, true), (Doc::Fcpxml, true), (Doc::Otio, false)] {
        let mut report = Report::default();
        interchange::write(event, &sequence, document, &mut report).unwrap();
        assert_eq!(report.warnings().any(|entry| entry.message.contains("\"A\"")), says, "{document:?}: {report:?}");
    }
}

#[test]
fn a_document_that_is_not_one_is_an_error() {
    let mut report = Report::default();
    let mut into = Library::new("Read");
    for document in [Doc::Fcpxml, Doc::Otio, Doc::Xmeml, Doc::Edl] {
        assert!(interchange::read("not a timeline", document, "Read", &mut into, &mut report).is_err());
    }
}

#[test]
fn a_dissolve_needs_media_to_spare_past_the_cut() {
    let mut sequence = three();
    let (b, c) = (id(&sequence, "B"), id(&sequence, "C"));
    let before = sequence.clone();
    // A starts at the start of its media, so nothing of it could play before A; and the first node has none before it.
    assert_eq!(sequence.apply(Edit::SetDissolve { id: id(&sequence, "A"), duration: frames(12) }, &media()), Err(EditError::WrongPlace));
    // B's media ends where B does.
    let short: MediaLengths = [(A, frames(148))].into_iter().collect();
    assert_eq!(sequence.apply(Edit::SetDissolve { id: c, duration: frames(12) }, &short), Err(EditError::NoSpare));
    assert_eq!(sequence.apply(Edit::SetDissolve { id: b, duration: frames(400) }, &media()), Err(EditError::BadValue));
    assert_eq!(sequence, before);

    sequence.apply(Edit::SetDissolve { id: b, duration: frames(12) }, &media()).unwrap();
    assert_eq!(sequence.duration(), before.duration(), "a dissolve moves nothing");
    let spans = sequence.spans();
    let (a_span, b_span) = (spans[0], spans[1]);
    assert!(a_span.until > b_span.start && b_span.from < b_span.start, "each plays past the cut");
    // Across the dissolve the node coming in rises and the sound of the one going out falls.
    let (early, late) = (b_span.from + frames(2), b_span.start + frames(4));
    assert!(b_span.levels(early).unwrap().0 < b_span.levels(late).unwrap().0);
    assert!(a_span.levels(early).unwrap().1 > a_span.levels(late).unwrap().1);
    assert_eq!(a_span.levels(a_span.until), None);
    // An attached node cannot dissolve from the spine.
    sequence.apply(Edit::Attach { at: frames(10), lane: 1, node: clip("Over", 500, 24) }, &media()).unwrap();
    assert_eq!(sequence.apply(Edit::SetDissolve { id: id(&sequence, "Over"), duration: frames(12) }, &media()), Err(EditError::WrongPlace));
}

#[test]
fn picture_settings_outside_their_range_are_refused() {
    let mut sequence = three();
    let a = id(&sequence, "A");
    let before = sequence.clone();
    let crop = |left: f64, right: f64| cutcraft_doc::Crop { left, right, ..Default::default() };
    assert_eq!(sequence.apply(Edit::SetCrop { id: a, crop: crop(0.6, 0.5) }, &media()), Err(EditError::BadValue));
    let placement = cutcraft_doc::Placement { scale: 0.0, ..Default::default() };
    assert_eq!(sequence.apply(Edit::SetPlacement { id: a, placement }, &media()), Err(EditError::BadValue));
    assert_eq!(sequence.apply(Edit::SetFades { id: a, fade_in: frames(30), fade_out: frames(30) }, &media()), Err(EditError::BadValue));
    for colour in [
        cutcraft_doc::Colour { exposure: f64::NAN, ..Default::default() },
        cutcraft_doc::Colour { saturation: -0.5, ..Default::default() },
        cutcraft_doc::Colour { shadows: [0.0, 2.0, 0.0], ..Default::default() },
        cutcraft_doc::Colour { midtones: [1.0, 1.0, 0.0], ..Default::default() },
        cutcraft_doc::Colour { highlights: [f64::NAN, 1.0, 1.0], ..Default::default() },
    ] {
        assert_eq!(sequence.apply(Edit::SetColour { id: a, colour }, &media()), Err(EditError::BadValue));
    }
    assert_eq!(sequence, before);
    sequence.apply(Edit::SetFades { id: a, fade_in: frames(24), fade_out: frames(24) }, &media()).unwrap();
    sequence.apply(Edit::SetCrop { id: a, crop: crop(0.25, 0.25) }, &media()).unwrap();
    // A library written before these settings existed reads with none of them set.
    let mut old = serde_json::to_value(&before).unwrap();
    for node in old["spine"].as_array_mut().unwrap() {
        for key in ["placement", "crop", "colour", "speed", "keyframes", "fadeIn", "fadeOut", "dissolve", "transition"] {
            node.as_object_mut().unwrap().remove(key);
        }
    }
    assert_eq!(serde_json::from_value::<Sequence>(old).unwrap(), before);
}

#[test]
fn documents_keep_how_a_node_is_placed_faded_and_dissolved() {
    let mut library = library();
    let event = &mut library.events[0];
    let index = event.sequences[0].spine.iter().position(|node| matches!(node.content, Content::Media { .. })).unwrap();
    let node = &mut event.sequences[0].spine[index];
    node.placement = cutcraft_doc::Placement { x: 0.25, y: -0.125, scale: 0.5, rotation: 30.0 };
    node.crop = cutcraft_doc::Crop { left: 0.125, ..Default::default() };
    node.colour = cutcraft_doc::Colour {
        exposure: 0.5,
        contrast: 1.25,
        saturation: 0.75,
        warmth: -0.25,
        shadows: [0.0625, 0.0, -0.0625],
        midtones: [1.0, 1.5, 1.0],
        highlights: [1.25, 1.0, 0.75],
        ..Default::default()
    };
    (node.fade_in, node.fade_out, node.dissolve) = (frames(2), frames(4), frames(2));
    node.speed = 2.0;
    node.keyframes = vec![key(0, 0.0, 1.0), key(2, 0.25, 0.5)];
    node.transition = cutcraft_doc::Transition::Slide;
    node.tone = cutcraft_doc::Tone { pan: -0.5, low_cut: 80.0, high_cut: 8000.0, bass_db: 3.0, mid_db: -2.0, treble_db: 1.5, even: 0.5 };
    node.effects = vec![cutcraft_doc::Effect::Blur { amount: 0.25 }, cutcraft_doc::Effect::Mirror];
    let (name, wrote) = (node.name.clone(), node.clone());
    // FCPXML has nowhere to keep them, and says so.
    let mut report = Report::default();
    let text = interchange::write(event, &event.sequences[0], Doc::Fcpxml, &mut report).unwrap();
    assert!(report.warnings().any(|entry| entry.message.contains(&name)), "{report:?}");
    // It does keep the speed, which it has a place for.
    let read = interchange::read(&text, Doc::Fcpxml, "Read", &mut Library::new("Read"), &mut report).unwrap();
    let placed = read.sequences[0].placed();
    let got = placed.iter().find(|placed| placed.node.name == name).unwrap().node;
    assert_eq!((got.speed, got.duration), (wrote.speed, wrote.duration));
    {
        let document = Doc::Otio;
        let mut report = Report::default();
        let text = interchange::write(event, &event.sequences[0], document, &mut report).unwrap();
        let read = interchange::read(&text, document, "Read", &mut Library::new("Read"), &mut report).unwrap();
        let placed = read.sequences[0].placed();
        let got = placed.iter().find(|placed| placed.node.name == name).unwrap().node;
        assert_eq!((got.placement, got.crop, got.colour), (wrote.placement, wrote.crop, wrote.colour), "{document:?}");
        assert_eq!((got.fade_in, got.fade_out, got.dissolve), (wrote.fade_in, wrote.fade_out, wrote.dissolve), "{document:?}");
        assert_eq!((got.speed, got.duration), (wrote.speed, wrote.duration), "{document:?}");
        assert_eq!(got.keyframes, wrote.keyframes, "{document:?}");
        assert_eq!(got.transition, wrote.transition, "{document:?}");
        assert_eq!(got.tone, wrote.tone, "{document:?}");
        assert_eq!(got.effects, wrote.effects, "{document:?}");
        // A document that asks for what no edit would allow is read without it.
        let bad = text.replace("0.125", "7.5");
        assert_ne!(bad, text);
        let read = interchange::read(&bad, document, "Read", &mut Library::new("Read"), &mut report).unwrap();
        let placed = read.sequences[0].placed();
        assert_eq!(placed.iter().find(|placed| placed.node.name == name).unwrap().node.crop, cutcraft_doc::Crop::default(), "{document:?}");
    }
}

#[test]
fn a_faster_node_plays_the_same_media_in_less_time() {
    let mut sequence = three();
    let (b, c) = (id(&sequence, "B"), id(&sequence, "C"));
    let before = sequence.clone();
    assert_eq!(sequence.apply(Edit::SetSpeed { id: b, speed: 0.0 }, &media()), Err(EditError::BadValue));
    assert_eq!(sequence.apply(Edit::SetSpeed { id: b, speed: 1.0 }, &media()), Err(EditError::NothingToDo));
    assert_eq!(sequence, before);
    sequence.apply(Edit::SetSpeed { id: b, speed: 2.0 }, &media()).unwrap();
    assert_eq!(sequence.node(b).unwrap().duration, frames(24));
    assert_eq!(sequence.start_of_node(c).unwrap(), frames(72), "what follows moves up");
    // A cut in the middle of the node is in the middle of its media.
    sequence.apply(Edit::Cut { at: frames(60), all: false }, &media()).unwrap();
    let second = &sequence.spine[2];
    assert_eq!(second.content, Content::Media { asset: A, source_in: frames(124) });
    assert_eq!((second.duration, second.speed), (frames(12), 2.0));
    // Its end stops at the end of the media, which comes twice as soon.
    let second = second.id;
    sequence.apply(Edit::Trim { id: second, edge: Edge::End, delta: frames(5000) }, &media()).unwrap();
    assert_eq!(sequence.node(second).unwrap().duration, frames((1000 - 124) / 2));
    // Slower, a node is longer; and its start has less room to move earlier than its media has frames.
    let a = id(&sequence, "A");
    sequence.apply(Edit::Slip { id: a, delta: frames(10) }, &media()).unwrap();
    sequence.apply(Edit::SetSpeed { id: a, speed: 0.5 }, &media()).unwrap();
    assert_eq!(sequence.node(a).unwrap().duration, frames(96));
    sequence.apply(Edit::Trim { id: a, edge: Edge::Start, delta: frames(-5000) }, &media()).unwrap();
    let node = sequence.node(a).unwrap();
    assert_eq!((node.duration, &node.content), (frames(116), &Content::Media { asset: A, source_in: Tick::ZERO }));
    // Only media has a speed.
    let mut titles = Sequence::new("Titles", Format::default());
    titles.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "Hi".into() }, frames(24)) }, &media()).unwrap();
    assert_eq!(titles.apply(Edit::SetSpeed { id: titles.spine[0].id, speed: 2.0 }, &media()), Err(EditError::NotMedia));
}

fn key(frame: i64, x: f64, opacity: f64) -> cutcraft_doc::Keyframe {
    cutcraft_doc::Keyframe { offset: frames(frame), placement: cutcraft_doc::Placement { x, ..Default::default() }, opacity }
}

#[test]
fn a_picture_moves_between_its_keyframes_and_keeps_its_moves_when_cut() {
    let mut sequence = three();
    let b = id(&sequence, "B");
    let before = sequence.clone();
    assert_eq!(sequence.apply(Edit::SetKeyframe { id: b, keyframe: key(48, 0.0, 1.0) }, &media()), Err(EditError::BadTime));
    assert_eq!(sequence.apply(Edit::SetKeyframe { id: b, keyframe: key(0, 0.0, 1.5) }, &media()), Err(EditError::BadValue));
    assert_eq!(sequence.apply(Edit::RemoveKeyframe { id: b, offset: frames(0) }, &media()), Err(EditError::NothingToDo));
    assert_eq!(sequence, before);
    // From the left and half clear at frame 8 to the right and whole at frame 40.
    for keyframe in [key(40, 0.5, 1.0), key(8, -0.5, 0.0)] {
        sequence.apply(Edit::SetKeyframe { id: b, keyframe }, &media()).unwrap();
    }
    let pose = |sequence: &Sequence, id, frame: i64| {
        let (placement, opacity) = sequence.node(id).unwrap().pose_at(frames(frame));
        (placement.x, opacity)
    };
    assert_eq!(pose(&sequence, b, 0), (-0.5, 0.0), "it waits at the first keyframe");
    assert_eq!(pose(&sequence, b, 24), (0.0, 0.5), "and is half way at the middle");
    assert_eq!(pose(&sequence, b, 47), (0.5, 1.0), "and stays at the last");
    // A keyframe put where one is takes its place.
    sequence.apply(Edit::SetKeyframe { id: b, keyframe: key(8, -0.5, 0.0) }, &media()).unwrap_err();
    assert_eq!(sequence.node(b).unwrap().keyframes.len(), 2);

    // Cut in the middle, both halves show at each moment what the whole showed.
    let whole = sequence.clone();
    sequence.apply(Edit::Cut { at: frames(48 + 24), all: false }, &media()).unwrap();
    let second = sequence.spine[2].id;
    for frame in [0, 8, 16, 23] {
        assert_eq!(pose(&sequence, b, frame), pose(&whole, b, frame), "frame {frame} of the first half");
        assert_eq!(pose(&sequence, second, frame), pose(&whole, b, frame + 24), "frame {frame} of the second half");
    }
    // So does a node whose start is trimmed later.
    let mut trimmed = whole.clone();
    trimmed.apply(Edit::Trim { id: b, edge: Edge::Start, delta: frames(16) }, &media()).unwrap();
    for frame in [0, 8, 31] {
        assert_eq!(pose(&trimmed, b, frame), pose(&whole, b, frame + 16), "frame {frame} after the trim");
    }
    // At twice the speed the same moves take half as long.
    let mut fast = whole.clone();
    fast.apply(Edit::SetSpeed { id: b, speed: 2.0 }, &media()).unwrap();
    assert_eq!(pose(&fast, b, 12), pose(&whole, b, 24));
    sequence.apply(Edit::RemoveKeyframe { id: b, offset: frames(8) }, &media()).unwrap();
}

#[test]
fn only_a_node_with_one_before_it_on_the_spine_has_a_way_in() {
    use cutcraft_doc::Transition;
    let mut sequence = three();
    let (a, b) = (id(&sequence, "A"), id(&sequence, "B"));
    assert_eq!(sequence.apply(Edit::SetTransition { id: a, transition: Transition::Wipe }, &media()), Err(EditError::WrongPlace));
    assert_eq!(sequence.apply(Edit::SetTransition { id: b, transition: Transition::Dissolve }, &media()), Err(EditError::NothingToDo));
    sequence.apply(Edit::SetDissolve { id: b, duration: frames(24) }, &media()).unwrap();
    // A dissolve shows some of both pictures all the way; a dip shows neither at the cut.
    let at_cut =
        |sequence: &Sequence| sequence.spans().iter().filter_map(|span| span.levels(frames(48))).map(|(picture, _)| picture).collect::<Vec<_>>();
    assert!(at_cut(&sequence).iter().all(|level| *level > 0.0), "{:?}", at_cut(&sequence));
    sequence.apply(Edit::SetTransition { id: b, transition: Transition::Dip }, &media()).unwrap();
    assert_eq!(at_cut(&sequence), [0.0, 0.0]);
    // The sound still crosses.
    assert!(sequence.spans().iter().filter_map(|span| span.levels(frames(48))).all(|(_, sound)| sound > 0.0));
}

#[test]
fn a_node_keeps_other_takes_and_shows_the_one_chosen() {
    use cutcraft_doc::{AssetId, Take};
    let mut cut = Sequence::new("Cut", Format::default());
    let seconds = |count: f64| Tick::from_seconds_f64(count);
    let (long, short) = (AssetId(1), AssetId(2));
    let media: MediaLengths = [(long, seconds(10.0)), (short, seconds(2.0))].into();
    let node = Node::new("Wide", Content::Media { asset: long, source_in: seconds(1.0) }, seconds(4.0));
    cut.apply(Edit::Append { node }, &media).unwrap();
    cut.apply(Edit::Append { node: Node::new("After", Content::Title { text: "After".into() }, seconds(1.0)) }, &media).unwrap();
    let id = cut.spine[0].id;
    cut.apply(Edit::SetOpacity { id, opacity: 0.5 }, &media).unwrap();
    let close = Take { name: "Close".into(), content: Content::Media { asset: short, source_in: Tick::ZERO } };
    cut.apply(Edit::AddTake { id, take: close }, &media).unwrap();
    assert_eq!((cut.spine[0].name.as_str(), cut.spine[0].duration), ("Wide", seconds(4.0)), "adding a take changes nothing shown");

    // The shorter take has two seconds: the node shows it for that long, what follows closes up, and the settings stay.
    cut.apply(Edit::ChooseTake { id, take: 0 }, &media).unwrap();
    let node = &cut.spine[0];
    assert_eq!((node.name.as_str(), node.duration, node.opacity), ("Close", seconds(2.0), 0.5));
    assert_eq!(node.content, Content::Media { asset: short, source_in: Tick::ZERO });
    assert_eq!(cut.duration(), seconds(3.0));
    // What it showed is now the take, from where it was: choosing it again brings it back.
    assert_eq!(node.takes, [Take { name: "Wide".into(), content: Content::Media { asset: long, source_in: seconds(1.0) } }]);
    cut.apply(Edit::ChooseTake { id, take: 0 }, &media).unwrap();
    assert_eq!(cut.spine[0].content, Content::Media { asset: long, source_in: seconds(1.0) });

    cut.apply(Edit::ChooseTake { id, take: 3 }, &media).unwrap_err();
    cut.apply(Edit::AddTake { id, take: Take { name: "Nothing".into(), content: Content::Gap } }, &media).unwrap_err();
    cut.apply(Edit::RemoveTake { id, take: 0 }, &media).unwrap();
    assert!(cut.spine[0].takes.is_empty());
}

#[test]
fn a_gentle_move_starts_and_ends_slower_and_meets_the_even_one_at_the_keyframes_and_half_way() {
    let mut cut = Sequence::new("Cut", Format::default());
    cut.apply(Edit::Append { node: Node::new("Words", Content::Title { text: "Words".into() }, frames(48)) }, &media()).unwrap();
    let id = cut.spine[0].id;
    for keyframe in [key(0, 0.0, 1.0), key(40, 1.0, 1.0)] {
        cut.apply(Edit::SetKeyframe { id, keyframe }, &media()).unwrap();
    }
    let across = |cut: &Sequence, frame: i64| cut.spine[0].pose_at(frames(frame)).0.x;
    let even = [0, 10, 20, 30, 40].map(|frame| across(&cut, frame));
    cut.apply(Edit::SetSmooth { id, smooth: true }, &media()).unwrap();
    cut.apply(Edit::SetSmooth { id, smooth: true }, &media()).unwrap_err();
    let gentle = [0, 10, 20, 30, 40].map(|frame| across(&cut, frame));
    assert!(gentle[0] == even[0] && gentle[4] == even[4] && (gentle[2] - even[2]).abs() < 1.0e-9);
    assert!(gentle[1] < even[1] && gentle[3] > even[3], "{gentle:?} against {even:?}");
}

#[test]
fn a_node_playing_backwards_keeps_the_same_media_under_cuts_and_trims() {
    let played = |sequence: &Sequence, id: NodeId| {
        let node = sequence.node(id).unwrap();
        let Content::Media { source_in, .. } = node.content else { panic!() };
        (source_in, source_in + node.duration)
    };
    let mut sequence = three();
    let b = id(&sequence, "B");
    assert_eq!(sequence.apply(Edit::SetBackwards { id: id(&sequence, "A"), backwards: false }, &media()), Err(EditError::NothingToDo));
    sequence.apply(Edit::SetBackwards { id: b, backwards: true }, &media()).unwrap();
    let (from, until) = played(&sequence, b);
    // Its end is on its earliest media: a later end plays media from before that, and the latest stays.
    sequence.apply(Edit::Trim { id: b, edge: Edge::End, delta: frames(10) }, &media()).unwrap();
    assert_eq!(played(&sequence, b), (from - frames(10), until));
    // Its start is on its latest media: a later start gives up the latest, and the earliest stays.
    sequence.apply(Edit::Trim { id: b, edge: Edge::Start, delta: frames(8) }, &media()).unwrap();
    assert_eq!(played(&sequence, b), (from - frames(10), until - frames(8)));
    // Cut in two, the earlier half plays the later media, and between them they play what the whole did.
    let whole = played(&sequence, b);
    let at = sequence.start_of_node(b).unwrap() + frames(20);
    sequence.apply(Edit::Cut { at, all: false }, &media()).unwrap();
    let index = sequence.spine.iter().position(|node| node.id == b).unwrap();
    let (first, second) = (played(&sequence, b), played(&sequence, sequence.spine[index + 1].id));
    assert!(sequence.spine[index + 1].backwards);
    assert_eq!((second.0, second.1, first.1), (whole.0, first.0, whole.1));

    // A, at the head of its media, has nothing to play after its end when it plays backwards, and much before its start.
    let a = id(&sequence, "A");
    sequence.apply(Edit::SetBackwards { id: a, backwards: true }, &media()).unwrap();
    assert_eq!(sequence.apply(Edit::Trim { id: a, edge: Edge::End, delta: frames(10) }, &media()), Err(EditError::NothingToDo));
    sequence.apply(Edit::Trim { id: a, edge: Edge::Start, delta: frames(-10) }, &media()).unwrap();
    assert_eq!(played(&sequence, a), (frames(0), frames(58)));
    assert_eq!(sequence.apply(Edit::SetBackwards { id: a, backwards: true }, &media()), Err(EditError::NothingToDo));

    // Documents keep the direction.
    let mut event = Event::new("Event");
    event.assets.push(library().events[0].assets[0].clone());
    for document in [Doc::Fcpxml, Doc::Otio] {
        let mut report = Report::default();
        let text = interchange::write(&event, &sequence, document, &mut report).unwrap();
        let read = interchange::read(&text, document, "Read", &mut Library::new("Read"), &mut report).unwrap();
        let back: Vec<bool> = read.sequences[0].spine.iter().map(|node| node.backwards).collect();
        assert_eq!(back, sequence.spine.iter().map(|node| node.backwards).collect::<Vec<_>>(), "{document:?}");
    }
}

#[test]
fn media_is_marked_and_found_by_its_name_and_keywords() {
    let mut library = library();
    let event = &mut library.events[0];
    let words = Asset::keywords_of(" Night ,rain,, night,  a street at dusk ");
    assert_eq!(words, ["Night", "rain", "a street at dusk"], "each once, without the space around it");
    assert!(Asset::keywords_of(&"word,".repeat(500)).len() < 500 && Asset::keywords_of(&"x".repeat(5000)).is_empty());
    assert!(event.sort_media(A, None, Some(words)));
    assert_eq!(event.assets[0].rating, cutcraft_doc::Rating::Unrated, "keywords alone leave the rating");
    assert!(event.sort_media(A, Some(cutcraft_doc::Rating::Favorite), None));
    assert_eq!(event.assets[0].keywords.len(), 3, "and a rating alone leaves the keywords");
    assert!(!event.sort_media(AssetId(99), Some(cutcraft_doc::Rating::Rejected), None));
    let asset = &event.assets[0];
    // Every word of the search has to be in the name or a keyword; capitals do not matter.
    for (search, found) in [("", true), ("NIGHT", true), ("take1 rain", true), ("dusk street", true), ("rain snow", false), ("day", false)] {
        assert_eq!(asset.found_by(search), found, "{search:?}");
    }
    // The marks are kept in the library file.
    let read = Library::from_json(&library.to_json().unwrap()).unwrap();
    assert_eq!(read.events[0].assets[0], library.events[0].assets[0]);
}

#[test]
fn a_held_frame_goes_in_at_a_cut_and_lasts_as_long_as_it_is_asked_to() {
    let mut sequence = three();
    let before = sequence.duration();
    let c = id(&sequence, "C");
    // Twelve frames into B, which plays its media from frame 100.
    sequence.apply(Edit::Freeze { at: frames(60), duration: frames(24) }, &media()).unwrap();
    assert_eq!(sequence.duration(), before + frames(24));
    assert_eq!(sequence.start_of_node(c).unwrap(), frames(120), "what comes after follows");
    let held = sequence.spine.iter().find(|node| node.held).unwrap().clone();
    assert_eq!((sequence.start_of_node(held.id).unwrap(), held.duration), (frames(60), frames(24)));
    let Content::Media { source_in, .. } = held.content else { panic!() };
    assert_eq!(source_in, frames(112), "the frame that was showing there");
    assert_eq!(held.media_at(frames(20), frames(1)), Tick::ZERO, "and it stays on it");
    // It has no end of media to stop at, and trimming its start does not change the frame.
    sequence.apply(Edit::Trim { id: held.id, edge: Edge::End, delta: frames(5000) }, &media()).unwrap();
    sequence.apply(Edit::Trim { id: held.id, edge: Edge::Start, delta: frames(10) }, &media()).unwrap();
    let longer = sequence.node(held.id).unwrap();
    assert_eq!((longer.duration, &longer.content), (frames(5014), &held.content));
    // Slipping it holds another frame; it has no speed to change.
    sequence.apply(Edit::Slip { id: held.id, delta: frames(5000) }, &media()).unwrap();
    let Content::Media { source_in, .. } = sequence.node(held.id).unwrap().content else { panic!() };
    assert_eq!(source_in, frames(999), "the media's last frame at the latest");
    assert_eq!(sequence.apply(Edit::SetSpeed { id: held.id, speed: 2.0 }, &media()), Err(EditError::NotMedia));
    // Only media can be held, and for a frame at least.
    assert_eq!(sequence.apply(Edit::Freeze { at: frames(60), duration: Tick::ZERO }, &media()), Err(EditError::BadValue));
    assert_eq!(sequence.apply(Edit::Freeze { at: frames(900_000), duration: frames(24) }, &media()), Err(EditError::WrongPlace));

    // Documents keep which frame is held, and that it is.
    let mut event = Event::new("Event");
    event.assets.push(library().events[0].assets[0].clone());
    for document in [Doc::Fcpxml, Doc::Otio] {
        let mut report = Report::default();
        let text = interchange::write(&event, &sequence, document, &mut report).unwrap();
        let read = interchange::read(&text, document, "Read", &mut Library::new("Read"), &mut report).unwrap();
        let got: Vec<_> = read.sequences[0].spine.iter().map(|node| (node.held, node.duration)).collect();
        assert_eq!(got, sequence.spine.iter().map(|node| (node.held, node.duration)).collect::<Vec<_>>(), "{document:?}");
        let back = read.sequences[0].spine.iter().find(|node| node.held).unwrap();
        let Content::Media { source_in, .. } = back.content else { panic!() };
        assert_eq!(source_in, frames(999), "{document:?}");
    }
}

#[test]
fn a_document_carries_grouped_angles_as_the_angle_shown() {
    use cutcraft_doc::Angle;
    let mut library = library();
    let event = &mut library.events[0];
    let group =
        event.group_media(AssetId(2), "Scene", vec![Angle { asset: A, offset: Tick::ZERO }, Angle { asset: A, offset: frames(100) }]).unwrap();
    assert_eq!(event.media_lengths()[&group], frames(900));
    assert_eq!(event.played(group, 1).map(|(asset, later)| (asset.id, later)), Some((A, frames(100))));
    assert_eq!(event.played(A, 7).map(|(asset, later)| (asset.id, later)), Some((A, Tick::ZERO)), "an angle is nothing to plain media");
    assert!(event.played(group, 2).is_none());
    let mut sequence = Sequence::new("Angles", Format::default());
    let node = Node::new("Scene", Content::Media { asset: group, source_in: frames(10) }, frames(48));
    sequence.apply(Edit::Append { node }, &event.media_lengths()).unwrap();
    let id = sequence.spine[0].id;
    sequence.apply(Edit::SetAngle { id, angle: 1, sound: None }, &event.media_lengths()).unwrap();
    assert_eq!(sequence.apply(Edit::SetAngle { id, angle: 1, sound: None }, &event.media_lengths()), Err(EditError::NothingToDo));
    assert_eq!(sequence.apply(Edit::SetAngle { id, angle: 500, sound: None }, &event.media_lengths()), Err(EditError::BadValue));
    for document in [Doc::Fcpxml, Doc::Otio] {
        let mut report = Report::default();
        let text = interchange::write(event, &sequence, document, &mut report).unwrap();
        assert!(report.warnings().any(|entry| entry.message.contains("angle")), "{report:?}");
        let read = interchange::read(&text, document, "Read", &mut Library::new("Read"), &mut report).unwrap();
        // What comes back is plain media, from where the angle was playing.
        let back = &read.sequences[0].spine[0];
        let Content::Media { asset, source_in } = back.content else { panic!() };
        let media = read.asset(asset).unwrap();
        assert_eq!((media.name.as_str(), media.angles.len(), source_in, back.duration), ("take1.mov", 0, frames(110), frames(48)), "{document:?}");
    }
    // The library file keeps the group.
    let read = Library::from_json(&library.to_json().unwrap()).unwrap();
    assert_eq!(read.events[0].assets.last().unwrap().angles.len(), 2);
}

#[test]
fn a_stretch_of_the_spine_is_taken_away_closing_up_or_leaving_a_gap() {
    // A, B and C, 48 frames each, with a node attached 12 frames into B.
    let mut sequence = three();
    sequence.apply(Edit::Attach { at: frames(60), lane: 1, node: clip("Over", 300, 12) }, &media()).unwrap();
    let whole = sequence.duration();
    let mut closed = sequence.clone();
    // From the middle of A to the middle of C.
    closed.apply(Edit::RemoveRange { from: frames(24), until: frames(120), close: true }, &media()).unwrap();
    assert_eq!(closed.duration(), whole - frames(96));
    assert_eq!(names(&closed), ["A", "C"], "what is left of A and of C meet");
    assert!(closed.placed().iter().all(|placed| placed.node.name != "Over"), "what was attached in it went with it");
    let Content::Media { source_in, .. } = closed.spine[1].content else { panic!() };
    assert_eq!(source_in, frames(224), "C goes on from where it was cut");

    let mut lifted = sequence.clone();
    lifted.apply(Edit::RemoveRange { from: frames(24), until: frames(120), close: false }, &media()).unwrap();
    assert_eq!(lifted.duration(), whole, "nothing moves");
    assert!(lifted.spine[1].is_gap() && lifted.spine[1].duration == frames(96));
    let over = lifted.placed().into_iter().find(|placed| placed.node.name == "Over").unwrap();
    assert_eq!(over.start, frames(60), "what was attached plays where it did, over the gap");
    // A stretch with nothing in it, or past the end, is nothing to take away.
    for (from, until) in [(48, 48), (60, 20), (5000, 6000)] {
        let nothing = Edit::RemoveRange { from: frames(from), until: frames(until), close: true };
        assert_eq!(sequence.apply(nothing, &media()), Err(EditError::NothingToDo));
    }
    // One that runs past the end stops at the end.
    sequence.apply(Edit::RemoveRange { from: frames(100), until: frames(9000), close: true }, &media()).unwrap();
    assert_eq!(sequence.duration(), frames(100));
}

#[test]
fn a_node_slides_between_its_neighbours_and_plays_what_it_did() {
    let played = |sequence: &Sequence, name: &str| {
        let node = sequence.node(id(sequence, name)).unwrap();
        let Content::Media { source_in, .. } = node.content else { panic!() };
        (sequence.start_of_node(node.id).unwrap(), source_in, node.duration)
    };
    let mut sequence = three();
    let (b, whole) = (id(&sequence, "B"), sequence.duration());
    sequence.apply(Edit::Slide { id: b, delta: frames(10) }, &media()).unwrap();
    assert_eq!(sequence.duration(), whole);
    assert_eq!(played(&sequence, "B"), (frames(58), frames(100), frames(48)), "later, with the same media");
    assert_eq!(played(&sequence, "A"), (frames(0), frames(0), frames(58)), "A plays on to meet it");
    assert_eq!(played(&sequence, "C"), (frames(106), frames(210), frames(38)), "C starts later, further into its media");
    // It cannot go further than its neighbours have length to give, less a frame.
    sequence.apply(Edit::Slide { id: b, delta: frames(5000) }, &media()).unwrap();
    assert_eq!(played(&sequence, "C").2, frames(1));
    // Earlier: A, which starts at the head of its media, gives its end; C can only take back what it has before it.
    sequence.apply(Edit::Slide { id: b, delta: frames(-5000) }, &media()).unwrap();
    assert_eq!(played(&sequence, "A").2, frames(1));
    assert_eq!(played(&sequence, "B"), (frames(1), frames(100), frames(48)));
    assert_eq!(sequence.duration(), whole);
    // The first and the last node have a neighbour missing.
    for name in ["A", "C"] {
        assert_eq!(sequence.apply(Edit::Slide { id: id(&sequence, name), delta: frames(4) }, &media()), Err(EditError::WrongPlace));
    }
}

#[test]
fn an_edit_decision_list_carries_the_spine_s_media_and_says_what_it_leaves_out() {
    use craft_timeline::edl;
    // A, a gap and C on the spine, with a node attached; C plays at twice its speed, and A is marked.
    let mut library = library();
    let event = &mut library.events[0];
    let lengths = event.media_lengths();
    let sequence = &mut event.sequences[0];
    let (a, c) = (id(sequence, "A"), id(sequence, "C"));
    sequence.apply(Edit::SetSpeed { id: c, speed: 2.0 }, &lengths).unwrap();
    sequence.apply(Edit::AddMarker { id: a, offset: frames(12), name: "Look".into() }, &lengths).unwrap();
    assert_eq!(Doc::from_extension(".EDL"), Some(Doc::Edl));
    let mut report = Report::default();
    let text = interchange::write(event, &event.sequences[0], Doc::Edl, &mut report).unwrap();
    assert!(report.warnings().any(|entry| entry.message.contains("attached")), "{report:?}");
    let list = edl::parse(&text, &mut Report::default());
    assert_eq!(list.title.as_deref(), Some("Cut"));
    assert_eq!(list.events.len(), 2, "{text}");
    let rate = FrameRate::FPS_24;
    let times = |event: &edl::Event| event.lines[0].tcs.map(|time| time.frames(rate, false));
    let hour = 3600 * 24;
    // Source in and out, then where it is in the sequence, which starts at one hour.
    assert_eq!(times(&list.events[0]), [0, 48, hour, hour + 48], "{text}");
    assert_eq!(times(&list.events[1]), [200, 248, hour + 96, hour + 120], "C plays its 48 frames of media in 24: {text}");
    assert_eq!(list.events[0].from_clip.as_deref(), Some("A"));
    assert_eq!(list.events[0].files, ["/media/take1.mov"]);
    assert_eq!(list.events[0].locs.len(), 1, "{text}");
    assert!(list.events[0].m2.is_empty() && list.events[1].m2.iter().any(|(_, speed)| *speed == 48.0), "{:?}", list.events[1].m2);
}

#[test]
fn an_edit_decision_list_reads_back_as_the_spine_it_was_written_from() {
    let mut library = library();
    let event = &mut library.events[0];
    let lengths = event.media_lengths();
    let sequence = &mut event.sequences[0];
    let (a, c) = (id(sequence, "A"), id(sequence, "C"));
    sequence.apply(Edit::SetSpeed { id: c, speed: 2.0 }, &lengths).unwrap();
    sequence.apply(Edit::AddMarker { id: a, offset: frames(12), name: "Look".into() }, &lengths).unwrap();
    let wrote = event.sequences[0].clone();
    let text = interchange::write(event, &wrote, Doc::Edl, &mut Report::default()).unwrap();

    let mut into = Library::new("Read");
    let mut report = Report::default();
    let read = interchange::read(&text, Doc::Edl, "Read", &mut into, &mut report).unwrap();
    assert!(report.warnings().any(|entry| entry.message.contains("frame rate")), "it says what it had to guess: {report:?}");
    let got = &read.sequences[0];
    assert_eq!(got.name, "Cut");
    // What plays when on the spine, gap and all; the attached node was never in the list.
    let spine = |sequence: &Sequence| sequence.spine.iter().map(|node| (node.is_gap(), node.duration, node.speed)).collect::<Vec<_>>();
    assert_eq!(spine(got), spine(&wrote));
    assert!(got.spine.iter().all(|node| node.attached.is_empty()));
    let source = |sequence: &Sequence, at: usize| match sequence.spine[at].content {
        Content::Media { source_in, .. } => source_in,
        _ => panic!("not media"),
    };
    assert_eq!((source(got, 0), source(got, 2)), (source(&wrote, 0), source(&wrote, 2)));
    assert_eq!(got.spine[0].markers, wrote.spine[0].markers);
    assert_eq!(got.spine[0].name, "A");
    // The media is named with its file, and is long enough for what plays of it.
    let lengths = read.media_lengths();
    assert!(read.assets.iter().all(|asset| asset.path.is_some() && asset.video.is_some()), "{:?}", read.assets);
    for node in &got.spine {
        if let Content::Media { asset, source_in } = node.content {
            assert!(lengths[&asset] >= source_in + node.source_of(node.duration));
        }
    }
}

#[test]
fn a_list_from_elsewhere_reads_with_its_sound_below_and_its_motion() {
    // Reel timecodes from an hour, a dissolve, sound of its own under the pictures, a held frame and a backwards one.
    let text = "TITLE: Elsewhere\nFCM: NON-DROP FRAME\n\
        001  TAPE1    V     C        01:00:00:00 01:00:02:00 10:00:00:00 10:00:02:00\n\
        002  TAPE1    V     C        01:00:02:00 01:00:02:00 10:00:02:00 10:00:02:00\n\
        002  TAPE2    V     D    012 00:00:10:00 00:00:11:00 10:00:02:00 10:00:03:00\n\
        003  MUSIC    AA    C        00:00:00:00 00:00:03:00 10:00:00:00 10:00:03:00\n\
        004  TAPE2    V     C        00:00:20:00 00:00:20:01 10:00:03:00 10:00:04:00\n\
        M2   TAPE2    000.0                      00:00:20:00\n\
        005  TAPE2    V     C        00:00:30:00 00:00:31:00 10:00:04:00 10:00:05:00\n\
        M2   TAPE2    -024.0                     00:00:30:23\n\
        006  TAPE2    V     C        00:00:40:00 00:00:41:00 10:00:04:12 10:00:05:12\n";
    let mut into = Library::new("Read");
    let mut report = Report::default();
    let read = interchange::read(text, Doc::Edl, "Read", &mut into, &mut report).unwrap();
    let said = |part: &str| report.warnings().any(|entry| entry.message.contains(part));
    assert!(said("came in as cuts") && said("were left out") && said("reels, not files"), "{report:?}");
    let got = &read.sequences[0];
    assert_eq!(got.name, "Elsewhere");
    let second = Tick::from_seconds_f64(1.0);
    // The list starts at ten hours; the sequence starts at nothing. The event that plays over another is left out.
    assert_eq!(got.spine.iter().map(|node| node.duration).collect::<Vec<_>>(), [second * 2, second, second, second]);
    assert_eq!(
        got.spine.iter().map(|node| (node.held, node.backwards)).collect::<Vec<_>>(),
        [(false, false), (false, false), (true, false), (false, true)]
    );
    // The sound lies under the first node, from the start, for all three seconds.
    let under = &got.spine[0].attached;
    assert_eq!(under.len(), 1);
    assert!(under[0].lane < 0 && under[0].offset == Tick::ZERO && under[0].node.duration == second * 3);
    // Three reels: two of pictures, one of stereo sound alone.
    assert_eq!(read.assets.len(), 3);
    let music = read.assets.iter().find(|asset| asset.name == "MUSIC").unwrap();
    assert!(music.video.is_none() && music.audio.is_some_and(|audio| audio.channels == 2));
    // Every edit still works on what was read: its media is long enough to be what it is.
    let lengths = read.media_lengths();
    let mut cut = got.clone();
    let id = cut.spine[0].id;
    cut.apply(Edit::Cut { at: second, all: false }, &lengths).unwrap();
    assert!(cut.apply(Edit::Trim { id, edge: Edge::End, delta: -frames(6) }, &lengths).is_ok());
}

#[test]
fn captions_are_read_from_a_file_kept_in_order_and_written_as_another_kind() {
    use cutcraft_doc::{Caption, captions};
    let srt = b"1\n00:00:03,000 --> 00:00:04,500\n<i>Later</i>\n\n2\n00:00:01,000 --> 00:00:02,000\nFirst\nof two lines\n\n3\n00:00:05,000 --> 00:00:06,000\n\n";
    let (read, _) = captions::read(srt, Some("srt")).unwrap();
    let second = Tick::from_seconds_f64(1.0);
    // In the order they start, as plain text; the one with no text is not a caption.
    assert_eq!(read.iter().map(|caption| caption.text.as_str()).collect::<Vec<_>>(), ["First\nof two lines", "Later"]);
    assert_eq!((read[0].start, read[0].end), (second, second * 2));
    assert!(captions::read(b"\x00\x01 nothing like captions", None).is_err());

    // They are the sequence's by one edit, which keeps them in order and takes none that is not a caption.
    let mut sequence = three();
    let lengths = MediaLengths::new();
    let backwards: Vec<Caption> = read.iter().rev().cloned().collect();
    sequence.apply(Edit::SetCaptions { captions: backwards }, &lengths).unwrap();
    assert_eq!(sequence.captions, read);
    assert_eq!(sequence.apply(Edit::SetCaptions { captions: read.clone() }, &lengths), Err(EditError::NothingToDo));
    for bad in [Caption { start: second, end: second, text: "No length".into() }, Caption { start: Tick::ZERO, end: second, text: "  ".into() }] {
        assert_eq!(sequence.apply(Edit::SetCaptions { captions: vec![bad] }, &lengths), Err(EditError::BadValue));
    }
    assert_eq!(sequence.captions, read, "what is refused changes nothing");
    // Which shows when: none between them, and each from its start until just before its end.
    let at = |seconds: f64| captions::at(&sequence.captions, Tick::from_seconds_f64(seconds)).map(|caption| caption.text.as_str());
    assert_eq!([at(0.5), at(1.0), at(2.0), at(3.5)], [None, Some("First\nof two lines"), None, Some("Later")]);
    // A change to the spine leaves them at their times.
    let a = id(&sequence, "A");
    sequence.apply(Edit::Delete { id: a }, &lengths).unwrap();
    assert_eq!(sequence.captions, read);

    // Written as another kind of file and read again, they are the same captions.
    let vtt = captions::write(&sequence.captions, ".VTT", FrameRate::FPS_24).unwrap();
    assert!(vtt.starts_with(b"WEBVTT"));
    assert_eq!(captions::read(&vtt, Some("vtt")).unwrap().0, read);
    assert!(captions::write(&sequence.captions, "doc", FrameRate::FPS_24).is_err());
    // And they are kept with the library.
    let mut library = library();
    library.events[0].sequences[0] = sequence.clone();
    let kept = Library::from_json(&library.to_json().unwrap()).unwrap();
    assert_eq!(kept.events[0].sequences[0].captions, read);
}

#[test]
fn media_is_fitted_to_a_stretch_by_its_speed_and_nothing_else_moves() {
    // A, B and C, each of 48 frames. 96 frames of media go over B alone: at twice the speed.
    let mut sequence = three();
    let before = sequence.clone();
    sequence.apply(Edit::Fit { from: frames(48), until: frames(96), node: clip("New", 500, 96) }, &media()).unwrap();
    assert_eq!(names(&sequence), ["A", "New", "C"]);
    let new = &sequence.spine[1];
    assert_eq!((new.duration, new.speed), (frames(48), 2.0));
    assert_eq!(new.source_of(new.duration), frames(96), "all of the media plays");
    assert_eq!(sequence.duration(), before.duration());
    // Less media than the stretch plays slower, over parts of two nodes, which keep what is left of them.
    let mut sequence = before.clone();
    sequence.apply(Edit::Fit { from: frames(24), until: frames(72), node: clip("New", 500, 24) }, &media()).unwrap();
    assert_eq!(
        sequence.spine.iter().map(|node| (node.name.as_str(), node.duration)).collect::<Vec<_>>(),
        [("A", frames(24)), ("New", frames(48)), ("B", frames(24)), ("C", frames(48))]
    );
    assert_eq!(sequence.spine[1].speed, 0.5);
    // A speed no node can have, a stretch of no length, and what is not media are refused, and change nothing.
    let mut sequence = before.clone();
    let title = Node::new("Words", Content::Title { text: "Hi".into() }, frames(24));
    for (edit, why) in [
        (Edit::Fit { from: frames(0), until: frames(2), node: clip("New", 0, 960) }, EditError::BadValue),
        (Edit::Fit { from: frames(48), until: frames(48), node: clip("New", 0, 48) }, EditError::BadTime),
        (Edit::Fit { from: frames(0), until: frames(48), node: title }, EditError::NotMedia),
    ] {
        assert_eq!(sequence.apply(edit, &media()), Err(why));
    }
    assert_eq!(sequence, before);
}

#[test]
fn a_colour_look_is_read_from_a_table_file_kept_in_its_event_and_taken_off_with_it() {
    use cutcraft_doc::looks;
    // A table of two steps that swaps red and blue: red changes fastest in the file.
    let mut cube = String::from("TITLE \"Swapped\"\nLUT_3D_SIZE 2\n");
    for blue in 0..2 {
        for green in 0..2 {
            for red in 0..2 {
                cube.push_str(&format!("{blue}.0 {green}.0 {red}.0\n"));
            }
        }
    }
    let (title, size, data) = looks::read("swapped.cube", cube.as_bytes()).unwrap();
    assert_eq!((title.as_str(), size, data.len()), ("Swapped", 2, 24));
    assert!(looks::read("words.cube", b"not a table").is_err());

    let mut library = library();
    let event = &mut library.events[0];
    let look_id = event.add_look(&title, size, data.clone()).unwrap();
    assert_eq!(event.add_look("Short", 3, data.clone()), None, "a table with too few entries is not a look");
    let look = &event.looks[0];
    // Between its entries a colour is between what they say.
    let [red, green, blue] = look.sample([0.75, 0.5, 0.0]);
    assert!((red - 0.0).abs() < 1e-6 && (green - 0.5).abs() < 1e-6 && (blue - 0.75).abs() < 1e-6, "{red}, {green}, {blue}");

    // A node is put through it by its colour settings; with the look gone, the node is as it was.
    let lengths = event.media_lengths();
    let node = id(&event.sequences[0], "A");
    let colour = cutcraft_doc::Colour { look: Some(look_id), look_strength: 0.5, ..Default::default() };
    event.sequences[0].apply(Edit::SetColour { id: node, colour }, &lengths).unwrap();
    let too_much = cutcraft_doc::Colour { look_strength: 1.5, ..colour };
    assert_eq!(event.sequences[0].apply(Edit::SetColour { id: node, colour: too_much }, &lengths), Err(EditError::BadValue));
    // A timeline document does not carry the look, and says so.
    let mut report = Report::default();
    let text = interchange::write(event, &event.sequences[0], Doc::Otio, &mut report).unwrap();
    assert!(report.warnings().any(|entry| entry.message.contains("colour looks")), "{report:?}");
    let mut into = Library::new("Read");
    let read = interchange::read(&text, Doc::Otio, "Read", &mut into, &mut Report::default()).unwrap();
    assert!(read.sequences[0].placed().iter().all(|placed| placed.node.colour.look.is_none()));
    // It is kept with the library.
    let kept = Library::from_json(&library.to_json().unwrap()).unwrap();
    assert_eq!(kept.events[0].looks, library.events[0].looks);
    let event = &mut library.events[0];
    assert!(event.remove_look(look_id) && !event.remove_look(look_id));
    assert_eq!(event.sequences[0].spine[0].colour.look, None);
}

#[test]
fn a_tone_curve_goes_through_its_points_and_never_turns_back() {
    use cutcraft_doc::Colour;
    let straight = Colour::default();
    for step in 0..=40 {
        let tone = f64::from(step) / 40.0;
        assert!((straight.curved(tone) - tone).abs() < 1e-9, "the usual curve changes nothing: {tone}");
    }
    // Dark tones held down, light ones pushed up, with a flat stretch between.
    let bent = Colour { curve: [0.0, 0.1, 0.5, 0.5, 1.0], ..Colour::default() };
    assert!(bent.is_valid());
    for (tone, becomes) in [(0.0, 0.0), (0.25, 0.1), (0.5, 0.5), (0.75, 0.5), (1.0, 1.0)] {
        assert!((bent.curved(tone) - becomes).abs() < 1e-9, "{tone}");
    }
    let tones: Vec<f64> = (0..=200).map(|step| bent.curved(f64::from(step) / 200.0)).collect();
    assert!(tones.windows(2).all(|pair| pair[0] <= pair[1] + 1e-12), "a lighter tone never comes out darker");
    assert!(tones.iter().all(|tone| (0.0..=1.0).contains(tone)));
    // A curve that turns back, or leaves 0 to 1, is not one.
    assert!(!Colour { curve: [0.0, 0.5, 0.4, 0.75, 1.0], ..Colour::default() }.is_valid());
    assert!(!Colour { curve: [0.0, 0.25, 0.5, 0.75, 1.5], ..Colour::default() }.is_valid());
    // A library written before there were curves reads with the usual one.
    let old = serde_json::to_string(&Colour::default()).unwrap().replace("\"curve\":[0.0,0.25,0.5,0.75,1.0],", "");
    assert!(!old.contains("curve"));
    assert_eq!(serde_json::from_str::<Colour>(&old).unwrap(), Colour::default());
}
