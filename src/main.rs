#![windows_subsystem = "windows"]
//! `usual`               opens the window, and starts measuring if nothing measures yet
//! `usual --background`  measures, with an icon next to the clock
//! `usual --window`      only the window

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--background") => usual::tray::run(usual::data_dir()),
        a => {
            if a != Some("--window") {
                usual::gui::start_recorder();
            }
            usual::gui::run();
        }
    }
}
