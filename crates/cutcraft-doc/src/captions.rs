//! Captions in and out of caption files, through `craft-captions`: SubRip, WebVTT and the others it reads and
//! writes. Bytes in and bytes out; no file access.

use craft_captions::{Cue, Document, Format, WriteOptions};

use crate::model::Caption;
use crate::{FrameRate, Tick};

/// The kinds of caption file there are, by the ending of their names.
pub fn endings() -> Vec<&'static str> {
    Format::ALL.iter().map(|format| format.extension()).collect()
}

fn format_of(ending: &str) -> Option<Format> {
    let ending = ending.trim_start_matches('.').to_ascii_lowercase();
    Format::ALL.into_iter().find(|format| format.extension() == ending)
}

/// The captions in a caption file's bytes, in order, and what the reader had to say about the file. `ending` is
/// the ending of the file's name, which helps to tell what kind it is. A caption's text is plain: what the file
/// says about how it looks or where it sits is not kept.
pub fn read(bytes: &[u8], ending: Option<&str>) -> Result<(Vec<Caption>, Vec<String>), String> {
    let Some(format) = craft_captions::detect(bytes, ending) else { return Err("not a caption file CutCraft can read".into()) };
    let document = craft_captions::parse(bytes, format).map_err(|error| error.to_string())?;
    let mut notes = document.warnings.clone();
    let mut captions: Vec<Caption> = Vec::new();
    let mut left_out = 0;
    for cue in &document.cues {
        let caption = Caption { start: cue.start, end: cue.end, text: craft_captions::plain_text(&cue.text).trim().to_string() };
        if caption.is_valid() && captions.len() < Caption::MOST {
            captions.push(caption);
        } else {
            left_out += 1;
        }
    }
    if left_out > 0 {
        notes.push(format!("{left_out} captions with no text, no length, or past the {} a sequence holds were left out", Caption::MOST));
    }
    captions.sort_by_key(|caption| caption.start);
    Ok((captions, notes))
}

/// Captions as the bytes of a caption file of the kind `ending` names. `rate` is the sequence's, for the kinds
/// that count in frames.
pub fn write(captions: &[Caption], ending: &str, rate: FrameRate) -> Result<Vec<u8>, String> {
    let Some(format) = format_of(ending) else { return Err(format!("\"{ending}\" is not a kind of caption file: {}", endings().join(", "))) };
    let cues = captions.iter().map(|caption| Cue { start: caption.start, end: caption.end, text: caption.text.clone(), ..Cue::default() });
    let document = Document { cues: cues.collect(), ..Document::default() };
    Ok(craft_captions::write(&document, format, WriteOptions { rate: Some(rate), drop_frame: false, ..WriteOptions::default() }))
}

/// The caption that shows at `time`: the last to start, where two overlap.
pub fn at(captions: &[Caption], time: Tick) -> Option<&Caption> {
    captions.iter().rev().find(|caption| caption.start <= time && time < caption.end)
}
