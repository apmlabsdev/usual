//! The window. A separate, short-lived process: it reads the files the recorder writes.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Align, Color32, FontFamily, FontId, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};

use crate::history::{self, Now, Store, CPU, GPU, MEM, VMEM};
use crate::recorder::{self, ask};
use crate::report::{self, Report, Row};
use crate::advice::size;
use crate::usual::Range;
use crate::win::shell;
use crate::{catalog, now};

/// Colours for the light and the dark look; Windows decides which one is shown.
#[derive(Clone, Copy)]
struct Pal {
    bg: Color32,
    card: Color32,
    /// Behind the choices, and grey buttons.
    track: Color32,
    /// The chosen one.
    knob: Color32,
    line: Color32,
    hover: Color32,
    text: Color32,
    soft: Color32,
    blue: Color32,
    amber: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
const LIGHT: Pal = Pal {
    bg: rgb(0xF2F2F7), card: rgb(0xFFFFFF), track: rgb(0xE3E3E8), knob: rgb(0xFFFFFF), line: rgb(0xE5E5EA), hover: rgb(0xF2F2F7),
    text: rgb(0x1D1D1F), soft: rgb(0x6A6A6F), blue: rgb(0x0066CC), amber: rgb(0xA84B00),
};
const DARK: Pal = Pal {
    bg: rgb(0x1C1C1E), card: rgb(0x2C2C2E), track: rgb(0x39393D), knob: rgb(0x636366), line: rgb(0x3D3D41), hover: rgb(0x38383B),
    text: rgb(0xF5F5F7), soft: rgb(0xA1A1A6), blue: rgb(0x4DA3FF), amber: rgb(0xFF9F0A),
};
/// White text is readable on it in both looks.
const FILL: Color32 = rgb(0x0071E3);
const GREEN: Color32 = rgb(0x34C759);
const ROUND: f32 = 10.0;
/// Where the text of a row starts, and the line between two rows.
const INDENT: f32 = 48.0;

fn pal(ui: &Ui) -> Pal {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}
fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
impl Pal {
    fn title(&self, s: &str, size: f32) -> RichText {
        RichText::new(s).font(semi(size)).color(self.text)
    }
    fn body(&self, s: &str) -> RichText {
        RichText::new(s).size(14.0).color(self.text)
    }
    fn soft(&self, s: &str) -> RichText {
        RichText::new(s).size(13.0).color(self.soft)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    asked_startup: bool,
}

pub fn start_recorder() {
    if !shell::is_running("recorder") {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe.with_file_name("usual.exe")).arg("--background").spawn();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Main,
    Settings,
}

pub struct App {
    dir: PathBuf,
    store: Store,
    state: Now,
    range: Range,
    /// Only this kind of use, or all.
    only: Option<usize>,
    report: Report,
    page: Page,
    open: Option<String>,
    find: String,
    all_parts: bool,
    settings: Settings,
    startup: bool,
    confirm_delete: bool,
    message: Option<(String, Instant)>,
    working: Option<Receiver<Result<(), String>>>,
    checked: Option<Instant>,
    loaded_minute: i64,
    /// The apps' own icons; `None` when the file has none.
    icons: HashMap<String, Option<egui::TextureHandle>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        look(&cc.egui_ctx);
        let dir = crate::data_dir();
        let settings = std::fs::read(dir.join("settings.json")).ok()
            .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut a = App {
            dir, settings, store: Store::default(), state: Now::default(), range: Range::Now, only: None, report: Report::default(),
            page: Page::Main, open: None, find: String::new(), all_parts: false, startup: shell::starts_with_windows(),
            confirm_delete: false, message: None, working: None, checked: None, loaded_minute: -1, icons: HashMap::new(),
        };
        a.refresh();
        a
    }

    /// Every 5 seconds: the latest reading. Once a minute: the history.
    fn refresh(&mut self) {
        self.checked = Some(Instant::now());
        let _ = recorder::leave(&self.dir, ask::WATCHING);
        let t = now();
        self.state = Store::read_now(&self.dir).unwrap_or_default();
        if t / 60 != self.loaded_minute {
            self.store = Store::load(self.dir.clone(), crate::win::system::local_offset(), t);
            self.loaded_minute = t / 60;
        }
        self.recount();
    }

    fn recount(&mut self) {
        self.report = report::report(&self.store, &self.state, self.range, self.only, now());
    }

