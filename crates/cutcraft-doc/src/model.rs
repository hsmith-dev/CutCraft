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
    /// The media this media is a group of: several cameras' or recorders' media of one moment, lined up. A node
    /// on it shows one of them and can be switched to another. Such media has no file of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<Angle>,
    /// The sequence of the same event, by its place among them, that this media is: a sequence used inside
    /// another. Such media has no file, and is as long as the sequence is.
    #[serde(default)]
    pub sequence: Option<usize>,
    /// A smaller movie of the same media, in the same time, that a preview can show in place of the file to play
    /// more easily. Never what is written to a movie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
}

/// One of the pieces of media grouped as angles of one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Angle {
    pub asset: AssetId,
    /// How far into this media the group starts: what lines it up with the others.
    pub offset: Tick,
}

impl Asset {
    /// The keywords in text someone typed: what is between its commas, without the space around each, each once.
    /// The longest and the latest of too many are left out.
    pub fn keywords_of(text: &str) -> Vec<String> {
        let mut keywords: Vec<String> = Vec::new();
        for word in text.split(',').map(str::trim) {
            let known = keywords.iter().any(|have| have.to_lowercase() == word.to_lowercase());
            if !word.is_empty() && word.chars().count() <= 64 && !known && keywords.len() < 32 {
                keywords.push(word.to_string());
            }
        }
        keywords
    }

    /// Whether a search finds this media: each of its words is in the media's name or in one of its keywords,
    /// in capitals or not. An empty search finds everything.
    pub fn found_by(&self, search: &str) -> bool {
        let name = self.name.to_lowercase();
        search
            .split_whitespace()
            .map(str::to_lowercase)
            .all(|word| name.contains(&word) || self.keywords.iter().any(|have| have.to_lowercase().contains(&word)))
    }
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

/// Which side the lines of a title are set against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    Left,
    #[default]
    Centre,
    Right,
}

/// How a title's letters look.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleStyle {
    /// Red, green and blue of the letters.
    pub colour: [u8; 3],
    pub align: Align,
    /// How solid the dark plate behind the letters is, 0 for none to 1.
    pub backing: f64,
    /// How thick the dark line around the letters is, 0 for none to 1, which is a tenth of a line's height.
    #[serde(default)]
    pub outline: f64,
    /// How dark the soft shadow below and to the right of the letters is, 0 for none to 1.
    #[serde(default)]
    pub shadow: f64,
}

impl Default for TitleStyle {
    fn default() -> TitleStyle {
        TitleStyle { colour: [255; 3], align: Align::Centre, backing: 0.0, outline: 0.0, shadow: 0.0 }
    }
}

impl TitleStyle {
    pub fn is_valid(&self) -> bool {
        [self.backing, self.outline, self.shadow].iter().all(|value| (0.0..=1.0).contains(value))
    }
}

/// How a node on the spine comes in over the node before it, for as long as its `dissolve`. The sound of the two
/// always crosses evenly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transition {
    /// The picture comes up evenly over the one before.
    #[default]
    Dissolve,
    /// The picture is uncovered from its left edge to its right.
    Wipe,
    /// The picture slides in from the right, over the one before.
    Slide,
    /// The one before goes down to black, then this one comes up from it.
    Dip,
    /// The picture is uncovered from its right edge to its left.
    WipeFromRight,
    /// The picture is uncovered from its top edge down.
    WipeFromTop,
    /// The picture is uncovered from its bottom edge up.
    WipeFromBottom,
    /// The picture slides in from the left.
    SlideFromLeft,
    /// The picture slides in from above.
    SlideFromTop,
    /// The picture slides in from below.
    SlideFromBottom,
}

impl Transition {
    pub const ALL: [Transition; 10] = [
        Transition::Dissolve,
        Transition::Dip,
        Transition::Wipe,
        Transition::WipeFromRight,
        Transition::WipeFromTop,
        Transition::WipeFromBottom,
        Transition::SlideFromLeft,
        Transition::Slide,
        Transition::SlideFromTop,
        Transition::SlideFromBottom,
    ];

    /// What the transition is called where one is chosen.
    pub fn name(self) -> &'static str {
        match self {
            Transition::Dissolve => "Dissolve",
            Transition::Dip => "Dip to black",
            Transition::Wipe => "Wipe from the left",
            Transition::WipeFromRight => "Wipe from the right",
            Transition::WipeFromTop => "Wipe from the top",
            Transition::WipeFromBottom => "Wipe from the bottom",
            Transition::SlideFromLeft => "Slide from the left",
            Transition::Slide => "Slide from the right",
            Transition::SlideFromTop => "Slide from the top",
            Transition::SlideFromBottom => "Slide from the bottom",
        }
    }
}

/// Where a node's picture is, and how much of what is under it shows, at one moment of the node. Between two
/// keyframes the picture moves evenly from one to the other; before the first and after the last it stays.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyframe {
    /// From the node's start.
    pub offset: Tick,
    pub placement: Placement,
    /// 0 to 1.
    pub opacity: f64,
}

