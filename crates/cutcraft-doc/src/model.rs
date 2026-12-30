//! The document: a library of events, each holding media and sequences.
//!
//! A [`Sequence`] has no tracks. Its `spine` is a row of [`Node`]s that touch end to end, so a node's
//! position is the sum of the durations before it and every edit to the spine ripples by
//! construction. A hole is a node too ([`Content::Gap`]). Anything that plays above or below the
//! spine is [`Attached`] to a spine node at an offset from that node's start, in a lane: positive
//! lanes are above the spine, negative lanes below it. An attached node moves with its parent.

use craft_time::{FrameRate, Tick};
use serde::{Deserialize, Serialize};

/// A piece of media in an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetId(pub u64);

/// A node of a sequence, on the spine or attached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub rate: FrameRate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u32,
}

/// How the editor marked a piece of media while sorting it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rating {
    #[default]
    Unrated,
    Favorite,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: AssetId,
    pub name: String,
    /// The file, or `None` for media the document only names.
    pub path: Option<String>,
    pub duration: Tick,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub rating: Rating,
}

/// The picture and sound a sequence is made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub rate: FrameRate,
    pub sample_rate: u32,
}

impl Default for Format {
    fn default() -> Self {
        Format { width: 1920, height: 1080, rate: FrameRate::FPS_24, sample_rate: 48_000 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum Content {
    /// A range of an asset, starting at `source_in` in the asset's own time.
    Media { asset: AssetId, source_in: Tick },
    /// Nothing: black and silence.
    Gap,
    /// Text over the picture.
    Title { text: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    /// From the node's start.
    pub offset: Tick,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub content: Content,
    pub duration: Tick,
    pub enabled: bool,
    pub gain_db: f64,
    /// 0 to 1.
    pub opacity: f64,
    /// What the node is in the mix ("dialogue", "music", "titles"): a free label to sort and export by.
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Nodes that play with this one. Only spine nodes have any.
    #[serde(default)]
    pub attached: Vec<Attached>,
}

impl Node {
    /// A node with the usual settings. Its id is 0 until the sequence takes it.
    pub fn new(name: impl Into<String>, content: Content, duration: Tick) -> Node {
        Node {
            id: NodeId(0),
            name: name.into(),
            content,
            duration,
            enabled: true,
            gain_db: 0.0,
            opacity: 1.0,
            role: String::new(),
            markers: Vec::new(),
            attached: Vec::new(),
        }
    }

    pub fn gap(duration: Tick) -> Node {
        Node::new("Gap", Content::Gap, duration)
    }

    pub fn is_gap(&self) -> bool {
        matches!(self.content, Content::Gap)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attached {
    /// Above the spine when positive, below when negative. Never 0.
    pub lane: i32,
    /// From the parent's start. Not negative.
    pub offset: Tick,
    pub node: Node,
}

/// Where a node is in a sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Spine { index: usize },
    Attached { parent: usize, index: usize },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sequence {
    pub name: String,
    pub format: Format,
    pub spine: Vec<Node>,
    #[serde(default)]
    pub(crate) next_node: u64,
}

impl Sequence {
    pub fn new(name: impl Into<String>, format: Format) -> Sequence {
        Sequence { name: name.into(), format, spine: Vec::new(), next_node: 1 }
    }

    /// The end of the spine. Attached nodes may play past it; see [`Sequence::extent`].
    pub fn duration(&self) -> Tick {
        self.spine.iter().fold(Tick::ZERO, |sum, node| sum + node.duration)
    }

    /// The end of the last thing that plays, on the spine or attached.
    pub fn extent(&self) -> Tick {
        let mut end = self.duration();
        let mut start = Tick::ZERO;
        for node in &self.spine {
            for attached in &node.attached {
                end = end.max(start + attached.offset + attached.node.duration);
            }
            start += node.duration;
        }
        end
    }

    /// Where spine node `index` starts.
    pub fn start_of(&self, index: usize) -> Tick {
        self.spine.iter().take(index).fold(Tick::ZERO, |sum, node| sum + node.duration)
    }

    /// The spine node playing at `time` and how far into it `time` is. `None` at and past the end.
    pub fn spine_at(&self, time: Tick) -> Option<(usize, Tick)> {
        if time < Tick::ZERO {
            return None;
        }
        let mut start = Tick::ZERO;
        for (index, node) in self.spine.iter().enumerate() {
            if time < start + node.duration {
                return Some((index, time - start));
            }
            start += node.duration;
        }
        None
    }

    pub fn place_of(&self, id: NodeId) -> Option<Place> {
        for (index, node) in self.spine.iter().enumerate() {
            if node.id == id {
                return Some(Place::Spine { index });
            }
            if let Some(at) = node.attached.iter().position(|attached| attached.node.id == id) {
                return Some(Place::Attached { parent: index, index: at });
            }
        }
        None
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        match self.place_of(id)? {
            Place::Spine { index } => self.spine.get(index),
            Place::Attached { parent, index } => self.spine.get(parent)?.attached.get(index).map(|attached| &attached.node),
        }
    }

    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        match self.place_of(id)? {
            Place::Spine { index } => self.spine.get_mut(index),
            Place::Attached { parent, index } => self.spine.get_mut(parent)?.attached.get_mut(index).map(|attached| &mut attached.node),
        }
    }

    /// Where the node starts in the sequence.
    pub fn start_of_node(&self, id: NodeId) -> Option<Tick> {
        match self.place_of(id)? {
            Place::Spine { index } => Some(self.start_of(index)),
            Place::Attached { parent, index } => Some(self.start_of(parent) + self.spine.get(parent)?.attached.get(index)?.offset),
        }
    }

    /// Every node with its start and lane (0 for the spine), in spine order.
    pub fn placed(&self) -> Vec<Placed<'_>> {
        let mut out = Vec::new();
        let mut start = Tick::ZERO;
        for node in &self.spine {
            out.push(Placed { start, lane: 0, node });
            for attached in &node.attached {
                out.push(Placed { start: start + attached.offset, lane: attached.lane, node: &attached.node });
            }
            start += node.duration;
        }
        out
    }

    pub(crate) fn take_id(&mut self) -> NodeId {
        self.next_node = self.next_node.max(1);
        let id = NodeId(self.next_node);
        self.next_node += 1;
        id
    }
}

/// A node with where it plays.
#[derive(Clone, Copy, Debug)]
pub struct Placed<'a> {
    pub start: Tick,
    pub lane: i32,
    pub node: &'a Node,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub name: String,
    pub assets: Vec<Asset>,
    pub sequences: Vec<Sequence>,
}

impl Event {
    pub fn new(name: impl Into<String>) -> Event {
        Event { name: name.into(), assets: Vec::new(), sequences: Vec::new() }
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.id == id)
    }
}

/// The version [`Library`] writes. A file with a later one is refused.
pub const LIBRARY_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub version: u32,
    pub name: String,
    pub events: Vec<Event>,
    #[serde(default)]
    pub(crate) next_asset: u64,
}

impl Library {
    pub fn new(name: impl Into<String>) -> Library {
        Library { version: LIBRARY_VERSION, name: name.into(), events: Vec::new(), next_asset: 1 }
    }