    fn say(&mut self, r: Result<(), String>, ok: &str) {
        let text = match r {
            Ok(()) => ok.to_string(),
            Err(e) => format!("That did not work: {e}"),
        };
        self.message = Some((text, Instant::now()));
    }

    fn save_settings(&mut self) {
        if let Err(e) = history::write(&self.dir.join("settings.json"), &self.settings) {
            self.say(Err(e.to_string()), "");
        }
    }

    fn set_startup(&mut self, on: bool) {
        let r = shell::set_starts_with_windows(on);
        self.startup = shell::starts_with_windows();
        self.settings.asked_startup = true;
        self.save_settings();
        self.say(r, if on { "Usual will start with Windows." } else { "Usual will not start with Windows." });
    }

    /// Stays in place while the page scrolls.
    fn header(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let main = self.page == Page::Main;
        let title = if main { self.report.headline.clone() } else { "Settings".into() };
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
            if ui.button(if main { "Settings" } else { "Done" }).clicked() {
                self.page = if main { Page::Settings } else { Page::Main };
                self.confirm_delete = false;
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let size = if ui.available_width() > 480.0 { 25.0 } else { 18.0 };
                ui.add(egui::Label::new(p.title(&title, size)).truncate());
            });
        });
        ui.add_space(10.0);
    }

    fn first_question(&mut self, ui: &mut Ui) {
        if self.settings.asked_startup || self.startup {
            return;
        }
        card(ui, |ui| {
            let p = pal(ui);
            ui.label(p.title("Start Usual with Windows?", 14.0));
            ui.label(p.soft("It can only learn what is usual while it runs. It stays next to the clock and never connects to the internet."));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if main_button(ui, "Start with Windows").clicked() {
                    self.set_startup(true);
                }
                if ui.button("Not now").clicked() {
                    self.settings.asked_startup = true;
                    self.save_settings();
                }
            });
        });
        ui.add_space(12.0);
    }

    fn main_page(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        self.first_question(ui);
        if !shell::is_running("recorder") {
            card(ui, |ui| {
                ui.label(p.title("Usual is not measuring right now", 14.0));
                ui.label(p.soft("The numbers below are from the last time it ran."));
                ui.add_space(6.0);
                if main_button(ui, "Start measuring").clicked() {
                    start_recorder();
                }
            });
            ui.add_space(12.0);
        }
        // Above everything that changes, so the buttons never move from under the mouse.
        let ranges = [(Range::Now, "Now"), (Range::Hour, "Last hour"), (Range::Day, "Last 24 hours")];
        let kinds = [(None, "All"), (Some(CPU), "Processor"), (Some(MEM), "Memory"), (Some(VMEM), "Video memory")];
        if choice(ui, &mut self.range, &ranges) | choice(ui, &mut self.only, &kinds) {
            self.recount();
        }
        ui.add_space(8.0);
        self.whole_pc(ui);
        if !self.report.detail.is_empty() {
            ui.add_space(8.0);
            ui.label(p.soft(&self.report.detail));
        }

        let unusual = self.report.unusual.clone();
        if !unusual.is_empty() {
            heading(ui, if self.only.is_some() { "Above usual" } else { "Not as usual" });
            self.rows(ui, &unusual, true);
        }
        self.worth_a_look(ui);

        let rest = self.report.rest.clone();
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
            let l = ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("Find an app").desired_width(150.0).margin(Margin::symmetric(9.0, 5.0)));
            l.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Find an app"));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let title = match (unusual.is_empty(), self.range, self.only) {
                    (true, _, Some(_)) => "Most first",
                    (_, _, Some(_)) => "Everything else, most first",
                    (true, Range::Now, _) => "Everything running",
                    (true, _, _) => "What used the most",
                    _ => "Everything else",
                };
                ui.add_space(4.0);
                ui.label(p.title(title, 15.0));
                ui.label(p.soft(&rest.len().to_string()));
            });
        });
        ui.add_space(6.0);
        let find = self.find.trim().to_lowercase();
        let shown: Vec<Row> = rest.iter().filter(|r| find.is_empty() || r.name.to_lowercase().contains(&find) || r.key.contains(&find)
            || self.state.procs.iter().any(|p| p.key == r.key && p.name.to_lowercase().contains(&find))).cloned().collect();
        if shown.is_empty() {
            let why = match (rest.is_empty(), self.only.is_some() && self.state.t > 0) {
                (true, true) => "No app uses it.",
                (true, false) => "The first numbers appear after a minute.",
                _ => "No app with that name.",
            };
            card(ui, |ui| ui.label(p.soft(why)));
        } else {
            self.rows(ui, &shown, false);
        }
        ui.add_space(16.0);
    }

    /// Four small gauges.
    fn whole_pc(&mut self, ui: &mut Ui) {
        if self.state.t == 0 {
            return;
        }
        let p = pal(ui);
        let (u, all, card_mem) = (self.state.total, self.state.mem_total, self.state.vmem_total);
        let of = |total: f32| if total > 0.0 { format!("of {}", size(total)) } else { String::new() };
        let part = |v: f32, total: f32| if total > 0.0 { v / total } else { 0.0 };
        let tiles = [
            ("Processor", format!("{:.0}%", u[CPU]), String::new(), u[CPU] / 100.0),
            ("Memory", size(u[MEM]), of(all), part(u[MEM], all)),
            ("Graphics", format!("{:.0}%", u[GPU]), String::new(), u[GPU] / 100.0),
            ("Video memory", size(u[VMEM]), of(card_mem), part(u[VMEM], card_mem)),
        ];
        ui.columns(4, |c| {
            for (ui, (name, value, of, full)) in c.iter_mut().zip(tiles) {
                egui::Frame::none().fill(p.card).rounding(ROUND).inner_margin(Margin::symmetric(9.0, 9.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(name).size(12.0).color(p.soft)).truncate());
                    ui.add(egui::Label::new(p.title(&value, 18.0)).truncate());
                    ui.add(egui::Label::new(RichText::new(if of.is_empty() { " " } else { &of }).size(12.0).color(p.soft)).truncate());
                    ui.add_space(5.0);
                    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                    ui.painter().rect_filled(bar, 2.0, p.track);
                    let w = bar.width() * full.clamp(0.0, 1.0);
                    if w >= 1.0 {
                        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(w, 4.0)), 2.0, FILL);
                    }
                });
            }
        });
        if report::is_old(&self.state, now()) {
            ui.label(p.soft("The whole PC at the last reading."));
        } else if self.range != Range::Now {
            ui.label(p.soft("The whole PC right now."));
        }
    }

    fn worth_a_look(&mut self, ui: &mut Ui) {
        let looks = self.report.look.clone();
        // With one kind of use chosen, the list is what the person came for.
        if looks.is_empty() || self.only.is_some() {
            return;
        }
        heading(ui, "Worth a look");
        group(ui, |ui| {
            for (i, l) in looks.iter().enumerate() {
                let p = pal(ui);
                if i > 0 {
                    separator(ui, INDENT);
                }
                egui::Frame::none().inner_margin(Margin { left: INDENT, right: 14.0, top: 10.0, bottom: 12.0 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mark = ui.max_rect().min + vec2(-INDENT + 24.0, 10.0);
                    ui.painter().circle_filled(mark, 9.0, p.amber);
                    ui.painter().text(mark, egui::Align2::CENTER_CENTER, "?", semi(13.0), p.card);
                    ui.label(p.body(&format!("{} {}", l.name, l.advice.text)));
                    ui.label(p.soft(l.advice.todo));
                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        if ui.button("It's fine").on_hover_text("Do not ask this about it again").clicked() {
                            let r = self.store.answer(&l.advice.about, l.advice.reason.id(), now()).map_err(|e| e.to_string());
                            self.say(r, "Fine. You can take this back in Settings.");
                            self.recount();
                        }
                        if !l.advice.path.is_empty() && ui.button("Show me").on_hover_text("Open its folder").clicked() {
                            shell::show_file(&l.advice.path);
                        }
                    });
                });
            }
        });
    }

    fn rows(&mut self, ui: &mut Ui, rows: &[Row], big: bool) {
        group(ui, |ui| {
            for (i, r) in rows.iter().enumerate() {
                if i > 0 {
                    separator(ui, INDENT);
                }
                self.row(ui, r, big);
            }
        });
    }

    /// The app's own icon, or its first letter.
    fn icon(&mut self, ui: &mut Ui, r: &Row, side: f32) {
        let p = pal(ui);
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if !self.icons.contains_key(&r.key) {
            // Kept only once a file is known: an app that is closed now may start later.
            if let Some(f) = self.state.procs.iter().find(|x| x.key == r.key && !x.path.is_empty()) {
                let t = shell::icon(&f.path).map(|px| {
                    let img = egui::ColorImage::from_rgba_unmultiplied([shell::ICON; 2], &px);
                    ui.ctx().load_texture(&r.key, img, egui::TextureOptions::LINEAR)
                });
                self.icons.insert(r.key.clone(), t);
            }
        }
        if let Some(Some(t)) = self.icons.get(&r.key) {
            ui.painter().image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, side * 0.24, p.track);
            let first = r.name.chars().next().map_or(String::new(), |c| c.to_uppercase().collect());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, first, semi(side * 0.55), p.soft);
        }
    }

    fn row(&mut self, ui: &mut Ui, r: &Row, big: bool) {
        let p = pal(ui);
        let open = self.open.as_deref() == Some(&r.key);
        let under = ui.painter().add(egui::Shape::Noop);
        let res = egui::Frame::none().inner_margin(Margin::symmetric(12.0, if big { 9.0 } else { 7.0 })).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // The numbers go first, from the right; a long name gets the rest and is cut with dots.
            // In a narrow window "usually" goes under the number, and a long note under both.
            let wide = |s: &str, size: f32| ui.painter().layout_no_wrap(s.into(), FontId::proportional(size), p.text).size().x;
            let stacked = big || (!r.usually.is_empty() && ui.available_width() < 480.0);
            let has_note = big && !r.note.is_empty();
            let note = has_note && wide(&r.note, 13.0) + wide(&r.usually, 13.0).max(wide(&r.value, 16.0)) + 80.0 < ui.available_width();
            let line = vec2(ui.available_width(), if stacked { 38.0 } else { 24.0 });
            ui.allocate_ui_with_layout(line, Layout::right_to_left(Align::Center), |ui| {
                let (at, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                let c = at.center();
                let arrow = if open { [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)] } else { [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)] };
                ui.painter().add(egui::Shape::line(arrow.map(|a| c + a).to_vec(), Stroke::new(1.5f32, p.soft)));
                if stacked {
                    ui.allocate_ui_with_layout(vec2(150.0, line.y), Layout::top_down(Align::Max), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(if big { RichText::new(&r.value).font(semi(15.0)).color(p.blue) } else { RichText::new(&r.value).size(13.0).color(p.text) }).selectable(false).extend());
                        if !r.usually.is_empty() {
                            ui.add(egui::Label::new(p.soft(&r.usually)).selectable(false).extend());
                        }
                    });
                } else {
                    if !r.usually.is_empty() {
                        ui.add(egui::Label::new(p.soft(&r.usually)).selectable(false));
                    }
                    ui.add(egui::Label::new(RichText::new(&r.value).size(13.0).color(if r.usually.is_empty() { p.soft } else { p.text })).selectable(false));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    self.icon(ui, r, 24.0);
                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), line.y), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if !note {
                            ui.add_space((line.y - 19.0) / 2.0);
                        }
                        let name = if r.procs > 1 { format!("{} ({} parts)", r.name, r.procs) } else { r.name.clone() };
                        ui.add(egui::Label::new(p.body(&name)).truncate().selectable(false));
                        if note {
                            ui.add(egui::Label::new(p.soft(&r.note)).truncate().selectable(false));
                        }
                    });
                });
            });
            if has_note && !note {
                egui::Frame::none().inner_margin(Margin { left: INDENT - 12.0, ..Margin::ZERO }).show(ui, |ui| {
                    ui.add(egui::Label::new(p.soft(&r.note)).wrap().selectable(false));
                });
            }
        }).response;
        let id = ui.id().with(("row", &r.key));
        let hit = ui.interact(res.rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{}, {} {}", r.name, r.value, r.usually)));
        let inside = res.rect.shrink2(vec2(4.0, 2.0));
        if hit.hovered() {
            ui.painter().set(under, egui::epaint::RectShape::filled(inside, Rounding::same(7.0), p.hover));
        }
        if hit.has_focus() {
            ui.painter().rect_stroke(inside, 7.0, Stroke::new(2.0f32, p.blue));
        }
        if hit.clicked() {
            self.all_parts = false;
            self.open = if open { None } else { Some(r.key.clone()) };
        }
        if open {
            self.details(ui, r, big);
        }
    }

    fn details(&mut self, ui: &mut Ui, r: &Row, big: bool) {
        let pal = pal(ui);
        egui::Frame::none().inner_margin(Margin { left: INDENT, right: 14.0, top: 0.0, bottom: 12.0 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match catalog::find(&r.key) {
                Some(e) => {
                    if report::name_is_a_claim(&self.state, &r.key) {
                        ui.label(RichText::new("Its file has no verified publisher. An app with this file name usually is:").color(pal.amber));
                    }
                    // Rows above usual already say it in their note.
                    if !big || !r.note.contains(&e.what) {
                        ui.label(pal.body(&e.what));
                    }
                    ui.label(pal.soft(&format!("Made by {}. Normal to use a lot: {}", e.maker, lower_first(&e.busy))));
                }
                None => {
                    ui.label(pal.soft("Nobody has described this app yet."));
                    if ui.button("Describe this app").on_hover_text("Copies a template for the public list. It holds the file name, never your folders.").clicked() {
                        let label = self.store.seen.get(&r.key).map_or(String::new(), |s| s.label.clone());
                        ui.output_mut(|o| o.copied_text = catalog::template(&r.key, &label));
                        self.say(Ok(()), "Copied. Fill in the empty lines and share it on the project page, linked in Settings.");
                    }
                }
            }
            let t = now();
            let mut procs: Vec<_> = self.state.procs.iter().filter(|p| p.key == r.key).collect();
            let by = self.only.unwrap_or(MEM);
            procs.sort_by(|a, b| b.usage[by].total_cmp(&a.usage[by]));
            if procs.is_empty() {
                ui.label(pal.soft("Not running now."));
            }
            for (i, p) in procs.iter().enumerate().take(if self.all_parts { usize::MAX } else { 12 }) {
                ui.add_space(6.0);
                let services = if p.services.is_empty() { String::new() } else { format!(" ({})", p.services.join(", ")) };
                ui.label(RichText::new(format!("{}{services}, process {}", p.name, p.pid)).size(13.0).color(pal.text));
                ui.label(pal.soft(&report::proc_line(p, t)));
                // The same file is written once.
                if !procs[..i].iter().any(|q| q.path == p.path) {
                    ui.horizontal(|ui| {
                        if p.path.is_empty() {
                            ui.label(pal.soft("Part of Windows, without a file of its own."));
                        } else {
                            if ui.button("Show me").clicked() {
                                shell::show_file(&p.path);
                            }
                            ui.add(egui::Label::new(pal.soft(&p.path)).truncate());
                        }
                    });
                }
            }
            let more = procs.len().saturating_sub(12);
            if more > 0 && !self.all_parts {
                ui.add_space(6.0);
                if ui.button(format!("Show {more} more")).clicked() {
                    self.all_parts = true;
                }
            }
        });
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        card(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
                let mut on = self.startup;
                if switch(ui, &mut on, "Start with Windows") {
                    self.set_startup(on);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(p.body("Start with Windows")));
            });
        });
        footer(ui, "Usual can only learn while it runs.");

        heading(ui, "\"It's fine\" answers");
        card(ui, |ui| {
            let n = self.store.answers().len();
            ui.label(p.body(&match n { 0 => "None yet.".into(), 1 => "1 question is silenced.".into(), n => format!("{n} questions are silenced.") }));
            if n > 0 {
                ui.add_space(4.0);
                if ui.button("Take back the last one").clicked() {
                    let r = self.store.unanswer().map(|_| ()).map_err(|e| e.to_string());
                    self.say(r, "Taken back.");
                    self.recount();
                }
            }
        });

        heading(ui, "What it remembers");
        card(ui, |ui| {
            ui.label(p.body("App names, file locations and numbers. Use by the minute for up to 2 days, a summary for 14 days, the names of apps for 90 days after they last ran, whether a program has a publisher for as long as it is installed, and your answers until you delete them."));
            ui.add_space(6.0);
            if self.working.is_some() {
                ui.add(egui::Spinner::new());
            } else if self.confirm_delete {
                ui.label(RichText::new("Delete everything it learned? This cannot be undone.").color(p.amber));
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        self.confirm_delete = false;
                        let (tx, rx) = std::sync::mpsc::channel();
                        let dir = self.dir.clone();
                        std::thread::spawn(move || tx.send(recorder::clear(&dir)));
                        self.working = Some(rx);
                    }
                    if ui.button("Keep it").clicked() {
                        self.confirm_delete = false;
                    }
                });
            } else if ui.button("Delete history").clicked() {
                self.confirm_delete = true;
            }
        });
        footer(ui, "No window titles, no commands, no internet addresses. It stays on this PC.");

        heading(ui, "Need to close something?");
        card(ui, |ui| {
            ui.label(p.body("Usual only shows and explains. Close apps from their own menu or in Task Manager."));
            ui.add_space(4.0);
            if ui.button("Open Task Manager").clicked() {
                shell::open_task_manager();
            }
        });

        heading(ui, "About");
        card(ui, |ui| {
            ui.label(p.body(&format!("Usual {}. Free and open source. It never connects to the internet, so it cannot update itself.", env!("CARGO_PKG_VERSION"))));
            ui.horizontal(|ui| {
                if ui.link("Project on GitHub").on_hover_text("Opens github.com in your browser").clicked() {
                    shell::open_page("https://github.com/apmlabsdev/usual");
                }
                if ui.link("Made by APM Labs").on_hover_text("Opens apmlabs.dev in your browser").clicked() {
                    shell::open_page("https://apmlabs.dev/");
                }
            });
        });
        ui.add_space(16.0);
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match (c.next(), s.chars().nth(1)) {
        (Some(a), Some(b)) if !b.is_uppercase() => a.to_lowercase().chain(c).collect(),
        _ => s.into(),
    }
}

