//! CutCraft's document and the edits that change it. No GUI, no file access.

pub mod captions;
pub mod edit;
pub mod history;
pub mod interchange;
pub mod looks;
pub mod model;

pub use craft_time::{FrameRate, Tick};
pub use edit::{Edge, Edit, EditError, MediaLengths};
pub use history::Document;
pub use model::{
    Align, Angle, Asset, AssetId, Attached, AudioInfo, Caption, Colour, ColourLook, Content, Crop, Effect, Event, Format, Keyframe, LIBRARY_VERSION,
    Level, Library, LibraryError, Marker, Node, NodeId, Place, Placed, Placement, Rating, SPEEDS, Sequence, SequenceRef, Span, Take, TitleStyle,
    Tone, Transition, VideoInfo,
};