impl Keyframe {
    pub fn is_valid(&self) -> bool {
        self.offset >= Tick::ZERO && self.placement.is_valid() && self.opacity.is_finite() && (0.0..=1.0).contains(&self.opacity)
    }
}

/// Something else a node could show in the same place: another try at the same shot, or another title. The node
/// shows one at a time, and the rest wait here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Take {
    pub name: String,
    pub content: Content,
}

/// Something done to a node's picture before it is placed in the frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum Effect {
    /// Softened, as if out of focus: `amount` from 0, which does nothing, to 1.
    Blur { amount: f64 },
    /// Left and right changed over.
    Mirror,
    /// Top and bottom changed over.
    Flip,
    /// Light made dark and dark light, each colour to its opposite.
    Invert,
    /// Darker towards the corners: `amount` from 0, which does nothing, to 1, which makes the corners black.
    Vignette { amount: f64 },
    /// What is of one colour is taken away, so that what is under the node shows there: for something filmed in
    /// front of a green or blue wall. `reach` is how far from `colour` a colour may be and still go, from 0 to 1;
    /// over `soft` more than that, also 0 to 1, less and less of it goes. How light a colour is does not count.
    Key { colour: [u8; 3], reach: f64, soft: f64 },
    /// Only what is inside a shape stays, or with `outside`, only what is outside it. The shape is an oval or, with
    /// `square`, a rectangle; `x` and `y` are how far its middle is right of and below the picture's, and `width`
    /// and `height` its size, all in picture widths and heights. Over `feather` of its size, from 0 to 1, its edge
    /// goes softly.
    Mask { square: bool, x: f64, y: f64, width: f64, height: f64, feather: f64, outside: bool },
}

impl Effect {
    /// The most effects a node may have.
    pub const MOST: usize = 8;

    /// What the effect is called where one is chosen.
    pub fn name(&self) -> &'static str {
        match self {
            Effect::Blur { .. } => "Blur",
            Effect::Mirror => "Mirror",
            Effect::Flip => "Flip",
            Effect::Invert => "Invert",
            Effect::Vignette { .. } => "Vignette",
            Effect::Key { .. } => "Colour key",
            Effect::Mask { .. } => "Mask",
        }
    }

    /// Whether an edit may set this: its amount, if it has one, from 0 to 1.
    pub fn is_valid(&self) -> bool {
        match self {
            Effect::Blur { amount } | Effect::Vignette { amount } => (0.0..=1.0).contains(amount),
            Effect::Key { reach, soft, .. } => (0.0..=1.0).contains(reach) && (0.0..=1.0).contains(soft),
            Effect::Mask { x, y, width, height, feather, .. } => {
                [x, y].iter().all(|value| (-1.0..=1.0).contains(*value))
                    && [width, height].iter().all(|value| (0.01..=2.0).contains(*value))
                    && (0.0..=1.0).contains(feather)
            }
            Effect::Mirror | Effect::Flip | Effect::Invert => true,
        }
    }
}

/// How a node's sound is shaped: where it sits between left and right, and what is cut from its low and high ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tone {
    /// −1 is all to the left, 1 all to the right, 0 as the media has it.
    #[serde(default)]
    pub pan: f64,
    /// Sound below this many hertz is cut away. 0 cuts nothing.
    #[serde(default)]
    pub low_cut: f64,
    /// Sound above this many hertz is cut away. 0 cuts nothing.
    #[serde(default)]
    pub high_cut: f64,
    /// How much more or less there is of the low sound, in decibels.
    #[serde(default)]
    pub bass_db: f64,
    /// How much more or less there is of the sound in the middle, where voices are clearest, in decibels.
    #[serde(default)]
    pub mid_db: f64,
    /// How much more or less there is of the high sound, in decibels.
    #[serde(default)]
    pub treble_db: f64,
    /// How far the loud parts are pulled down towards the quiet ones, 0 for not at all to 1.
    #[serde(default)]
    pub even: f64,
}

impl Tone {
    /// The lowest and the highest a low cut may be set, in hertz.
    pub const LOW_CUTS: std::ops::RangeInclusive<f64> = 20.0..=2000.0;
    /// The lowest and the highest a high cut may be set, in hertz.
    pub const HIGH_CUTS: std::ops::RangeInclusive<f64> = 500.0..=20_000.0;

    /// The least and the most a band may be changed, in decibels.
    pub const BANDS: std::ops::RangeInclusive<f64> = -18.0..=18.0;
    /// Where the low band ends, where the middle band is, and where the high band starts, in hertz.
    pub const BAND_HERTZ: [f64; 3] = [250.0, 1200.0, 5000.0];

