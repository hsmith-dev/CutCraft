//! Every change to a sequence, as a value.
//!
//! The GUI, the CLI and the automation interface all change a sequence by applying an [`Edit`]. An
//! edit either applies whole or returns an [`EditError`] and leaves the sequence as it was. Times are
//! put on the sequence's frame grid before use.

use std::collections::BTreeMap;

use craft_time::Tick;
use serde::{Deserialize, Serialize};

use crate::model::{
    AssetId, Attached, Colour, Content, Crop, Keyframe, Level, Marker, Node, NodeId, Place, Placement, SPEEDS, Sequence, Take, TitleStyle, Tone,
    Transition,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Edge {
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "edit")]
pub enum Edit {
    /// Put a node at the end of the spine.
    Append {
        node: Node,
    },
    /// Put a node into the spine at `at`, pushing everything after it later. A node playing at `at` is cut in two.
    Insert {
        at: Tick,
        node: Node,
    },
    /// Put a node over the spine at `at`, replacing what plays there. Nothing after it moves.
    Overwrite {
        at: Tick,
        node: Node,
    },
    /// Put a node of media over the spine from `from` until `until`, replacing what plays there, at whatever speed
    /// makes all of the node play in that time. Nothing after it moves. Refused when that speed is one no node can
    /// have.
    Fit {
        from: Tick,
        until: Tick,
        node: Node,
    },
    /// Attach a node at `at`, in `lane`, to the spine node playing there.
    Attach {
        at: Tick,
        lane: i32,
        node: Node,
    },
    /// Remove a node. After a spine node, everything moves earlier; what was attached to it goes with it.
    Delete {
        id: NodeId,
    },
    /// Remove a node and leave a gap of its length, so nothing moves. What was attached to it stays.
    Lift {
        id: NodeId,
    },
    /// Cut the spine node at `at` in two. With `all`, also every attached node playing at `at`.
    Cut {
        at: Tick,
        all: bool,
    },
    /// Take a stretch of the spine away, with what is attached in it. With `close` what follows moves earlier to
    /// close it up; without, a gap holds its place and keeps what was attached.
    RemoveRange {
        from: Tick,
        until: Tick,
        close: bool,
    },
    /// Move a spine node between its neighbours by `delta` (positive is later), keeping what it plays and its length:
    /// the node before it gets that much longer and the one after it starts that much later, or the other way.
    Slide {
        id: NodeId,
        delta: Tick,
    },
    /// Hold the frame the spine shows at `at` for `duration`: the node there is cut, and a node showing that one
    /// frame, in silence, goes in at the cut. Everything after follows.
    Freeze {
        at: Tick,
        duration: Tick,
    },
    /// Move one edge of a node by `delta` (positive is later). On the spine, everything after it follows.
    Trim {
        id: NodeId,
        edge: Edge,
        delta: Tick,
    },
    /// Move the cut between a spine node and the next one by `delta`. Neither's far edge moves.
    Roll {
        id: NodeId,
        delta: Tick,
    },
    /// Show a different range of the node's media, by `delta`, without moving or resizing the node.
    Slip {
        id: NodeId,
        delta: Tick,
    },
    /// Move a spine node to position `to` in the spine. What is attached to it goes with it.
    Reorder {
        id: NodeId,
        to: usize,
    },
    /// Move an attached node to start at `at`, in `lane`.
    MoveAttached {
        id: NodeId,
        at: Tick,
        lane: i32,
    },
    SetEnabled {
        id: NodeId,
        enabled: bool,
    },
    SetGain {
        id: NodeId,
        gain_db: f64,
    },
    /// The sequence's captions, all of them at once. They are kept in the order they start.
    SetCaptions {
        captions: Vec<crate::model::Caption>,
    },
    /// Whether the captions are drawn into the picture.
    BurnCaptions {
        on: bool,
    },
    /// What is done to a node's picture before it is placed, in order: all of its effects at once.
    SetEffects {
        id: NodeId,
        effects: Vec<crate::model::Effect>,
    },
    /// Shape a node's sound: where it sits between left and right, and what is cut from its low and high ends.
    SetTone {
        id: NodeId,
        tone: Tone,
    },
    SetOpacity {
        id: NodeId,
        opacity: f64,
    },
    /// Choose how a spine node comes in over the one before it, for as long as its dissolve.
    SetTransition {
        id: NodeId,
        transition: Transition,
    },
    /// Say where the node's picture is and how much it covers at one moment of the node. With two or more, the
    /// picture moves between them. A keyframe already at that moment is replaced.
    SetKeyframe {
        id: NodeId,
        keyframe: Keyframe,
    },
    RemoveKeyframe {
        id: NodeId,
        offset: Tick,
    },
    /// Whether the picture starts and stops gently between keyframes, where otherwise it moves evenly.
    SetSmooth {
        id: NodeId,
        smooth: bool,
    },
    /// Which angle of grouped media a node shows, counted from 0, and which it sounds: the same one when `sound`
    /// is left out.
    SetAngle {
        id: NodeId,
        angle: usize,
        #[serde(default)]
        sound: Option<usize>,
    },
    /// Whether a node plays its media backwards: the same media in the same time, from its end to its start.
    SetBackwards {
        id: NodeId,
        backwards: bool,
    },
    /// Give a node another take: something else it could show in the same place. The node goes on showing what it did.
    AddTake {
        id: NodeId,
        take: Take,
    },
    /// Show one of a node's takes, by its place among them, in place of what the node shows; that becomes a take.
    /// The node keeps its length, its place and its settings. If the take's media is shorter than the node needs,
    /// the node gets shorter.
    ChooseTake {
        id: NodeId,
        take: usize,
    },
    RemoveTake {
        id: NodeId,
        take: usize,
    },
    /// Say how loud the node is at one moment of it. With two or more, the level moves between them. A level
    /// already at that moment is replaced.
    SetLevel {
        id: NodeId,
        level: Level,
    },
    RemoveLevel {
        id: NodeId,
        offset: Tick,
    },
    /// Play the node's media faster or slower. The node plays the same media, so its length changes.
    SetSpeed {
        id: NodeId,
        speed: f64,
    },
    SetRole {
        id: NodeId,
        role: String,
    },
    /// Put the node's picture somewhere in the frame, at a size and an angle.
    SetPlacement {
        id: NodeId,
        placement: Placement,
    },
    SetCrop {
        id: NodeId,
        crop: Crop,
    },
    /// Make the node's picture lighter or darker, stronger or weaker in tone and colour, warmer or cooler.
    SetColour {
        id: NodeId,
        colour: Colour,
    },
    /// Bring the node up from nothing over `fade_in` and down to nothing over `fade_out`.
    SetFades {
        id: NodeId,
        fade_in: Tick,
        fade_out: Tick,
    },
    /// Dissolve the spine node before `id` into it over `duration`, centred on the cut. Zero makes it a cut again.
    /// Media needs half of `duration` to spare past the cut on each side.
    SetDissolve {
        id: NodeId,
        duration: Tick,
    },
    Rename {
        id: NodeId,
        name: String,
    },
    SetTitle {
        id: NodeId,
        text: String,
    },
    /// Choose the colour of a title's letters, the side its lines are set against, and the plate behind them.
    SetTitleStyle {
        id: NodeId,
        style: TitleStyle,
    },
    /// Mark the node at `offset` from its start.
    AddMarker {
        id: NodeId,
        offset: Tick,
        name: String,
    },
    /// Take away the node's marker at `offset` from its start.
    RemoveMarker {
        id: NodeId,
        offset: Tick,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    NoSuchNode(NodeId),
    /// The node has no length, or the lane is 0.
    BadNode,
    /// The time is before the sequence's start.
    BadTime,
    /// The edit needs a spine node and the node is attached, or the other way round.
    WrongPlace,
    /// There is no cut at that place, or no room to move it.
    NothingToDo,
    /// The value is not a number in the allowed range.
    BadValue,
    /// The node is not media.
    NotMedia,
    /// The media has too little to spare past the cut for the dissolve.
    NoSpare,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::NoSuchNode(id) => write!(f, "the sequence has no node {}", id.0),
            EditError::BadNode => write!(f, "the node has no length, or its lane is 0"),
            EditError::BadTime => write!(f, "the time is before the start of the sequence"),
            EditError::WrongPlace => write!(f, "that edit does not apply to a node in this place"),
            EditError::NothingToDo => write!(f, "there is nothing there to change"),
            EditError::BadValue => write!(f, "the value is out of range"),
            EditError::NotMedia => write!(f, "that edit is for a node that plays media"),
            EditError::NoSpare => write!(f, "the media has too little to spare past the cut for a dissolve that long"),
        }
    }
}