    pub fn take_asset_id(&mut self) -> AssetId {
        self.next_asset = self.next_asset.max(1);
        let id = AssetId(self.next_asset);
        self.next_asset += 1;
        id
    }

    pub fn sequence(&self, at: SequenceRef) -> Option<&Sequence> {
        self.events.get(at.event)?.sequences.get(at.sequence)
    }

    /// The library as the text of a `.cutcraft` file.
    pub fn to_json(&self) -> Result<String, LibraryError> {
        serde_json::to_string_pretty(self).map_err(|error| LibraryError::Malformed(error.to_string()))
    }

    pub fn from_json(text: &str) -> Result<Library, LibraryError> {
        let library: Library = serde_json::from_str(text).map_err(|error| LibraryError::Malformed(error.to_string()))?;
        if library.version > LIBRARY_VERSION {
            return Err(LibraryError::Newer(library.version));
        }
        Ok(library)
    }
}

/// A sequence by its event's index and its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceRef {
    pub event: usize,
    pub sequence: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryError {
    Malformed(String),
    /// The file was written by a later CutCraft, with this version.
    Newer(u32),
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LibraryError::Malformed(why) => write!(f, "not a CutCraft library: {why}"),
            LibraryError::Newer(version) => write!(f, "this library was written by a later CutCraft (format {version})"),
        }
    }
}

impl std::error::Error for LibraryError {}