    /// Whether an edit may set this: each cut off or in its range, and the low cut below the high one.
    pub fn is_valid(&self) -> bool {
        let low = self.low_cut == 0.0 || Tone::LOW_CUTS.contains(&self.low_cut);
        let high = self.high_cut == 0.0 || Tone::HIGH_CUTS.contains(&self.high_cut);
        let apart = self.low_cut == 0.0 || self.high_cut == 0.0 || self.low_cut < self.high_cut;
        let bands = [self.bass_db, self.mid_db, self.treble_db].iter().all(|band| Tone::BANDS.contains(band));
        (-1.0..=1.0).contains(&self.pan) && low && high && apart && bands && (0.0..=1.0).contains(&self.even)
    }
}

/// How loud a node is at one moment of it. Between two the level moves evenly, in decibels; before the first and
/// after the last it stays.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Level {
    /// From the node's start.
    pub offset: Tick,
    pub gain_db: f64,
}

impl Level {
    pub fn is_valid(&self) -> bool {
        self.offset >= Tick::ZERO && self.gain_db.is_finite() && (-96.0..=24.0).contains(&self.gain_db)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    /// From the node's start.
    pub offset: Tick,
    pub name: String,
}

/// Where a node's picture sits in the frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    /// How far the picture's centre is right of the frame's, in frame widths.
    pub x: f64,
    /// How far the picture's centre is below the frame's, in frame heights.
    pub y: f64,
    /// 1 is the largest size that fits inside the frame.
    pub scale: f64,
    /// Degrees clockwise.
    pub rotation: f64,
}

impl Placement {
    /// Whether every part is a number in the range an edit takes.
    pub fn is_valid(&self) -> bool {
        [self.x, self.y, self.scale, self.rotation].iter().all(|value| value.is_finite())
            && self.x.abs() <= 10.0
            && self.y.abs() <= 10.0
            && (0.01..=100.0).contains(&self.scale)
    }
}

impl Crop {
    /// Whether each side is a part of the picture and some of the picture is left.
    pub fn is_valid(&self) -> bool {
        [self.left, self.top, self.right, self.bottom].iter().all(|side| side.is_finite() && (0.0..1.0).contains(side))
            && self.left + self.right < 1.0
            && self.top + self.bottom < 1.0
    }
}

impl Default for Placement {
    fn default() -> Placement {
        Placement { x: 0.0, y: 0.0, scale: 1.0, rotation: 0.0 }
    }
}

/// How much of a node's picture is cut away at each side, as a part of its width or height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// How a node's picture is made lighter, stronger or warmer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Colour {
    /// How much more light, in stops: each stop doubles it.
    pub exposure: f64,
    /// How far tones are pushed from middle grey: 1 leaves them, 0 makes the picture grey.
    pub contrast: f64,
    /// How strong the colours are: 1 leaves them, 0 leaves only light and dark.
    pub saturation: f64,
    /// Towards orange above 0 and towards blue below, from -1 to 1.
    pub warmth: f64,
    /// What is added to the red, green and blue of the whole picture, which shows most in its shadows: the offset
    /// of an ASC colour decision list. 0 adds nothing.
    #[serde(default)]
    pub shadows: [f64; 3],
    /// How the middle tones of red, green and blue are bent, 1 leaving them: above 1 lightens them. The power of
    /// a colour decision list is one over this.
    #[serde(default = "ones")]
    pub midtones: [f64; 3],
    /// What the red, green and blue are multiplied by, which shows most in the highlights: the slope of a colour
    /// decision list. 1 leaves them.
    #[serde(default = "ones")]
    pub highlights: [f64; 3],
    /// The tone curve: how light what is black, a quarter, a half and three quarters light, and white becomes,
    /// each from 0 to 1 and none darker than the one before. The tones between follow a smooth line through them.
    #[serde(default = "straight")]
    pub curve: [f64; 5],
    /// The event's colour look the picture is put through after all of the above, by its number.
    #[serde(default)]
    pub look: Option<u32>,
    /// How much of the look shows, from 0, which leaves the picture as it was, to 1.
    #[serde(default = "one")]
    pub look_strength: f64,
}

fn ones() -> [f64; 3] {
    [1.0; 3]
}

fn one() -> f64 {
    1.0
}

fn straight() -> [f64; 5] {
    Colour::STRAIGHT
}

/// A colour look: a table that says what each colour becomes, as a `.cube` file holds one. It has `size` steps
/// of red, of green and of blue, and three numbers from 0 to 1 for each of their `size`³ meetings, red changing
/// fastest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColourLook {
    pub id: u32,
    pub name: String,
    pub size: u32,
    pub data: Vec<f32>,
}

impl ColourLook {
    /// The most steps a look kept in an event has along each colour. A larger table is sampled down to it.
    pub const MOST_STEPS: u32 = 33;

    pub fn is_valid(&self) -> bool {
        let entries = (self.size as usize).pow(3) * 3;
        (2..=ColourLook::MOST_STEPS).contains(&self.size) && self.data.len() == entries && self.data.iter().all(|value| (0.0..=1.0).contains(value))
    }

