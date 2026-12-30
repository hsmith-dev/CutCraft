//! Colour looks out of look-up table files, through `craft-cms`: `.cube`, `.3dl` and `.look`. Bytes in; no file
//! access.

use crate::model::ColourLook;

/// The endings of the names of the files a look can be read from.
pub const ENDINGS: [&str; 3] = ["cube", "3dl", "look"];

/// The table in a look-up table file's bytes, as what an event keeps: its title, if it has one, its steps along
/// each colour, and its entries. `file_name` helps to tell what kind of file it is. A table with more steps than
/// an event keeps is sampled down, which loses a little of it; one that is not for plain 0 to 1 colour is refused.
pub fn read(file_name: &str, bytes: &[u8]) -> Result<(String, u32, Vec<f32>), String> {
    let table = craft_cms::lutfile::parse(file_name, bytes).map_err(|error| error.to_string())?;
    if !table.domain_is_default() {
        return Err("the table is for colour outside 0 to 1, which CutCraft does not put pictures through yet".into());
    }
    let whole =
        ColourLook { id: 0, name: String::new(), size: table.size as u32, data: table.data.iter().map(|value| value.clamp(0.0, 1.0)).collect() };
    if whole.size <= ColourLook::MOST_STEPS {
        return Ok((table.title, whole.size, whole.data));
    }
    let size = ColourLook::MOST_STEPS;
    let most = f64::from(size - 1);
    let mut data = Vec::with_capacity((size as usize).pow(3) * 3);
    for blue in 0..size {
        for green in 0..size {
            for red in 0..size {
                let at = whole.sample([f64::from(red) / most, f64::from(green) / most, f64::from(blue) / most]);
                data.extend(at.map(|value| value as f32));
            }
        }
    }
    Ok((table.title, size, data))
}