fn heading(ui: &mut Ui, s: &str) {
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(pal(ui).title(s, 15.0));
    });
    ui.add_space(6.0);
}
/// Small text under a group.
fn footer(ui: &mut Ui, s: &str) {
    ui.add_space(3.0);
    egui::Frame::none().inner_margin(Margin::symmetric(4.0, 0.0)).show(ui, |ui| ui.label(pal(ui).soft(s)));
}
fn main_button(ui: &mut Ui, s: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(s).color(Color32::WHITE)).fill(FILL))
}
/// A rounded sheet that holds rows.
fn group(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::none().fill(pal(ui).card).rounding(ROUND).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
        ui.scope(|ui| {
            add(ui);
            ui.spacing_mut().item_spacing.y = gap;
        });
    });
}
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    egui::Frame::none().fill(pal(ui).card).rounding(ROUND).inner_margin(Margin::symmetric(14.0, 11.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}
fn separator(ui: &mut Ui, from: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.min.x + from..=r.max.x, r.center().y, Stroke::new(1.0f32, pal(ui).line));
}

/// One of a few, side by side. True when the choice changed.
fn choice<T: Copy + PartialEq>(ui: &mut Ui, now: &mut T, all: &[(T, &str)]) -> bool {
    let p = pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, p.track);
    let mut changed = false;
    let w = (rect.width() - 4.0) / all.len() as f32;
    for (i, (value, text)) in all.iter().enumerate() {
        let r = Rect::from_min_size(rect.min + vec2(2.0 + w * i as f32, 2.0), vec2(w, 28.0));
        let hit = ui.interact(r, ui.id().with(("choice", text)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if hit.clicked() && *now != *value {
            *now = *value;
            changed = true;
        }
        let on = *now == *value;
        hit.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *text));
        if on {
            let shadow = egui::Shadow { offset: vec2(0.0, 1.0), blur: 3.0, spread: 0.0, color: Color32::from_black_alpha(40) };
            ui.painter().add(shadow.as_shape(r, 6.5));
            ui.painter().rect_filled(r, 6.5, p.knob);
        }
        if hit.has_focus() {
            ui.painter().rect_stroke(r, 6.5, Stroke::new(2.0f32, p.blue));
        }
        let font = if on { semi(13.0) } else { FontId::proportional(13.0) };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, text, font, p.text);
    }
    ui.add_space(4.0);
    changed
}