    /// What the colour `rgb`, each part from 0 to 1, becomes: from the eight nearest entries of the table.
    pub fn sample(&self, rgb: [f64; 3]) -> [f64; 3] {
        let size = self.size as usize;
        if size < 2 || self.data.len() < size * size * size * 3 {
            return rgb;
        }
        let place = rgb.map(|value| value.clamp(0.0, 1.0) * (size - 1) as f64);
        let low = place.map(|value| (value.floor() as usize).min(size - 2));
        let part = [place[0] - low[0] as f64, place[1] - low[1] as f64, place[2] - low[2] as f64];
        let mut out = [0.0; 3];
        for corner in 0..8usize {
            let (r, g, b) = (corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
            let weight =
                [(r, part[0]), (g, part[1]), (b, part[2])].iter().map(|(far, part)| if *far == 1 { *part } else { 1.0 - part }).product::<f64>();
            let at = (((low[2] + b) * size + low[1] + g) * size + low[0] + r) * 3;
            for (channel, value) in out.iter_mut().enumerate() {
                *value += weight * f64::from(self.data[at + channel]);
            }
        }
        out
    }
}

impl Default for Colour {
    fn default() -> Colour {
        Colour {
            exposure: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            warmth: 0.0,
            shadows: [0.0; 3],
            midtones: ones(),
            highlights: ones(),
            curve: Colour::STRAIGHT,
            look: None,
            look_strength: 1.0,
        }
    }
}

impl Colour {
    /// The tone curve that changes nothing.
    pub const STRAIGHT: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

    /// What the tone curve makes of a tone from 0 to 1: a smooth line through its five points that never turns
    /// back, so a lighter tone never comes out darker.
    pub fn curved(&self, tone: f64) -> f64 {
        let place = tone.clamp(0.0, 1.0) * 4.0;
        let index = (place.floor() as usize).min(3);
        let part = place - index as f64;
        let points = self.curve;
        // The slope at each point: between its two sides, and flat where they disagree or one is flat (Fritsch and
        // Carlson's way of keeping the line from overshooting).
        let rise = |at: usize| points[at + 1] - points[at];
        let slope = |at: usize| match at {
            0 => rise(0),
            4 => rise(3),
            _ if rise(at - 1) * rise(at) <= 0.0 => 0.0,
            _ => 2.0 * rise(at - 1) * rise(at) / (rise(at - 1) + rise(at)),
        };
        let (from, to, out, into) = (points[index], points[index + 1], slope(index), slope(index + 1));
        let (square, cube) = (part * part, part * part * part);
        let value = (2.0 * cube - 3.0 * square + 1.0) * from
            + (cube - 2.0 * square + part) * out
            + (-2.0 * cube + 3.0 * square) * to
            + (cube - square) * into;
        value.clamp(from.min(to), from.max(to))
    }

    /// Whether every part is a number in the range an edit takes.
    pub fn is_valid(&self) -> bool {
        [self.exposure, self.contrast, self.saturation, self.warmth].iter().all(|value| value.is_finite())
            && self.shadows.iter().all(|value| (-1.0..=1.0).contains(value))
            && self.midtones.iter().all(|value| (0.25..=4.0).contains(value))
            && self.highlights.iter().all(|value| (0.0..=4.0).contains(value))
            && self.exposure.abs() <= 8.0
            && (0.0..=4.0).contains(&self.contrast)
            && (0.0..=4.0).contains(&self.saturation)
            && self.warmth.abs() <= 1.0
            && (0.0..=1.0).contains(&self.look_strength)
            && self.curve.iter().all(|point| (0.0..=1.0).contains(point))
            && self.curve.windows(2).all(|pair| pair[0] <= pair[1])
    }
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
    pub placement: Placement,
    #[serde(default)]
    pub crop: Crop,
    #[serde(default)]
    pub colour: Colour,
    /// How the letters look, for a title.
    #[serde(default)]
    pub style: TitleStyle,
    /// How fast the node's media plays: 2 plays it in half the time. Media only.
    #[serde(default = "usual_speed")]
    pub speed: f64,
    /// How long the node takes to come up from nothing at its start, picture and sound.
    #[serde(default)]
    pub fade_in: Tick,
    /// How long the node takes to go down to nothing at its end.
    #[serde(default)]
    pub fade_out: Tick,
    /// How long the node before this one on the spine takes to dissolve into this one. The dissolve is centred
    /// on the cut, so each node plays half of it past its own edge. Zero is a plain cut.
    #[serde(default)]
    pub dissolve: Tick,
    /// How the node comes in over that time.
    #[serde(default)]
    pub transition: Transition,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// The node's placement and opacity over time, earliest first. While there are any, they stand in place of
    /// `placement` and `opacity`.
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
    /// Between keyframes the picture starts gently and stops gently, where otherwise it moves evenly.
    #[serde(default)]
    pub smooth: bool,
    /// Which angle of grouped media the node shows, counted from 0. Nothing to media that is not a group.
    #[serde(default)]
    pub angle: usize,
    /// Which angle the node sounds, when it is not the one it shows.
    #[serde(default)]
    pub sound_angle: Option<usize>,
    /// The node shows one frame of its media, the one at `source_in`, for as long as it lasts, and is silent.
    #[serde(default)]
    pub held: bool,
    /// What is done to the node's picture, in this order, before it is placed.
    #[serde(default)]
    pub effects: Vec<Effect>,
    /// How the node's sound is shaped.
    #[serde(default)]
    pub tone: Tone,
    /// The node plays its media from the end of what it plays to the start. `source_in` is still the earliest media it plays.
    #[serde(default)]
    pub backwards: bool,
    /// The node's loudness over time, earliest first. While there are any, they stand in place of `gain_db`.
    #[serde(default)]
    pub levels: Vec<Level>,
    /// The other takes of this node, which it does not show now.
    #[serde(default)]
    pub takes: Vec<Take>,
    /// Nodes that play with this one. Only spine nodes have any.
    #[serde(default)]
    pub attached: Vec<Attached>,
}

fn usual_speed() -> f64 {
    1.0
}

/// The slowest and the fastest a node's media plays.
pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.05..=20.0;

impl Node {
    /// How much of its media the node plays in `played` of the sequence's time.
    pub fn source_of(&self, played: Tick) -> Tick {
        if self.speed == 1.0 { played } else { Tick((played.0 as f64 * self.speed).round() as i64) }
    }