impl std::error::Error for EditError {}

/// How long each asset is: what trims and slips may not pass. An asset not listed is unbounded.
pub type MediaLengths = BTreeMap<AssetId, Tick>;

impl Sequence {
    /// Applies `edit`, or changes nothing and says why not.
    pub fn apply(&mut self, edit: Edit, media: &MediaLengths) -> Result<(), EditError> {
        let mut next = self.clone();
        next.apply_in_place(edit, media)?;
        *self = next;
        Ok(())
    }

    fn frame(&self) -> Tick {
        self.format.rate.frame_duration().max(Tick(1))
    }

    fn on_grid(&self, time: Tick) -> Tick {
        self.format.rate.snap_nearest(time)
    }

    fn adopt(&mut self, mut node: Node) -> Result<Node, EditError> {
        node.duration = self.on_grid(node.duration);
        if node.duration <= Tick::ZERO {
            return Err(EditError::BadNode);
        }
        if let Content::Media { source_in, .. } = &mut node.content {
            *source_in = (*source_in).max(Tick::ZERO);
        }
        node.id = self.take_id();
        for index in 0..node.attached.len() {
            node.attached[index].node.id = self.take_id();
            node.attached[index].node.attached.clear();
        }
        node.takes.retain(|take| !matches!(take.content, Content::Gap));
        Ok(node)
    }

