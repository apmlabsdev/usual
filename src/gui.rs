//! The window. A separate, short-lived process: it reads the files the recorder writes.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, pos2, vec2, Align, Color32, FontFamily, FontId, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke, Ui,
    ViewportCommand,
};

use crate::advice::size;
use crate::history::{self, Now, Settings, Store, ThemeChoice, ALL, CPU, DAY, GPU, IO, MEM, VMEM};
use crate::os::{self, shell};
use crate::recorder::{self, ask};
use crate::report::{self, Report, Row};
use crate::usual::{self, limits, Base, Range, Summary};
use crate::{catalog, now};

/// Colours for the light and the dark look.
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

pub fn start_recorder() {
    shell::sync_startup_path();
    let dir = crate::data_dir();
    if shell::is_running("recorder") {
        // Hand off cleanly if an older version's recorder is still running, saving its history first.
        let older = Store::read_now(&dir)
            .is_some_and(|n| n.t > 0 && history::is_older_version(&n.version, env!("CARGO_PKG_VERSION")));
        if !older {
            return;
        }
        let _ = recorder::leave(&dir, ask::STOP);
        for _ in 0..40 {
            if !shell::is_running("recorder") {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if !shell::is_running("recorder") {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe.with_file_name(os::APP_BIN)).arg("--background").spawn();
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
    base: HashMap<String, Base>,
    summary: Summary,
    page: Page,
    open: Option<String>,
    /// Selected metric inside the expanded app's sparkline chart.
    chart_metric: usize,
    /// App row to scroll to on the next frame (after a notification click).
    scroll_to: Option<String>,
    find: String,
    focus_find: bool,
    all_parts: bool,
    settings: Settings,
    startup: bool,
    startup_entries: Vec<os::StartupEntry>,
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
        let dir = crate::data_dir();
        let settings = Settings::load(&dir);
        look(&cc.egui_ctx, settings.theme);
        let mut a = App {
            dir,
            settings,
            store: Store::default(),
            state: Now::default(),
            range: Range::Now,
            only: None,
            report: Report::default(),
            base: HashMap::new(),
            summary: Summary::default(),
            page: Page::Main,
            open: None,
            chart_metric: CPU,
            scroll_to: None,
            find: String::new(),
            focus_find: false,
            all_parts: false,
            startup: shell::starts_with_os(),
            startup_entries: os::startup::list(),
            confirm_delete: false,
            message: None,
            working: None,
            checked: None,
            loaded_minute: -1,
            icons: HashMap::new(),
        };
        a.refresh();
        a
    }

    fn has_gpu(&self) -> bool {
        self.state.gpu_available
            || self.state.total[GPU] > 0.0
            || self.state.total[VMEM] > 0.0
            || self.state.vmem_total > 0.0
    }

    /// Every 5 seconds: the latest reading. Once a minute: the history.
    fn refresh(&mut self) {
        self.checked = Some(Instant::now());
        let _ = recorder::leave(&self.dir, ask::WATCHING);
        let t = now();
        self.state = Store::read_now(&self.dir).unwrap_or_default();
        if t / 60 != self.loaded_minute {
            self.store = Store::load(self.dir.clone(), os::system::local_offset(), t);
            self.loaded_minute = t / 60;
        }
        self.recount();
    }

    fn recount(&mut self) {
        let t = now();
        self.base = usual::usual(&self.store, t);
        self.summary = usual::today_summary(&self.store, t);
        self.report = report::report(&self.store, &self.state, self.range, self.only, t);
    }

    /// Opens the main page on one app's details, e.g. after a notification is clicked.
    fn show_app(&mut self, key: &str) {
        self.page = Page::Main;
        // The notice was about right now, so show the list that contains it.
        self.range = Range::Now;
        self.only = None;
        self.find.clear();
        self.refresh();
        let row = self.report.unusual.iter().chain(self.report.rest.iter()).find(|r| r.key == key).cloned();
        if let Some(r) = row {
            self.open = Some(key.to_string());
            self.chart_metric = self.default_chart_metric(&r);
            self.scroll_to = Some(key.to_string());
        } else {
            self.open = None;
            self.scroll_to = None;
        }
    }

    fn say(&mut self, r: Result<(), String>, ok: &str) {
        let text = match r {
            Ok(()) => ok.to_string(),
            Err(e) => format!("That did not work: {e}"),
        };
        self.message = Some((text, Instant::now()));
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.dir) {
            self.say(Err(e.to_string()), "");
        }
    }

    fn set_startup(&mut self, on: bool) {
        let r = shell::set_starts_with_os(on);
        self.startup = shell::starts_with_os();
        self.settings.asked_startup = true;
        self.save_settings();
        let ok = if on {
            format!("Usual will {}.", os::STARTUP_LABEL.to_lowercase())
        } else {
            format!("Usual will not {}.", os::STARTUP_LABEL.to_lowercase())
        };
        self.say(r, &ok);
    }

    /// Picks the most interesting default metric for an expanded app's chart.
    fn default_chart_metric(&self, r: &Row) -> usize {
        if let Some(w) = r.what.or(self.only) {
            return w;
        }
        let mut totals = [0f32; 5];
        for p in self.state.procs.iter().filter(|p| p.key == r.key) {
            for i in ALL {
                totals[i] += p.usage[i];
            }
        }
        ALL.into_iter()
            .filter(|&i| self.has_gpu() || (i != GPU && i != VMEM))
            .max_by(|&a, &b| (totals[a] / limits::FLOOR[a]).total_cmp(&(totals[b] / limits::FLOOR[b])))
            .unwrap_or(CPU)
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
            ui.label(p.title(&format!("{}?", os::STARTUP_LABEL), 14.0));
            ui.label(p.soft("It can only learn what is usual while it runs. It stays quietly in the background and never connects to the internet."));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if main_button(ui, os::STARTUP_LABEL).clicked() {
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
        let gpu = self.has_gpu();
        let kinds: Vec<(Option<usize>, &str)> = if gpu {
            vec![
                (None, "All"),
                (Some(CPU), "Processor"),
                (Some(MEM), "Memory"),
                (Some(IO), "Files"),
                (Some(GPU), "Graphics"),
                (Some(VMEM), "Video"),
            ]
        } else {
            vec![(None, "All"), (Some(CPU), "Processor"), (Some(MEM), "Memory"), (Some(IO), "Files")]
        };
        if choice(ui, &mut self.range, &ranges) | choice(ui, &mut self.only, &kinds) {
            self.recount();
        }
        ui.add_space(8.0);
        self.whole_pc(ui);

        if !self.report.detail.is_empty() {
            ui.add_space(8.0);
            ui.label(p.soft(&self.report.detail));
            if self.summary.days_learned < limits::DAYS {
                self.learning_progress(ui);
            }
        }
        self.today_strip(ui);

        let unusual = self.report.unusual.clone();
        if !unusual.is_empty() {
            heading(ui, if self.only.is_some() { "Above usual" } else { "Not as usual" });
            self.rows(ui, &unusual, true);
        }
        self.worth_a_look(ui);

        let rest = self.report.rest.clone();
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
            let l = ui.add(
                egui::TextEdit::singleline(&mut self.find)
                    .hint_text("Find an app")
                    .desired_width(150.0)
                    .margin(Margin::symmetric(9.0, 5.0)),
            );
            l.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Find an app"));
            if self.focus_find {
                l.request_focus();
                self.focus_find = false;
            }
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
        let shown: Vec<Row> = rest
            .iter()
            .filter(|r| {
                find.is_empty()
                    || r.name.to_lowercase().contains(&find)
                    || r.key.contains(&find)
                    || self.state.procs.iter().any(|p| p.key == r.key && p.name.to_lowercase().contains(&find))
            })
            .cloned()
            .collect();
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

    fn learning_progress(&self, ui: &mut Ui) {
        let p = pal(ui);
        ui.add_space(4.0);
        let frac = ((self.summary.days_learned as f32 + (self.summary.minutes_today as f32 / 120.0).min(0.9))
            / limits::DAYS as f32)
            .clamp(0.05, 1.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
        ui.painter().rect_filled(bar, 2.5, p.track);
        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac, 5.0)), 2.5, FILL);
        if self.summary.total_hours_learned >= 0.5 {
            ui.add_space(2.0);
            ui.label(RichText::new(format!("{:.1} hours measured so far.", self.summary.total_hours_learned)).size(12.0).color(p.soft));
        }
    }

    /// Compact daily comparison strip when 3+ days are learned and apps shifted today.
    fn today_strip(&mut self, ui: &mut Ui) {
        if self.only.is_some() || self.summary.days_learned < limits::DAYS || self.summary.shifts.is_empty() {
            return;
        }
        if self.range != Range::Day && self.report.unusual.is_empty() {
            // Keep the calm "Nothing unusual found" view clean unless looking at 24h or when shifts are notable.
            return;
        }
        let p = pal(ui);
        let top: Vec<String> = self
            .summary
            .shifts
            .iter()
            .take(2)
            .map(|s| format!("{} ({:.1}× usual {})", report::app_name(&self.store, &s.key), s.ratio, report::metric_name(s.what).to_lowercase()))
            .collect();
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(p.title("Today vs. earlier days:", 13.0));
                ui.label(p.soft(&top.join(" · ")));
            });
        });
    }

    /// Interactive whole-PC gauge tiles; clicking one filters the list by that metric.
    fn whole_pc(&mut self, ui: &mut Ui) {
        if self.state.t == 0 {
            return;
        }
        let p = pal(ui);
        let (u, all, card_mem) = (self.state.total, self.state.mem_total, self.state.vmem_total);
        let of = |total: f32| if total > 0.0 { format!("of {}", size(total)) } else { String::new() };
        let part = |v: f32, total: f32| if total > 0.0 { v / total } else { 0.0 };
        let io_val = if u[IO] >= 1.0 { format!("{:.0} MB/s", u[IO]) } else { "0 MB/s".into() };
        let mut tiles = vec![
            (CPU, "Processor", format!("{:.0}%", u[CPU]), String::new(), u[CPU] / 100.0),
            (MEM, "Memory", size(u[MEM]), of(all), part(u[MEM], all)),
            (IO, "Files", io_val, String::new(), (u[IO] / 200.0).clamp(0.0, 1.0)),
        ];
        if self.has_gpu() {
            tiles.push((GPU, "Graphics", format!("{:.0}%", u[GPU]), String::new(), u[GPU] / 100.0));
            tiles.push((VMEM, "Video mem", size(u[VMEM]), of(card_mem), part(u[VMEM], card_mem)));
        }
        let mut clicked_metric = None;
        let cols = tiles.len();
        ui.columns(cols, |c| {
            for (ui, (metric, name, value, of, full)) in c.iter_mut().zip(tiles) {
                let active = self.only == Some(metric);
                let stroke = if active { Stroke::new(1.5f32, p.blue) } else { Stroke::NONE };
                let resp = egui::Frame::none()
                    .fill(p.card)
                    .stroke(stroke)
                    .rounding(ROUND)
                    .inner_margin(Margin::symmetric(9.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(RichText::new(name).size(12.0).color(if active { p.blue } else { p.soft })).truncate());
                        ui.add(egui::Label::new(p.title(&value, if cols >= 5 { 16.0 } else { 18.0 })).truncate());
                        ui.add(egui::Label::new(RichText::new(if of.is_empty() { " " } else { &of }).size(12.0).color(p.soft)).truncate());
                        ui.add_space(5.0);
                        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                        ui.painter().rect_filled(bar, 2.0, p.track);
                        let w = bar.width() * full.clamp(0.0, 1.0);
                        if w >= 1.0 {
                            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(w, 4.0)), 2.0, FILL);
                        }
                    })
                    .response;
                let hit = ui
                    .interact(resp.rect, ui.id().with(("gauge", metric)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if active { "Click to show all" } else { "Click to filter by this" });
                if hit.clicked() {
                    clicked_metric = Some(metric);
                }
            }
        });
        if let Some(m) = clicked_metric {
            self.only = if self.only == Some(m) { None } else { Some(m) };
            self.recount();
        }
        if report::is_old(&self.state, now()) {
            ui.label(p.soft("The whole computer at the last reading."));
        } else if self.range != Range::Now {
            ui.label(p.soft("The whole computer right now."));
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
                    ui.label(p.soft(&l.advice.todo));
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
            if open {
                self.open = None;
            } else {
                self.open = Some(r.key.clone());
                self.chart_metric = self.default_chart_metric(r);
            }
        }
        if open {
            self.details(ui, r, big);
        }
        if self.scroll_to.as_deref() == Some(r.key.as_str()) {
            hit.scroll_to_me(Some(egui::Align::Center));
            self.scroll_to = None;
        }
    }

    /// Inline minute-by-minute usage timeline with a dashed "usual" reference line.
    fn chart(&mut self, ui: &mut Ui, key: &str) {
        let p = pal(ui);
        let t = now();
        let metrics: Vec<(usize, &str)> = if self.has_gpu() {
            vec![(CPU, "CPU"), (MEM, "Memory"), (IO, "Files"), (GPU, "Graphics"), (VMEM, "Video")]
        } else {
            vec![(CPU, "CPU"), (MEM, "Memory"), (IO, "Files")]
        };
        if !metrics.iter().any(|(m, _)| *m == self.chart_metric) {
            self.chart_metric = CPU;
        }
        let pts = usual::series(&self.store, key, self.chart_metric, self.range, t);
        if pts.len() < 2 {
            return;
        }
        let what = self.chart_metric;
        let base = self.base.get(key);
        let usual_p50 = base.filter(|b| b.p90[what].is_finite()).map(|b| b.p50[what]);
        let usual_p90 = base.filter(|b| b.p90[what].is_finite()).map(|b| b.p90[what]);
        let threshold = usual_p90.map(|v| (v * limits::TIMES_USUAL).max(limits::FLOOR[what]));

        let mut max_v = pts.iter().map(|(_, v)| *v).fold(0.0f32, f32::max);
        if let Some(u) = usual_p90 {
            max_v = max_v.max(u * 1.2);
        }
        let ceiling = max_v.max(limits::FLOOR[what] * 0.5).max(1.0) * 1.15;
        let t_min = pts.first().unwrap().0;
        let t_max = pts.last().unwrap().0.max(t_min + 60);

        ui.add_space(6.0);
        egui::Frame::none()
            .fill(p.bg)
            .rounding(8.0)
            .inner_margin(Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
                let to_pos = |ts: i64, val: f32| {
                    let x = rect.left() + ((ts - t_min) as f32 / (t_max - t_min) as f32) * rect.width();
                    let y = rect.bottom() - (val / ceiling).clamp(0.0, 1.0) * rect.height();
                    pos2(x, y)
                };

                // Shaded normal band (0..p90) and dashed "usual" line (p50).
                if let Some(p90) = usual_p90 {
                    let y90 = rect.bottom() - (p90 / ceiling).clamp(0.0, 1.0) * rect.height();
                    let band = Rect::from_min_max(pos2(rect.left(), y90), rect.max);
                    ui.painter().rect_filled(band, 2.0, p.blue.gamma_multiply(0.08));
                }
                if let Some(p50) = usual_p50 {
                    let y50 = rect.bottom() - (p50 / ceiling).clamp(0.0, 1.0) * rect.height();
                    let mut x = rect.left();
                    while x < rect.right() {
                        let x2 = (x + 5.0).min(rect.right());
                        ui.painter().line_segment([pos2(x, y50), pos2(x2, y50)], Stroke::new(1.0f32, p.soft.gamma_multiply(0.75)));
                        x += 9.0;
                    }
                    ui.painter().text(
                        pos2(rect.left() + 2.0, (y50 - 3.0).max(rect.top() + 10.0)),
                        egui::Align2::LEFT_BOTTOM,
                        "usual",
                        FontId::proportional(10.5),
                        p.soft,
                    );
                }

                // Series curve: blue normally, amber when above the unusual limit.
                for w in pts.windows(2) {
                    let a = to_pos(w[0].0, w[0].1);
                    let b = to_pos(w[1].0, w[1].1);
                    let hot = threshold.is_some_and(|lim| w[0].1 > lim || w[1].1 > lim);
                    let color = if hot { p.amber } else { p.blue };
                    ui.painter().line_segment([a, b], Stroke::new(2.0f32, color));
                }

                // Hover crosshair + readout.
                let mut readout = format!(
                    "{}–{} · peak {}",
                    report::clock(t_min, self.store.offset),
                    report::clock(t_max, self.store.offset),
                    report::amount(what, max_v)
                );
                if let Some(hover) = resp.hover_pos() {
                    if rect.contains(hover) {
                        let frac = ((hover.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                        let target_t = t_min + (frac * (t_max - t_min) as f32) as i64;
                        if let Some(&(ts, val)) = pts.iter().min_by_key(|(pt, _)| (pt - target_t).abs()) {
                            let pt = to_pos(ts, val);
                            ui.painter().line_segment([pos2(pt.x, rect.top()), pos2(pt.x, rect.bottom())], Stroke::new(1.0f32, p.line));
                            ui.painter().circle_filled(pt, 3.5, p.blue);
                            readout = format!("{} · {}", report::clock(ts, self.store.offset), report::amount(what, val));
                        }
                    }
                }

                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    for (m, label) in metrics {
                        let sel = self.chart_metric == m;
                        let text = if sel {
                            RichText::new(label).font(semi(11.5)).color(p.blue)
                        } else {
                            RichText::new(label).size(11.5).color(p.soft)
                        };
                        if ui.add(egui::Label::new(text).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            self.chart_metric = m;
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(readout).size(11.5).color(p.soft));
                    });
                });
            });
    }

    /// 14 small bars, one per saved day, for the chart's current metric.
    fn daily_bars(&self, ui: &mut Ui, key: &str) {
        let p = pal(ui);
        let what = self.chart_metric;
        let days = usual::daily(&self.store, key, what, now());
        if days.iter().all(|(_, v)| v.is_none()) {
            return;
        }
        ui.add_space(4.0);
        egui::Frame::none()
            .fill(p.bg)
            .rounding(8.0)
            .inner_margin(Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                let max = days
                    .iter()
                    .filter_map(|(_, v)| *v)
                    .fold(0.0f32, f32::max)
                    .max(limits::FLOOR[what] * 0.5)
                    .max(1.0);
                let gap = if rect.width() < 160.0 { 1.0 } else { 3.0 };
                let w = ((rect.width() - gap * (days.len() as f32 - 1.0)) / days.len() as f32).max(1.0);
                let hovered = resp.hover_pos().and_then(|pos| {
                    if !rect.contains(pos) {
                        return None;
                    }
                    let i = ((pos.x - rect.left()) / (w + gap)).floor().max(0.0) as usize;
                    (i < days.len()).then_some(i)
                });
                for (i, (_, v)) in days.iter().enumerate() {
                    let x = rect.left() + i as f32 * (w + gap);
                    let today = i + 1 == days.len();
                    match v {
                        Some(v) => {
                            let h = ((v / max).clamp(0.0, 1.0) * rect.height()).max(2.0);
                            let color = if hovered == Some(i) || today { p.blue } else { p.blue.gamma_multiply(0.45) };
                            let bar = Rect::from_min_max(pos2(x, rect.bottom() - h), pos2(x + w, rect.bottom()));
                            ui.painter().rect_filled(bar, 2.0, color);
                        }
                        None => {
                            let bar = Rect::from_min_max(pos2(x, rect.bottom() - 2.0), pos2(x + w, rect.bottom()));
                            ui.painter().rect_filled(bar, 1.0, p.track);
                        }
                    }
                }
                let caption = match hovered {
                    Some(i) => {
                        let ago = days.len() - 1 - i;
                        let when = match ago {
                            0 => "Today".to_string(),
                            1 => "Yesterday".to_string(),
                            n => format!("{n} days ago"),
                        };
                        match days[i].1 {
                            Some(v) => format!("{when} · {}", report::amount(what, v)),
                            None => format!("{when} · no data"),
                        }
                    }
                    None => "Each day's usual level, last 14 days".into(),
                };
                ui.add_space(2.0);
                ui.label(RichText::new(caption).size(11.5).color(p.soft));
            });
    }

    fn details(&mut self, ui: &mut Ui, r: &Row, big: bool) {
        let pal = pal(ui);
        let t = now();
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
            if let Some(b) = self.base.get(&r.key) {
                ui.add_space(2.0);
                ui.label(pal.soft(&format!(
                    "Usually {}, {} (learned from {} days).",
                    report::amount(CPU, b.p50[CPU]),
                    report::amount(MEM, b.p50[MEM]),
                    b.days
                )));
            }
            self.chart(ui, &r.key);
            self.daily_bars(ui, &r.key);

            let is_muted = self.store.is_muted(&r.key, t);
            if big || is_muted {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if is_muted {
                        if ui.button("Unmute alerts").clicked() {
                            let res = self.store.unmute(&r.key, t).map(|_| ()).map_err(|e| e.to_string());
                            self.say(res, "Usual will watch this app again.");
                            self.recount();
                        }
                    } else {
                        if ui.button("Snooze 24h").on_hover_text("Hide \"above usual\" for this app for 24 hours").clicked() {
                            let res = self.store.mute(&r.key, t + DAY, t).map_err(|e| e.to_string());
                            self.say(res, "Snoozed for 24 hours. Manage in Settings.");
                            self.recount();
                        }
                        if ui.button("Ignore above usual").on_hover_text("Never highlight this app as above usual").clicked() {
                            let res = self.store.mute(&r.key, 0, t).map_err(|e| e.to_string());
                            self.say(res, "Muted. You can unmute it in Settings.");
                            self.recount();
                        }
                    }
                });
            }

            let mut procs: Vec<_> = self.state.procs.iter().filter(|p| p.key == r.key).collect();
            let by = self.only.unwrap_or(MEM);
            procs.sort_by(|a, b| b.usage[by].total_cmp(&a.usage[by]));
            if procs.is_empty() {
                ui.add_space(4.0);
                ui.label(pal.soft("Not running now."));
            }
            let mut opened_process = None;
            for (i, p) in procs.iter().enumerate().take(if self.all_parts { usize::MAX } else { 12 }) {
                ui.add_space(6.0);
                let services = if p.services.is_empty() { String::new() } else { format!(" ({})", p.services.join(", ")) };
                ui.label(RichText::new(format!("{}{services}, process {}", p.name, p.pid)).size(13.0).color(pal.text));
                ui.label(pal.soft(&report::proc_line(p, t)));
                ui.horizontal(|ui| {
                    if ui
                        .button(format!("In {}", os::TASK_MANAGER_NAME))
                        .on_hover_text(format!("Open {} and copy this process id", os::TASK_MANAGER_NAME))
                        .clicked()
                    {
                        shell::open_process(p.pid);
                        ui.output_mut(|o| o.copied_text = p.pid.to_string());
                        opened_process = Some(p.pid);
                    }
                    // The same file is written once.
                    if !procs[..i].iter().any(|q| q.path == p.path) {
                        if p.path.is_empty() {
                            ui.label(pal.soft(&format!("Part of {}, without a file of its own.", os::OS_NAME)));
                        } else {
                            if ui.button("Show file").on_hover_text("Open its folder").clicked() {
                                shell::show_file(&p.path);
                            }
                            ui.add(egui::Label::new(pal.soft(&p.path)).truncate());
                        }
                    }
                });
            }
            let more = procs.len().saturating_sub(12);
            if more > 0 && !self.all_parts {
                ui.add_space(6.0);
                if ui.button(format!("Show {more} more")).clicked() {
                    self.all_parts = true;
                }
            }
            if let Some(pid) = opened_process {
                self.say(Ok(()), &format!("{} is open. Process {pid} was copied to the clipboard.", os::TASK_MANAGER_NAME));
            }
        });
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let t = now();
        card(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
                let mut on = self.startup;
                if switch(ui, &mut on, os::STARTUP_LABEL) {
                    self.set_startup(on);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(p.body(os::STARTUP_LABEL)));
            });
        });
        footer(ui, "Usual can only learn while it runs.");

        heading(ui, "Appearance");
        let themes = [(ThemeChoice::System, "System"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")];
        if choice(ui, &mut self.settings.theme, &themes) {
            apply_theme(ui.ctx(), self.settings.theme);
            self.save_settings();
        }

        heading(ui, "Notifications");
        card(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), Layout::right_to_left(Align::Center), |ui| {
                let mut on = self.settings.notify;
                if switch(ui, &mut on, "Notify when something stays unusual") {
                    self.settings.notify = on;
                    self.save_settings();
                    self.say(Ok(()), if on { "Notifications turned on." } else { "Notifications turned off." });
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(p.body("Notify when something stays unusual")));
            });
        });
        footer(ui, "At most one notice per app every 4 hours. Off by default.");

        heading(ui, "Starts with the computer");
        let entries = self.startup_entries.clone();
        card(ui, |ui| {
            if entries.is_empty() {
                ui.label(p.body("None found."));
            } else {
                for (i, e) in entries.iter().enumerate() {
                    if i > 0 {
                        separator(ui, 0.0);
                    }
                    let note = report::startup_note(&self.base, &self.state, e);
                    let scope = if e.scope == "you" { "your account" } else { "all users" };
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
                        if !note.is_empty() {
                            ui.add(egui::Label::new(p.soft(&note)).truncate());
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = ui.add(egui::Label::new(p.body(&e.name)).truncate());
                            if !e.path.is_empty() {
                                name.on_hover_text(&e.path);
                            }
                            ui.add(egui::Label::new(p.soft(scope)).truncate());
                        });
                    });
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button(format!("Open {}", os::STARTUP_SETTINGS_NAME)).clicked() {
                shell::open_startup_settings();
            }
        });
        footer(ui, "Usual only shows these. Turn them off or on in the system's startup settings.");

        heading(ui, "Snoozed and muted apps");
        let mutes = self.store.mutes(t);
        card(ui, |ui| {
            if mutes.is_empty() {
                ui.label(p.body("None."));
            } else {
                for (i, m) in mutes.iter().enumerate() {
                    if i > 0 {
                        separator(ui, 0.0);
                    }
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Unmute").clicked() {
                            let r = self.store.unmute(&m.key, t).map(|_| ()).map_err(|e| e.to_string());
                            self.say(r, "Unmuted.");
                            self.recount();
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let name = report::app_name(&self.store, &m.key);
                            let when = if m.until == 0 {
                                "muted".into()
                            } else {
                                format!("for {}", report::ago((m.until - t).max(0)))
                            };
                            ui.label(p.body(&name));
                            ui.label(p.soft(&when));
                        });
                    });
                }
            }
        });

        heading(ui, "\"It's fine\" answers");
        let answers = self.store.answers();
        card(ui, |ui| {
            if answers.is_empty() {
                ui.label(p.body("None yet."));
            } else {
                for (i, a) in answers.iter().enumerate() {
                    if i > 0 {
                        separator(ui, 0.0);
                    }
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Ask again").clicked() {
                            let r = self.store.unanswer_one(&a.about, &a.reason).map(|_| ()).map_err(|e| e.to_string());
                            self.say(r, "Taken back.");
                            self.recount();
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let label = if let Some((path, _)) = a.about.split_once('|') {
                                os::path_file_name(path).unwrap_or(path).to_string()
                            } else {
                                report::app_name(&self.store, &a.about)
                            };
                            ui.add(egui::Label::new(p.body(&label)).truncate());
                            ui.add(egui::Label::new(p.soft(report::reason_label(&a.reason))).truncate());
                        });
                    });
                }
            }
        });

        heading(ui, "Share a report");
        card(ui, |ui| {
            ui.label(p.body("Copy a plain summary of what is using your computer right now, with no file paths or folder names."));
            ui.add_space(4.0);
            if ui.button("Copy plain report").clicked() {
                let text = report::plain_export(&self.store, &self.state, self.range, t);
                ui.output_mut(|o| o.copied_text = text);
                self.say(Ok(()), "Copied plain report to clipboard.");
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
        footer(ui, "No window titles, no commands, no internet addresses. It stays on this computer.");

        heading(ui, "Need to close something?");
        card(ui, |ui| {
            ui.label(p.body(&format!("Usual only shows and explains. Close apps from their own menu or in {}.", os::TASK_MANAGER_NAME)));
            ui.add_space(4.0);
            if ui.button(format!("Open {}", os::TASK_MANAGER_NAME)).clicked() {
                shell::open_task_manager();
            }
        });

        heading(ui, "About");
        card(ui, |ui| {
            ui.label(p.body(&format!(
                "Usual {} ({}). Free and open source. It never connects to the internet, so it cannot update itself.",
                env!("CARGO_PKG_VERSION"),
                os::OS_NAME
            )));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Check for updates").on_hover_text("Opens the latest release page in your browser").clicked() {
                    shell::open_page("https://github.com/apmlabsdev/usual/releases/latest");
                }
                ui.label(p.soft("Replacing the app file keeps all your history."));
            });
            ui.add_space(4.0);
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

fn apply_theme(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_theme(match choice {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
    });
}

fn load_system_fonts(f: &mut egui::FontDefinitions) {
    let mut regular_paths: Vec<PathBuf> = Vec::new();
    let mut semi_paths: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        regular_paths.push(PathBuf::from(format!("{win}\\Fonts\\segoeui.ttf")));
        semi_paths.push(PathBuf::from(format!("{win}\\Fonts\\seguisb.ttf")));
    }
    #[cfg(target_os = "macos")]
    {
        regular_paths.push(PathBuf::from("/System/Library/Fonts/SFNS.ttf"));
        regular_paths.push(PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"));
        semi_paths.push(PathBuf::from("/System/Library/Fonts/Supplemental/Arial Bold.ttf"));
    }
    #[cfg(target_os = "linux")]
    {
        for p in [
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ] {
            regular_paths.push(PathBuf::from(p));
        }
        for p in [
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        ] {
            semi_paths.push(PathBuf::from(p));
        }
    }

    let mut names = f.families[&FontFamily::Proportional].clone();
    if let Some(bytes) = regular_paths.into_iter().find_map(|p| std::fs::read(p).ok()) {
        f.font_data.insert("sys-regular".into(), egui::FontData::from_owned(bytes));
        names.insert(0, "sys-regular".into());
    }
    f.families.insert(FontFamily::Proportional, names.clone());
    if let Some(bytes) = semi_paths.into_iter().find_map(|p| std::fs::read(p).ok()) {
        f.font_data.insert("sys-semi".into(), egui::FontData::from_owned(bytes));
        names.insert(0, "sys-semi".into());
    }
    f.families.insert(FontFamily::Name("semi".into()), names);
}

fn look(ctx: &egui::Context, theme_choice: ThemeChoice) {
    let mut f = egui::FontDefinitions::default();
    load_system_fonts(&mut f);
    ctx.set_fonts(f);
    apply_theme(ctx, theme_choice);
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
        if let Some(key) = recorder::take_open_app(&self.dir) {
            self.show_app(&key);
        }
        // Cross-platform focus request when a second launch tries to bring us to the front.
        let focus_file = self.dir.join(ask::FOCUS);
        if focus_file.exists() {
            let _ = std::fs::remove_file(&focus_file);
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }

        // Keyboard shortcuts: Ctrl/Cmd+F search, Esc dismiss, R refresh.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            self.page = Page::Main;
            self.focus_find = true;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if !self.find.is_empty() {
                self.find.clear();
            } else if self.open.is_some() {
                self.open = None;
            } else if self.page == Page::Settings {
                self.page = Page::Main;
                self.confirm_delete = false;
            }
        }
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::R)) {
            self.loaded_minute = -1;
            self.refresh();
            self.say(Ok(()), "Refreshed.");
        }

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
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([680.0, 760.0])
            .with_min_inner_size([460.0, 400.0])
            .with_icon(egui::IconData { rgba: crate::icon::rgba(64, false), width: 64, height: 64 }),
        ..Default::default()
    }
}

/// Opens the window, or brings the open one to the front.
pub fn run() {
    let Some(_only) = shell::only_one("window") else {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
            unsafe {
                let h = FindWindowW(std::ptr::null(), crate::win::wide(TITLE).as_ptr());
                if !h.is_null() {
                    ShowWindow(h, SW_RESTORE);
                    SetForegroundWindow(h);
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = recorder::leave(&crate::data_dir(), ask::FOCUS);
        }
        return;
    };
    let _ = eframe::run_native("usual", options(), Box::new(|cc| Ok(Box::new(App::new(cc)))));
}