    /// How far past `source_in` the media is that the node plays `played` after its start. `frame` is one frame of the
    /// sequence: a node playing backwards starts on the last frame of what it plays.
    pub fn media_at(&self, played: Tick, frame: Tick) -> Tick {
        if self.held {
            Tick::ZERO
        } else if self.backwards {
            self.source_of(self.duration - frame - played)
        } else {
            self.source_of(played)
        }
    }

    /// How long the node takes to play `source` of its media.
    pub fn played_of(&self, source: Tick) -> Tick {
        if self.speed == 1.0 { source } else { Tick((source.0 as f64 / self.speed).floor() as i64) }
    }

    /// Where the node's picture is and how much it covers, `offset` after the node's start.
    pub fn pose_at(&self, offset: Tick) -> (Placement, f64) {
        let (Some(first), Some(last)) = (self.keyframes.first(), self.keyframes.last()) else { return (self.placement, self.opacity) };
        if offset <= first.offset {
            return (first.placement, first.opacity);
        }
        let Some(pair) = self.keyframes.windows(2).find(|pair| offset < pair[1].offset) else { return (last.placement, last.opacity) };
        let (from, to) = (&pair[0], &pair[1]);
        let part = (offset - from.offset).0 as f64 / (to.offset - from.offset).0.max(1) as f64;
        let part = if self.smooth { part * part * (3.0 - 2.0 * part) } else { part };
        let between = |a: f64, b: f64| a + (b - a) * part;
        let placement = Placement {
            x: between(from.placement.x, to.placement.x),
            y: between(from.placement.y, to.placement.y),
            scale: between(from.placement.scale, to.placement.scale),
            rotation: between(from.placement.rotation, to.placement.rotation),
        };
        (placement, between(from.opacity, to.opacity))
    }

    /// How loud the node is, in decibels, `seconds` after its start.
    pub fn gain_at(&self, seconds: f64) -> f64 {
        let (Some(first), Some(last)) = (self.levels.first(), self.levels.last()) else { return self.gain_db };
        if seconds <= first.offset.seconds() {
            return first.gain_db;
        }
        let Some(pair) = self.levels.windows(2).find(|pair| seconds < pair[1].offset.seconds()) else { return last.gain_db };
        let (from, to) = (pair[0].offset.seconds(), pair[1].offset.seconds());
        pair[0].gain_db + (pair[1].gain_db - pair[0].gain_db) * (seconds - from) / (to - from).max(f64::MIN_POSITIVE)
    }

    /// Moves the node's start `by` later within its keyframes and levels (earlier, below zero), keeping what the
    /// picture and the sound do at every moment that is left.
    pub(crate) fn shift_keyframes(&mut self, by: Tick) {
        if !self.levels.is_empty() && by != Tick::ZERO {
            let gain_db = self.gain_at(by.max(Tick::ZERO).seconds());
            for level in &mut self.levels {
                level.offset -= by;
            }
            self.levels.retain(|level| level.offset >= Tick::ZERO);
            if by > Tick::ZERO && self.levels.first().is_none_or(|first| first.offset > Tick::ZERO) {
                self.levels.insert(0, Level { offset: Tick::ZERO, gain_db });
            }
        }
        if self.keyframes.is_empty() || by == Tick::ZERO {
            return;
        }
        let (placement, opacity) = self.pose_at(by.max(Tick::ZERO));
        for keyframe in &mut self.keyframes {
            keyframe.offset -= by;
        }
        self.keyframes.retain(|keyframe| keyframe.offset >= Tick::ZERO);
        if by > Tick::ZERO && self.keyframes.first().is_none_or(|first| first.offset > Tick::ZERO) {
            self.keyframes.insert(0, Keyframe { offset: Tick::ZERO, placement, opacity });
        }
    }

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
            placement: Placement::default(),
            crop: Crop::default(),
            colour: Colour::default(),
            style: TitleStyle::default(),
            speed: 1.0,
            fade_in: Tick::ZERO,
            fade_out: Tick::ZERO,
            dissolve: Tick::ZERO,
            transition: Transition::Dissolve,
            markers: Vec::new(),
            keyframes: Vec::new(),
            smooth: false,
            backwards: false,
            held: false,
            effects: Vec::new(),
            angle: 0,
            sound_angle: None,
            tone: Tone::default(),
            levels: Vec::new(),
            takes: Vec::new(),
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

/// Words shown for a stretch of a sequence, for those who cannot hear it or do not know its language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caption {
    /// From the sequence's start.
    pub start: Tick,
    pub end: Tick,
    pub text: String,
}

impl Caption {
    /// The most captions a sequence holds.
    pub const MOST: usize = 20_000;