    /// Makes the spine at least `until` long by lengthening a gap at its end or adding one.
    fn pad_to(&mut self, until: Tick) {
        let short = until - self.duration();
        if short <= Tick::ZERO {
            return;
        }
        match self.spine.last_mut() {
            Some(last) if last.is_gap() => last.duration += short,
            _ => {
                let mut gap = Node::gap(short);
                gap.id = self.take_id();
                self.spine.push(gap);
            }
        }
    }

    /// Cuts the spine so that a node starts at `at`, and returns that node's index (the spine's length when `at`
    /// is its end). `at` must be inside the spine or at its end.
    fn split_spine(&mut self, at: Tick) -> usize {
        let Some((index, into)) = self.spine_at(at) else { return self.spine.len() };
        if into == Tick::ZERO {
            return index;
        }
        let right_id = self.take_id();
        let left = &mut self.spine[index];
        let mut right = left.clone();
        right.id = right_id;
        right.duration = left.duration - into;
        left.duration = into;
        start_moves(&mut right, into);
        end_moves(left, -right.duration);
        let (stay, go): (Vec<Attached>, Vec<Attached>) = std::mem::take(&mut left.attached).into_iter().partition(|attached| attached.offset < into);
        left.attached = stay;
        right.attached = go.into_iter().map(|attached| Attached { offset: attached.offset - into, ..attached }).collect();
        let (keep, moved): (Vec<Marker>, Vec<Marker>) = std::mem::take(&mut left.markers).into_iter().partition(|marker| marker.offset < into);
        left.markers = keep;
        // Each half goes on moving as the whole did: the first keeps the keyframes it was moving towards.
        right.shift_keyframes(into);
        right.markers = moved.into_iter().map(|marker| Marker { offset: marker.offset - into, ..marker }).collect();
        self.spine.insert(index + 1, right);
        index + 1
    }

    fn attach_at(&mut self, at: Tick, lane: i32, node: Node) {
        self.pad_to(at + self.frame());
        if let Some((index, into)) = self.spine_at(at) {
            self.spine[index].attached.push(Attached { lane, offset: into, node });
        }
    }

    /// How much media a node has before what it plays and after it, in the media's own time.
    fn media_room(node: &Node, media: &MediaLengths) -> Option<(Tick, Tick)> {
        let Content::Media { asset, source_in } = &node.content else { return None };
        let length = media.get(asset).copied()?;
        Some((*source_in, (length - *source_in - node.source_of(node.duration)).max(Tick::ZERO)))
    }

    /// How much media a node could play before its start and after its end, in the media's own time: `None` where
    /// nothing limits it. A node playing backwards has the end of its media before its start.
    fn play_room(node: &Node, media: &MediaLengths) -> (Option<Tick>, Option<Tick>) {
        let Content::Media { source_in, .. } = &node.content else { return (None, None) };
        if node.held {
            // One frame lasts as long as it is asked to.
            return (None, None);
        }
        let (before, after) = (Some(*source_in), Self::media_room(node, media).map(|(_, tail)| tail));
        if node.backwards { (after, before) } else { (before, after) }
    }

    /// How long `node` takes to play `source` of its media, in whole frames.
    fn frames_of(&self, node: &Node, source: Tick) -> Tick {
        self.format.rate.snap(node.played_of(source))
    }

