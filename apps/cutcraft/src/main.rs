//! CutCraft's window.

mod app;
mod sound;

use craft::behavior::placement::Defaults;
use craft::ui::shell::app::AppSpec;

fn main() {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let spec = AppSpec::new("cutcraft", "CutCraft", Defaults::new([1280.0, 800.0], [800.0, 520.0]));
    if let Err(error) = craft::ui::shell::app::run(spec, move |_| app::CutCraft::open(path)) {
        eprintln!("cutcraft: {error}");
        std::process::exit(1);
    }
}