/// True when it was switched.
fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> bool {
    let p = pal(ui);
    let (r, hit) = ui.allocate_exact_size(vec2(42.0, 25.0), Sense::click());
    if hit.clicked() {
        *on = !*on;
    }
    hit.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, name));
    let at = ui.ctx().animate_bool_responsive(hit.id, *on);
    ui.painter().rect_filled(r, 12.5, if *on { GREEN } else { rgb(0x8E8E93) });
    ui.painter().circle_filled(pos2(egui::lerp(r.min.x + 12.5..=r.max.x - 12.5, at), r.center().y), 10.5, Color32::WHITE);
    if hit.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 14.5, Stroke::new(2.0f32, p.blue));
    }
    hit.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn look(ctx: &egui::Context) {
    // The font Windows itself uses, when it is there.
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut f = egui::FontDefinitions::default();
    let mut names = f.families[&FontFamily::Proportional].clone();
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe semibold", "seguisb.ttf")] {
        if let Ok(b) = std::fs::read(format!("{win}\\Fonts\\{file}")) {
            f.font_data.insert(name.into(), egui::FontData::from_owned(b));
            names.insert(0, name.into());
        }
        let family = if name == "segoe" { FontFamily::Proportional } else { FontFamily::Name("semi".into()) };
        f.families.insert(family, names.clone());
    }
    ctx.set_fonts(f);
    ctx.set_theme(egui::ThemePreference::System);
    for (theme, p) in [(egui::Theme::Light, LIGHT), (egui::Theme::Dark, DARK)] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
            s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
            s.spacing.button_padding = vec2(12.0, 5.0);
            s.spacing.item_spacing = vec2(8.0, 4.0);
            let v = &mut s.visuals;
            v.panel_fill = p.bg;
            v.window_fill = p.card;
            v.extreme_bg_color = p.track; // the search field
            v.hyperlink_color = p.blue;
            v.selection.bg_fill = p.blue.gamma_multiply(0.35);
            v.selection.stroke = Stroke::new(2.0f32, p.blue);
            v.widgets.noninteractive.fg_stroke = Stroke::new(1.0f32, p.text);
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
                w.weak_bg_fill = p.track;
                w.bg_fill = p.track;
                w.bg_stroke = Stroke::NONE;
                w.fg_stroke = Stroke::new(1.0f32, p.text);
                w.rounding = Rounding::same(7.0);
                w.expansion = 0.0;
            }
            v.widgets.hovered.weak_bg_fill = p.track.lerp_to_gamma(p.soft, 0.25);
            // Also what has the keyboard focus.
            v.widgets.active.bg_stroke = Stroke::new(2.0f32, p.blue);
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, v: &egui::Visuals) -> [f32; 4] {
        v.panel_fill.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.checked.is_none_or(|t| t.elapsed() >= recorder::EVERY) {
            self.refresh();
        }
        if let Some(r) = self.working.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.working = None;
            self.loaded_minute = -1;
            self.refresh();
            self.say(r, "Deleted. It starts learning again from now.");
        }
        ctx.request_repaint_after(Duration::from_millis(if self.working.is_some() { 100 } else { 1000 }));
        if self.message.as_ref().is_some_and(|m| m.1.elapsed() > Duration::from_secs(6)) {
            self.message = None;
        }
        if let Some((m, _)) = &self.message {
            egui::Area::new("message".into()).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -18.0)).show(ctx, |ui| {
                let p = pal(ui);
                let shadow = egui::Shadow { offset: vec2(0.0, 3.0), blur: 14.0, spread: 0.0, color: Color32::from_black_alpha(60) };
                egui::Frame::none().fill(p.knob).rounding(ROUND).shadow(shadow).inner_margin(Margin::symmetric(16.0, 10.0)).show(ui, |ui| ui.label(p.body(m)));
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill).inner_margin(Margin { left: 20.0, right: 8.0, top: 14.0, bottom: 0.0 })).show(ctx, |ui| {
            let page = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                egui::Frame::none().inner_margin(Margin { right: 12.0, ..Margin::ZERO }).show(ui, |ui| add(ui));
            };
            page(ui, &mut |ui| self.header(ui));
            egui::ScrollArea::vertical().id_salt(self.page == Page::Main).auto_shrink([false, false]).show(ui, |ui| {
                page(ui, &mut |ui| match self.page {
                    Page::Main => self.main_page(ui),
                    Page::Settings => self.settings_page(ui),
                });
            });
        });
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        let _ = std::fs::remove_file(self.dir.join(ask::WATCHING));
    }
}

pub const TITLE: &str = "Usual";

pub fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(TITLE).with_inner_size([680.0, 760.0]).with_min_inner_size([460.0, 400.0])
            .with_icon(egui::IconData { rgba: crate::icon::rgba(64, false), width: 64, height: 64 }),
        ..Default::default()
    }
}

/// Opens the window, or brings the open one to the front.
pub fn run() {
    let Some(_only) = shell::only_one("window") else {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
        unsafe {
            let h = FindWindowW(std::ptr::null(), crate::win::wide(TITLE).as_ptr());
            if !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
        }
        return;
    };
    let _ = eframe::run_native("usual", options(), Box::new(|cc| Ok(Box::new(App::new(cc)))));
}