    fn apply_in_place(&mut self, edit: Edit, media: &MediaLengths) -> Result<(), EditError> {
        match edit {
            Edit::Append { node } => {
                let node = self.adopt(node)?;
                self.spine.push(node);
            }
            Edit::Insert { at, node } => {
                let at = self.on_grid(at);
                if at < Tick::ZERO {
                    return Err(EditError::BadTime);
                }
                let node = self.adopt(node)?;
                self.pad_to(at);
                let index = self.split_spine(at);
                self.spine.insert(index, node);
            }
            Edit::RemoveRange { from, until, close } => {
                let (from, until) = (self.on_grid(from).max(Tick::ZERO), self.on_grid(until).min(self.duration()));
                if from >= until {
                    return Err(EditError::NothingToDo);
                }
                let first = self.split_spine(from);
                let last = if until >= self.duration() { self.spine.len() } else { self.split_spine(until) };
                let removed: Vec<Node> = self.spine.drain(first..last).collect();
                if !close {
                    let mut gap = Node::gap(until - from);
                    gap.id = self.take_id();
                    let mut offset = Tick::ZERO;
                    for old in removed {
                        gap.attached.extend(old.attached.into_iter().map(|attached| Attached { offset: attached.offset + offset, ..attached }));
                        offset += old.duration;
                    }
                    self.spine.insert(first, gap);
                }
            }
            Edit::Slide { id, delta } => {
                let delta = self.on_grid(delta);
                let frame = self.frame();
                let Place::Spine { index } = self.place_of(id).ok_or(EditError::NoSuchNode(id))? else { return Err(EditError::WrongPlace) };
                if index == 0 || index + 1 >= self.spine.len() {
                    return Err(EditError::WrongPlace);
                }
                let (left, right) = (&self.spine[index - 1], &self.spine[index + 1]);
                // Neither neighbour gets shorter than a frame, or plays media it does not have.
                let mut low = frame - left.duration;
                let mut high = right.duration - frame;
                if let (_, Some(tail)) = Self::play_room(left, media) {
                    high = high.min(self.frames_of(left, tail));
                }
                if let (Some(head), _) = Self::play_room(right, media) {
                    low = low.max(-self.frames_of(right, head));
                }
                let delta = delta.clamp(low.min(Tick::ZERO), high.max(Tick::ZERO));
                if delta == Tick::ZERO {
                    return Err(EditError::NothingToDo);
                }
                self.spine[index - 1].duration += delta;
                end_moves(&mut self.spine[index - 1], delta);
                let right = &mut self.spine[index + 1];
                right.duration -= delta;
                right.shift_keyframes(delta);
                start_moves(right, delta);
                for attached in &mut right.attached {
                    attached.offset = (attached.offset - delta).max(Tick::ZERO);
                }
            }
            Edit::Freeze { at, duration } => {
                let (at, duration, frame) = (self.on_grid(at), self.on_grid(duration), self.frame());
                if duration < frame {
                    return Err(EditError::BadValue);
                }
                let Some((index, into)) = self.spine_at(at) else { return Err(EditError::WrongPlace) };
                let node = &self.spine[index];
                let Content::Media { asset, source_in } = &node.content else { return Err(EditError::NotMedia) };
                let shown = (*source_in + node.media_at(into, frame)).max(Tick::ZERO);
                let mut held = Node::new(format!("{} (held)", node.name), Content::Media { asset: *asset, source_in: shown }, duration);
                held.held = true;
                (held.enabled, held.opacity, held.role) = (node.enabled, node.opacity, node.role.clone());
                (held.placement, held.crop, held.colour) = (node.placement, node.crop, node.colour);
                let held = self.adopt(held)?;
                let index = self.split_spine(at);
                self.spine.insert(index, held);
            }
            Edit::Overwrite { at, node } => {
                let at = self.on_grid(at);
                if at < Tick::ZERO {
                    return Err(EditError::BadTime);
                }
                let mut node = self.adopt(node)?;
                self.pad_to(at);
                let first = self.split_spine(at);
                let end = at + node.duration;
                let last = if end >= self.duration() { self.spine.len() } else { self.split_spine(end) };
                let mut offset = Tick::ZERO;
                for old in self.spine.drain(first..last) {
                    node.attached.extend(old.attached.into_iter().map(|attached| Attached { offset: attached.offset + offset, ..attached }));
                    offset += old.duration;
                }
                self.spine.insert(first, node);
            }
            Edit::Fit { from, until, mut node } => {
                let (from, until) = (self.on_grid(from), self.on_grid(until));
                if from < Tick::ZERO || until <= from {
                    return Err(EditError::BadTime);
                }
                if !matches!(node.content, Content::Media { .. }) || node.held {
                    return Err(EditError::NotMedia);
                }
                // As much media as the node plays now, in the time there is.
                let speed = node.source_of(node.duration).0 as f64 / (until - from).0 as f64;
                if !speed.is_finite() || !SPEEDS.contains(&speed) {
                    return Err(EditError::BadValue);
                }
                node.speed = speed;
                node.duration = until - from;
                return self.apply_in_place(Edit::Overwrite { at: from, node }, media);
            }
            Edit::Attach { at, lane, node } => {
                let at = self.on_grid(at);
                if at < Tick::ZERO {
                    return Err(EditError::BadTime);
                }
                if lane == 0 {
                    return Err(EditError::BadNode);
                }
                let mut node = self.adopt(node)?;
                node.attached.clear();
                self.attach_at(at, lane, node);
            }
            Edit::Delete { id } => match self.place_of(id).ok_or(EditError::NoSuchNode(id))? {
                Place::Spine { index } => {
                    self.spine.remove(index);
                }
                Place::Attached { parent, index } => {
                    self.spine[parent].attached.remove(index);
                }
            },
            Edit::Lift { id } => match self.place_of(id).ok_or(EditError::NoSuchNode(id))? {
                Place::Spine { index } => {
                    let gap_id = self.take_id();
                    let old = &mut self.spine[index];
                    let mut gap = Node::gap(old.duration);
                    gap.id = gap_id;
                    gap.attached = std::mem::take(&mut old.attached);
                    self.spine[index] = gap;
                }
                Place::Attached { parent, index } => {
                    self.spine[parent].attached.remove(index);
                }
            },
            Edit::Cut { at, all } => {
                let at = self.on_grid(at);
                let mut changed = false;
                if all {
                    let mut start = Tick::ZERO;
                    let mut cuts = Vec::new();
                    for (parent, node) in self.spine.iter().enumerate() {
                        for (index, attached) in node.attached.iter().enumerate() {
                            let from = start + attached.offset;
                            if at > from && at < from + attached.node.duration {
                                cuts.push((parent, index, at - from));
                            }
                        }
                        start += node.duration;
                    }
                    for (parent, index, into) in cuts {
                        let right_id = self.take_id();
                        let left = &mut self.spine[parent].attached[index];
                        let mut right = left.clone();
                        right.node.id = right_id;
                        right.node.duration = left.node.duration - into;
                        right.offset = left.offset + into;
                        right.node.shift_keyframes(into);
                        start_moves(&mut right.node, into);
                        end_moves(&mut left.node, -right.node.duration);
                        left.node.duration = into;
                        self.spine[parent].attached.push(right);
                        changed = true;
                    }
                }
                if let Some((_, into)) = self.spine_at(at)
                    && into > Tick::ZERO
                {
                    self.split_spine(at);
                    changed = true;
                }
                if !changed {
                    return Err(EditError::NothingToDo);
                }
            }
            Edit::Trim { id, edge, delta } => {
                let delta = self.on_grid(delta);
                let frame = self.frame();
                let node = self.node(id).ok_or(EditError::NoSuchNode(id))?;
                let (head, tail) = Self::play_room(node, media);
                // How far the edge may go: not past the other edge less a frame, and not past the media.
                let delta = match edge {
                    Edge::Start => {
                        let earliest = head.map_or(Tick(i64::MIN / 4), |head| -self.frames_of(node, head));
                        delta.clamp(earliest.min(Tick::ZERO), node.duration - frame)
                    }
                    Edge::End => {
                        let latest = tail.map_or(Tick(i64::MAX / 4), |tail| self.frames_of(node, tail));
                        delta.clamp(frame - node.duration, latest)
                    }
                };
                if delta == Tick::ZERO {
                    return Err(EditError::NothingToDo);
                }
                let place = self.place_of(id).ok_or(EditError::NoSuchNode(id))?;
                match (place, edge) {
                    (Place::Spine { index }, Edge::Start) => {
                        let node = &mut self.spine[index];
                        node.duration -= delta;
                        start_moves(node, delta);
                        for attached in &mut node.attached {
                            attached.offset = (attached.offset - delta).max(Tick::ZERO);
                        }
                        node.shift_keyframes(delta);
                        for marker in &mut node.markers {
                            marker.offset -= delta;
                        }
                        node.markers.retain(|marker| marker.offset >= Tick::ZERO);
                    }
                    (Place::Spine { index }, Edge::End) => {
                        self.spine[index].duration += delta;
                        end_moves(&mut self.spine[index], delta);
                    }
                    (Place::Attached { parent, index }, Edge::Start) => {
                        // An attached node's start may not go before its parent's.
                        let attached = &mut self.spine[parent].attached[index];
                        let delta = delta.max(-attached.offset);
                        if delta == Tick::ZERO {
                            return Err(EditError::NothingToDo);
                        }
                        attached.offset += delta;
                        attached.node.duration -= delta;
                        attached.node.shift_keyframes(delta);
                        start_moves(&mut attached.node, delta);
                    }
                    (Place::Attached { parent, index }, Edge::End) => {
                        let node = &mut self.spine[parent].attached[index].node;
                        node.duration += delta;
                        end_moves(node, delta);
                    }
                }
            }
            Edit::Roll { id, delta } => {
                let delta = self.on_grid(delta);
                let frame = self.frame();
                let Place::Spine { index } = self.place_of(id).ok_or(EditError::NoSuchNode(id))? else { return Err(EditError::WrongPlace) };
                if index + 1 >= self.spine.len() {
                    return Err(EditError::NothingToDo);
                }
                let (left, right) = (&self.spine[index], &self.spine[index + 1]);
                let mut low = frame - left.duration;
                let mut high = right.duration - frame;
                if let (_, Some(tail)) = Self::play_room(left, media) {
                    high = high.min(self.frames_of(left, tail));
                }
                if let (Some(head), _) = Self::play_room(right, media) {
                    low = low.max(-self.frames_of(right, head));
                }
                if low > high {
                    return Err(EditError::NothingToDo);
                }
                let delta = delta.clamp(low, high);
                if delta == Tick::ZERO {
                    return Err(EditError::NothingToDo);
                }
                self.spine[index].duration += delta;
                end_moves(&mut self.spine[index], delta);
                let right = &mut self.spine[index + 1];
                right.duration -= delta;
                right.shift_keyframes(delta);
                start_moves(right, delta);
                for attached in &mut right.attached {
                    attached.offset = (attached.offset - delta).max(Tick::ZERO);
                }
            }
            Edit::Slip { id, delta } => {
                let delta = self.on_grid(delta);
                let node = self.node(id).ok_or(EditError::NoSuchNode(id))?;
                let Content::Media { source_in, .. } = &node.content else { return Err(EditError::NotMedia) };
                let mut high = Self::media_room(node, media).map_or(Tick(i64::MAX / 4), |(_, tail)| tail);
                if let (true, Content::Media { asset, .. }) = (node.held, &node.content) {
                    // Slipping a held frame holds another one: any but past the media's last.
                    high = media.get(asset).map_or(Tick(i64::MAX / 4), |length| (*length - *source_in - self.frame()).max(Tick::ZERO));
                }
                let delta = delta.clamp(-*source_in, high);
                if delta == Tick::ZERO {
                    return Err(EditError::NothingToDo);
                }
                if let Some(Content::Media { source_in, .. }) = self.node_mut(id).map(|node| &mut node.content) {
                    *source_in += delta;
                }
            }
            Edit::Reorder { id, to } => {
                let Place::Spine { index } = self.place_of(id).ok_or(EditError::NoSuchNode(id))? else { return Err(EditError::WrongPlace) };
                let to = to.min(self.spine.len().saturating_sub(1));
                if to == index {
                    return Err(EditError::NothingToDo);
                }
                let node = self.spine.remove(index);
                self.spine.insert(to, node);
            }
            Edit::MoveAttached { id, at, lane } => {
                let at = self.on_grid(at);
                if at < Tick::ZERO {
                    return Err(EditError::BadTime);
                }
                if lane == 0 {
                    return Err(EditError::BadNode);
                }
                let Place::Attached { parent, index } = self.place_of(id).ok_or(EditError::NoSuchNode(id))? else {
                    return Err(EditError::WrongPlace);
                };
                let attached = self.spine[parent].attached.remove(index);
                self.attach_at(at, lane, attached.node);
            }
            Edit::SetEnabled { id, enabled } => self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.enabled = enabled,
            Edit::SetGain { id, gain_db } => {
                if !gain_db.is_finite() || !(-96.0..=24.0).contains(&gain_db) {
                    return Err(EditError::BadValue);
                }
                self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.gain_db = gain_db;
            }
            Edit::SetCaptions { mut captions } => {
                if captions.len() > crate::model::Caption::MOST || !captions.iter().all(crate::model::Caption::is_valid) {
                    return Err(EditError::BadValue);
                }
                captions.sort_by_key(|caption| caption.start);
                if self.captions == captions {
                    return Err(EditError::NothingToDo);
                }
                self.captions = captions;
            }
            Edit::BurnCaptions { on } => {
                if self.burn_captions == on {
                    return Err(EditError::NothingToDo);
                }
                self.burn_captions = on;
            }
            Edit::SetEffects { id, effects } => {
                if effects.len() > crate::model::Effect::MOST || !effects.iter().all(crate::model::Effect::is_valid) {
                    return Err(EditError::BadValue);
                }
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if node.is_gap() {
                    return Err(EditError::BadNode);
                }
                if node.effects == effects {
                    return Err(EditError::NothingToDo);
                }
                node.effects = effects;
            }
            Edit::SetTone { id, tone } => {
                if !tone.is_valid() {
                    return Err(EditError::BadValue);
                }
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if !matches!(node.content, Content::Media { .. }) {
                    return Err(EditError::NotMedia);
                }
                if node.tone == tone {
                    return Err(EditError::NothingToDo);
                }
                node.tone = tone;
            }
            Edit::SetOpacity { id, opacity } => {
                if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
                    return Err(EditError::BadValue);
                }
                self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.opacity = opacity;
            }
            Edit::SetPlacement { id, placement } => {
                if !placement.is_valid() {
                    return Err(EditError::BadValue);
                }
                self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.placement = Placement { rotation: placement.rotation % 360.0, ..placement };
            }
            Edit::SetColour { id, colour } => {
                if !colour.is_valid() {
                    return Err(EditError::BadValue);
                }
                self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.colour = colour;
            }
            Edit::SetCrop { id, crop } => {
                if !crop.is_valid() {
                    return Err(EditError::BadValue);
                }
                self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.crop = crop;
            }
            Edit::SetFades { id, fade_in, fade_out } => {
                let (fade_in, fade_out) = (self.on_grid(fade_in), self.on_grid(fade_out));
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if fade_in < Tick::ZERO || fade_out < Tick::ZERO || fade_in + fade_out > node.duration {
                    return Err(EditError::BadValue);
                }
                (node.fade_in, node.fade_out) = (fade_in, fade_out);
            }
            Edit::SetDissolve { id, duration } => {
                let half = self.on_grid(Tick(duration.0 / 2));
                let index = self.spine.iter().position(|node| node.id == id).ok_or(if self.node(id).is_some() {
                    EditError::WrongPlace
                } else {
                    EditError::NoSuchNode(id)
                })?;
                let Some(before) = index.checked_sub(1).and_then(|before| self.spine.get(before)) else { return Err(EditError::WrongPlace) };
                let node = &self.spine[index];
                if duration < Tick::ZERO || half > node.duration || half > before.duration {
                    return Err(EditError::BadValue);
                }
                // The node going out plays on past the cut, and the one coming in starts before it.
                if Self::play_room(before, media).1.is_some_and(|tail| tail < before.source_of(half))
                    || Self::play_room(node, media).0.is_some_and(|head| head < node.source_of(half))
                {
                    return Err(EditError::NoSpare);
                }
                self.spine[index].dissolve = half + half;
            }
            Edit::SetSpeed { id, speed } => {
                if !speed.is_finite() || !SPEEDS.contains(&speed) {
                    return Err(EditError::BadValue);
                }
                let frame = self.frame();
                let node = self.node(id).ok_or(EditError::NoSuchNode(id))?;
                if !matches!(node.content, Content::Media { .. }) || node.held {
                    return Err(EditError::NotMedia);
                }
                if node.speed == speed {
                    return Err(EditError::NothingToDo);
                }
                // The node plays the same media as before, in more time or in less.
                let source = node.source_of(node.duration);
                let duration = self.on_grid(Tick((source.0 as f64 / speed).round() as i64)).max(frame);
                let rate = self.format.rate;
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                // The picture makes the same moves, in the node's new length.
                let stretch = duration.0 as f64 / node.duration.0.max(1) as f64;
                for keyframe in &mut node.keyframes {
                    keyframe.offset = rate.snap_nearest(Tick((keyframe.offset.0 as f64 * stretch).round() as i64));
                }
                node.keyframes.dedup_by_key(|keyframe| keyframe.offset);
                for level in &mut node.levels {
                    level.offset = rate.snap_nearest(Tick((level.offset.0 as f64 * stretch).round() as i64));
                }
                node.levels.dedup_by_key(|level| level.offset);
                node.speed = speed;
                node.duration = duration;
                node.fade_in = node.fade_in.min(duration);
                node.fade_out = node.fade_out.min(duration - node.fade_in);
                node.markers.retain(|marker| marker.offset < duration);
                // A dissolve longer than the node it is on, or than the node before it, cannot stay.
                for index in 1..self.spine.len() {
                    let half = Tick(self.spine[index].dissolve.0 / 2);
                    if half > self.spine[index].duration || half > self.spine[index - 1].duration {
                        self.spine[index].dissolve = Tick::ZERO;
                    }
                }
            }
            Edit::SetRole { id, role } => self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.role = role,
            Edit::Rename { id, name } => self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.name = name,
            Edit::SetTitle { id, text } => match &mut self.node_mut(id).ok_or(EditError::NoSuchNode(id))?.content {
                Content::Title { text: old } => *old = text,
                _ => return Err(EditError::WrongPlace),
            },
            Edit::SetTitleStyle { id, style } => {
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if !matches!(node.content, Content::Title { .. }) {
                    return Err(EditError::WrongPlace);
                }
                if !style.is_valid() {
                    return Err(EditError::BadValue);
                }
                node.style = style;
            }
            Edit::SetTransition { id, transition } => {
                let index = self.spine.iter().position(|node| node.id == id).ok_or(if self.node(id).is_some() {
                    EditError::WrongPlace
                } else {
                    EditError::NoSuchNode(id)
                })?;
                if index == 0 {
                    return Err(EditError::WrongPlace);
                }
                if self.spine[index].transition == transition {
                    return Err(EditError::NothingToDo);
                }
                self.spine[index].transition = transition;
            }
            Edit::SetKeyframe { id, keyframe } => {
                let keyframe = Keyframe { offset: self.on_grid(keyframe.offset), ..keyframe };
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if keyframe.offset < Tick::ZERO || keyframe.offset >= node.duration {
                    return Err(EditError::BadTime);
                }
                if !keyframe.is_valid() {
                    return Err(EditError::BadValue);
                }
                if node.keyframes.contains(&keyframe) {
                    return Err(EditError::NothingToDo);
                }
                node.keyframes.retain(|other| other.offset != keyframe.offset);
                node.keyframes.push(keyframe);
                node.keyframes.sort_by_key(|keyframe| keyframe.offset);
            }
            Edit::AddTake { id, mut take } => {
                if let Content::Media { source_in, .. } = &mut take.content {
                    *source_in = (*source_in).max(Tick::ZERO);
                }
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                // A gap shows nothing, so it is no take of anything, and nothing is a take of it.
                if matches!(node.content, Content::Gap) || matches!(take.content, Content::Gap) {
                    return Err(EditError::BadNode);
                }
                node.takes.push(take);
            }
            Edit::ChooseTake { id, take } => {
                let rate = self.format.rate;
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                let Some(chosen) = node.takes.get(take).cloned() else { return Err(EditError::NothingToDo) };
                let mut duration = node.duration;
                if let Content::Media { asset, source_in } = &chosen.content
                    && let Some(length) = media.get(asset)
                {
                    duration = duration.min(rate.snap(node.played_of((*length - *source_in).max(Tick::ZERO))));
                }
                if duration <= Tick::ZERO {
                    return Err(EditError::NoSpare);
                }
                node.duration = duration;
                let shown =
                    Take { name: std::mem::replace(&mut node.name, chosen.name), content: std::mem::replace(&mut node.content, chosen.content) };
                node.takes[take] = shown;
            }
            Edit::RemoveTake { id, take } => {
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if take >= node.takes.len() {
                    return Err(EditError::NothingToDo);
                }
                node.takes.remove(take);
            }
            Edit::SetLevel { id, level } => {
                let level = Level { offset: self.on_grid(level.offset), ..level };
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if level.offset < Tick::ZERO || level.offset >= node.duration {
                    return Err(EditError::BadTime);
                }
                if !level.is_valid() {
                    return Err(EditError::BadValue);
                }
                if node.levels.contains(&level) {
                    return Err(EditError::NothingToDo);
                }
                node.levels.retain(|other| other.offset != level.offset);
                node.levels.push(level);
                node.levels.sort_by_key(|level| level.offset);
            }
            Edit::RemoveLevel { id, offset } => {
                let offset = self.on_grid(offset);
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                let before = node.levels.len();
                node.levels.retain(|level| level.offset != offset);
                if node.levels.len() == before {
                    return Err(EditError::NothingToDo);
                }
            }
            Edit::SetAngle { id, angle, sound } => {
                // How many angles the media has is the event's to say: what draws the node says if there is no such one.
                if angle > 63 || sound.is_some_and(|sound| sound > 63) {
                    return Err(EditError::BadValue);
                }
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if !matches!(node.content, Content::Media { .. }) {
                    return Err(EditError::NotMedia);
                }
                if (node.angle, node.sound_angle) == (angle, sound) {
                    return Err(EditError::NothingToDo);
                }
                (node.angle, node.sound_angle) = (angle, sound);
            }
            Edit::SetBackwards { id, backwards } => {
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if !matches!(node.content, Content::Media { .. }) {
                    return Err(EditError::NotMedia);
                }
                if node.backwards == backwards {
                    return Err(EditError::NothingToDo);
                }
                node.backwards = backwards;
            }
            Edit::SetSmooth { id, smooth } => {
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if node.smooth == smooth {
                    return Err(EditError::NothingToDo);
                }
                node.smooth = smooth;
            }
            Edit::RemoveKeyframe { id, offset } => {
                let offset = self.on_grid(offset);
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                let before = node.keyframes.len();
                node.keyframes.retain(|keyframe| keyframe.offset != offset);
                if node.keyframes.len() == before {
                    return Err(EditError::NothingToDo);
                }
            }
            Edit::RemoveMarker { id, offset } => {
                let offset = self.on_grid(offset);
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                let before = node.markers.len();
                node.markers.retain(|marker| marker.offset != offset);
                if node.markers.len() == before {
                    return Err(EditError::NothingToDo);
                }
            }
            Edit::AddMarker { id, offset, name } => {
                let offset = self.on_grid(offset);
                let node = self.node_mut(id).ok_or(EditError::NoSuchNode(id))?;
                if offset < Tick::ZERO || offset >= node.duration {
                    return Err(EditError::BadTime);
                }
                // A marker already at that moment takes the name: there is one marker to a moment.
                let marker = Marker { offset, name };
                if node.markers.contains(&marker) {
                    return Err(EditError::NothingToDo);
                }
                node.markers.retain(|other| other.offset != offset);
                node.markers.push(marker);
                node.markers.sort_by_key(|marker| marker.offset);
            }
        }
        // A gap at the end of the spine holds nothing up unless something is attached to it.
        while self.spine.last().is_some_and(|last| last.is_gap() && last.attached.is_empty()) {
            self.spine.pop();
        }
        Ok(())
    }
}

/// The start of `node` moves `delta` later. Playing forwards, it then starts that much further into its media;
/// playing backwards it starts on the end of what it plays, which follows its length.
fn start_moves(node: &mut Node, delta: Tick) {
    let played = node.source_of(delta);
    if let (false, Content::Media { source_in, .. }) = (node.backwards || node.held, &mut node.content) {
        *source_in = (*source_in + played).max(Tick::ZERO);
    }
}

/// The end of `node` moves `delta` later. Playing backwards, it ends on the earliest media it plays, which is then
/// that much earlier.
fn end_moves(node: &mut Node, delta: Tick) {
    let played = node.source_of(delta);
    if let (true, Content::Media { source_in, .. }) = (node.backwards && !node.held, &mut node.content) {
        *source_in = (*source_in - played).max(Tick::ZERO);
    }
}