    /// Whether a sequence may hold this: some text, not too long, for some time.
    pub fn is_valid(&self) -> bool {
        self.start >= Tick::ZERO && self.end > self.start && !self.text.trim().is_empty() && self.text.chars().count() <= 2000
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sequence {
    pub name: String,
    pub format: Format,
    pub spine: Vec<Node>,
    /// The sequence's captions, in the order they start. They stay at their times when the spine changes.
    #[serde(default)]
    pub captions: Vec<Caption>,
    /// Whether the captions are drawn into the picture, in the preview and in what is written.
    #[serde(default)]
    pub burn_captions: bool,
    #[serde(default)]
    pub(crate) next_node: u64,
}

impl Sequence {
    pub fn new(name: impl Into<String>, format: Format) -> Sequence {
        Sequence { name: name.into(), format, spine: Vec::new(), captions: Vec::new(), burn_captions: false, next_node: 1 }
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

    /// Every node with the stretch of time it is seen and heard in. That is longer than the node itself where it
    /// dissolves from or into its neighbour on the spine.
    pub fn spans(&self) -> Vec<Span<'_>> {
        let half = |index: usize| -> Tick {
            let (Some(node), Some(before)) = (self.spine.get(index), index.checked_sub(1).and_then(|before| self.spine.get(before))) else {
                return Tick::ZERO;
            };
            let half = Tick(node.dissolve.0.max(0) / 2);
            self.format.rate.snap_nearest(half).min(node.duration).min(before.duration)
        };
        let mut out = Vec::new();
        let mut start = Tick::ZERO;
        for (index, node) in self.spine.iter().enumerate() {
            let (lead, tail) = (half(index), half(index + 1));
            let after = self.spine.get(index + 1).map_or(Transition::Dissolve, |next| next.transition);
            let (from, until) = (start - lead, start + node.duration + tail);
            out.push(Span { start, lane: 0, node, from, until, lead: lead + lead, tail: tail + tail, leaving: after });
            for attached in &node.attached {
                let (start, node) = (start + attached.offset, &attached.node);
                let until = start + node.duration;
                out.push(Span {
                    start,
                    lane: attached.lane,
                    node,
                    from: start,
                    until,
                    lead: Tick::ZERO,
                    tail: Tick::ZERO,
                    leaving: Transition::Dissolve,
                });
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

/// A node with the stretch of time it is seen and heard in.
#[derive(Clone, Copy, Debug)]
pub struct Span<'a> {
    /// Where the node itself starts.
    pub start: Tick,
    pub lane: i32,
    pub node: &'a Node,
    /// The first moment the node is seen: before `start` by half of a dissolve into it.
    pub from: Tick,
    /// The moment the node is gone: after its end by half of a dissolve out of it.
    pub until: Tick,
    /// The length of the dissolve into the node, which starts at `from`.
    pub lead: Tick,
    /// The length of the dissolve out of the node, which ends at `until`.
    pub tail: Tick,
    /// How the node after this one comes in over it.
    pub leaving: Transition,
}

impl Span<'_> {
    /// How much of the node's picture and of its sound there is at `time`, each 0 to 1, or `None` outside the span.
    ///
    /// A dissolve brings the picture in over the node before, which stays whole beneath it, so only the sound of
    /// the node going out is turned down.
    pub fn levels(&self, time: Tick) -> Option<(f64, f64)> {
        self.levels_at(time.seconds())
    }

    /// [`Span::levels`] at a time in seconds: for sound, whose samples fall between frames.
    pub fn levels_at(&self, time: f64) -> Option<(f64, f64)> {
        let (from, until, start) = (self.from.seconds(), self.until.seconds(), self.start.seconds());
        if time < from || time >= until {
            return None;
        }
        let ramp = |since: f64, length: Tick| if length > Tick::ZERO { (since / length.seconds()).clamp(0.0, 1.0) } else { 1.0 };
        let end = start + self.node.duration.seconds();
        let fades = ramp(time - start, self.node.fade_in) * ramp(end - time, self.node.fade_out);
        let coming = ramp(time - from, self.lead);
        let going = ramp(until - time, self.tail);
        // A dip takes the first half of its time to lose the old picture and the second to bring the new one.
        let picture = match self.node.transition {
            Transition::Dissolve => coming,
            Transition::Dip => (coming * 2.0 - 1.0).max(0.0),
            // A wipe or a slide is all there, as far as it has come.
            _ => 1.0,
        };
        let leaving = if self.leaving == Transition::Dip { (going * 2.0 - 1.0).max(0.0) } else { 1.0 };
        Some((picture * leaving * fades, coming * going * fades))
    }

    /// How far the node has come in at `time`: 0 as its transition starts, 1 once it is over or if it has none.
    pub fn arrived(&self, time: Tick) -> f64 {
        if self.lead <= Tick::ZERO {
            return 1.0;
        }
        ((time - self.from).0 as f64 / self.lead.0 as f64).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub name: String,
    pub assets: Vec<Asset>,
    pub sequences: Vec<Sequence>,
    /// The colour looks the event's nodes can be put through.
    #[serde(default)]
    pub looks: Vec<ColourLook>,
    /// Searches of the event's media kept to be made again: the words of each.
    #[serde(default)]
    pub searches: Vec<String>,
}

impl Event {
    pub fn new(name: impl Into<String>) -> Event {
        Event { name: name.into(), assets: Vec::new(), sequences: Vec::new(), looks: Vec::new(), searches: Vec::new() }
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.id == id)
    }

    /// How long each piece of media is. A sequence used as media is as long as it is now.
    pub fn media_lengths(&self) -> std::collections::BTreeMap<AssetId, Tick> {
        let length = |asset: &Asset| asset.sequence.and_then(|index| self.sequences.get(index)).map_or(asset.duration, Sequence::duration);
        let own: std::collections::BTreeMap<AssetId, Tick> = self.assets.iter().map(|asset| (asset.id, length(asset))).collect();
        // Grouped angles last for as long as every one of them has media.
        let grouped = |asset: &Asset| {
            let ends = asset.angles.iter().map(|angle| own.get(&angle.asset).map_or(Tick::ZERO, |length| *length - angle.offset));
            ends.min().map_or(own[&asset.id], |shortest| shortest.max(Tick::ZERO))
        };
        self.assets.iter().map(|asset| (asset.id, grouped(asset))).collect()
    }

    /// Media that is `angles` grouped: each a piece of this event's media, lined up by its offset. `None` if there
    /// are none, one of them is missing or is itself a group, or they have no moment in common.
    pub fn group_media(&mut self, id: AssetId, name: &str, angles: Vec<Angle>) -> Option<AssetId> {
        let lengths = self.media_lengths();
        let mut shortest: Option<Tick> = None;
        for angle in &angles {
            let asset = self.asset(angle.asset).filter(|asset| asset.angles.is_empty())?;
            let left = lengths.get(&asset.id).copied()? - angle.offset;
            if angle.offset < Tick::ZERO || left <= Tick::ZERO {
                return None;
            }
            shortest = Some(shortest.map_or(left, |shortest| shortest.min(left)));
        }
        let members = || angles.iter().filter_map(|angle| self.asset(angle.asset));
        let (video, audio) = (members().find_map(|asset| asset.video), members().find_map(|asset| asset.audio));
        self.assets.push(Asset {
            id,
            name: name.to_string(),
            path: None,
            duration: shortest?,
            video,
            audio,
            keywords: Vec::new(),
            rating: Rating::default(),
            sequence: None,
            angles,
            proxy: None,
        });
        Some(id)
    }

    /// The media a node on `asset` plays when it is set to `angle`, and how much later in it than in `asset`.
    /// Media that is not a group is itself, whatever the angle. `None` for media or an angle there is not.
    pub fn played(&self, asset: AssetId, angle: usize) -> Option<(&Asset, Tick)> {
        let asset = self.asset(asset)?;
        if asset.angles.is_empty() {
            return Some((asset, Tick::ZERO));
        }
        let angle = asset.angles.get(angle)?;
        Some((self.asset(angle.asset)?, angle.offset))
    }

    /// Marks media while sorting it: a rating, keywords, or both. `false` if the event has no such media.
    pub fn sort_media(&mut self, id: AssetId, rating: Option<Rating>, keywords: Option<Vec<String>>) -> bool {
        let Some(asset) = self.assets.iter_mut().find(|asset| asset.id == id) else { return false };
        asset.rating = rating.unwrap_or(asset.rating);
        if let Some(keywords) = keywords {
            asset.keywords = keywords;
        }
        true
    }

    /// The most searches an event keeps.
    pub const MOST_SEARCHES: usize = 50;

    /// Keeps a search of the event's media to be made again. `false` when it has no words, is kept already, in
    /// capitals or not, or the event keeps as many as it can.
    pub fn keep_search(&mut self, search: &str) -> bool {
        let words = search.split_whitespace().collect::<Vec<_>>().join(" ");
        let kept = self.searches.iter().any(|have| have.to_lowercase() == words.to_lowercase());
        if words.is_empty() || kept || self.searches.len() >= Event::MOST_SEARCHES {
            return false;
        }
        self.searches.push(words);
        true
    }

    /// Forgets a kept search. `false` if it was not kept.
    pub fn forget_search(&mut self, search: &str) -> bool {
        let words = search.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let before = self.searches.len();
        self.searches.retain(|have| have.to_lowercase() != words);
        self.searches.len() < before
    }

    /// Says where the proxy of media `id` is, or with `None` that it has none. `false` if the event has no such
    /// media, or it is a sequence or a group, which have no file to stand in for.
    pub fn set_proxy(&mut self, id: AssetId, proxy: Option<String>) -> bool {
        let Some(asset) = self.assets.iter_mut().find(|asset| asset.id == id && asset.sequence.is_none() && asset.angles.is_empty()) else {
            return false;
        };
        asset.proxy = proxy;
        true
    }

    /// Keeps a colour look in the event and gives its number. `None` when the table is not one: see
    /// [`ColourLook::is_valid`].
    pub fn add_look(&mut self, name: &str, size: u32, data: Vec<f32>) -> Option<u32> {
        let id = self.looks.iter().map(|look| look.id).max().map_or(1, |most| most + 1);
        let look = ColourLook { id, name: name.to_string(), size, data };
        look.is_valid().then(|| self.looks.push(look))?;
        Some(id)
    }

    /// Takes a colour look out of the event, and off every node that was put through it. `false` if there is none.
    pub fn remove_look(&mut self, id: u32) -> bool {
        let before = self.looks.len();
        self.looks.retain(|look| look.id != id);
        fn clear(node: &mut Node, id: u32) {
            if node.colour.look == Some(id) {
                node.colour.look = None;
            }
            node.attached.iter_mut().for_each(|attached| clear(&mut attached.node, id));
        }
        self.sequences.iter_mut().flat_map(|sequence| &mut sequence.spine).for_each(|node| clear(node, id));
        self.looks.len() < before
    }

    /// How far into the file of media `id` the event's sequences play, by the nodes on it and on groups it is an
    /// angle of.
    pub fn used_of(&self, id: AssetId) -> Tick {
        let mut used = Tick::ZERO;
        for sequence in &self.sequences {
            let frame = sequence.format.rate.frame_duration();
            for placed in sequence.placed() {
                let node = placed.node;
                let Content::Media { asset, source_in } = node.content else { continue };
                for angle in [Some(node.angle), node.sound_angle].into_iter().flatten() {
                    if let Some((media, later)) = self.played(asset, angle)
                        && media.id == id
                    {
                        used = used.max(later + source_in + if node.held { frame } else { node.source_of(node.duration) });
                    }
                }
            }
        }
        used
    }

    /// Points media at another file: one found again after it was moved, or a better copy of the same thing.
    /// `duration`, `video` and `audio` are what that file holds. Refused, with the reason, when the file could not
    /// stand in for the media: shorter than what the sequences play of it, or without the picture or sound it had.
    pub fn relink(&mut self, id: AssetId, path: String, duration: Tick, video: Option<VideoInfo>, audio: Option<AudioInfo>) -> Result<(), String> {
        let used = self.used_of(id);
        let Some(asset) = self.assets.iter_mut().find(|asset| asset.id == id) else { return Err(format!("the event has no media {}", id.0)) };
        if asset.sequence.is_some() || !asset.angles.is_empty() {
            return Err(format!("\"{}\" is a sequence or a group of angles, and has no file of its own", asset.name));
        }
        if duration < used {
            return Err(format!("the file is {:.2} s long, and {:.2} s of \"{}\" is used", duration.seconds(), used.seconds(), asset.name));
        }
        for (had, has, what) in [(asset.video.is_some(), video.is_some(), "picture"), (asset.audio.is_some(), audio.is_some(), "sound")] {
            if had && !has {
                return Err(format!("\"{}\" has a {what}, and the file has none", asset.name));
            }
        }
        asset.path = Some(path);
        // A proxy was made from the file the media was.
        asset.proxy = None;
        asset.duration = duration;
        asset.video = video;
        asset.audio = audio;
        Ok(())
    }

    /// Media that is the sequence at `index`, made if the event has none yet. `None` if there is no such sequence.
    pub fn media_of_sequence(&mut self, index: usize, id: AssetId) -> Option<AssetId> {
        if let Some(asset) = self.assets.iter().find(|asset| asset.sequence == Some(index)) {
            return Some(asset.id);
        }
        let sequence = self.sequences.get(index)?;
        let format = sequence.format;
        self.assets.push(Asset {
            id,
            name: sequence.name.clone(),
            path: None,
            duration: sequence.duration(),
            video: Some(VideoInfo { width: format.width, height: format.height, rate: format.rate }),
            audio: Some(AudioInfo { sample_rate: format.sample_rate, channels: 2 }),
            keywords: Vec::new(),
            rating: Rating::default(),
            sequence: Some(index),
            angles: Vec::new(),
            proxy: None,
        });
        Some(id)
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
