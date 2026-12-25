//! Drives the real window with made-up mouse and keyboard input and saves pictures.
//! `USUAL_DATA_DIR=<test folder> shot <folder for pictures> <steps...>`
//! Steps: `click:x,y`  `scroll:lines`  `type:text`  `size:w,h`  `theme:light|dark`  `zoom:1.6`  `shot:name`
use eframe::egui::{self, Event, Modifiers, PointerButton, ViewportCommand};

struct Driver {
    app: usual::gui::App,
    out: std::path::PathBuf,
    steps: std::collections::VecDeque<String>,
    wait: u32,
    saving: Option<String>,
}

impl eframe::App for Driver {
    fn clear_color(&self, v: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(v)
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        for e in &raw.events {
            if let (Event::Screenshot { image, .. }, Some(name)) = (e, &self.saving) {
                let f = std::fs::File::create(self.out.join(format!("{name}.png"))).unwrap();
                let mut p = png::Encoder::new(f, image.size[0] as u32, image.size[1] as u32);
                p.set_color(png::ColorType::Rgba);
                p.set_depth(png::BitDepth::Eight);
                let data: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                p.write_header().unwrap().write_image_data(&data).unwrap();
                self.saving = None;
            }
        }
        // Only our own input: the person's mouse must not disturb the pictures.
        raw.events.retain(|e| matches!(e, Event::Screenshot { .. }));
        if self.saving.is_some() {
            return;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        self.wait = 6;
        let Some(step) = self.steps.pop_front() else {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        let (cmd, arg) = step.split_once(':').unwrap();
        let two = || {
            let (a, b) = arg.split_once(',').unwrap();
            (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap())
        };
        match cmd {
            "click" => {
                let pos = two().into();
                raw.events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    raw.events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
                }
            }
            "scroll" => {
                raw.events.push(Event::PointerMoved((300.0, 400.0).into()));
                raw.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: (0.0, arg.parse().unwrap()).into(), modifiers: Modifiers::NONE });
                self.wait = 40;
            }
            "theme" => ctx.set_theme(if arg == "light" { egui::Theme::Light } else { egui::Theme::Dark }),
            "zoom" => ctx.set_zoom_factor(arg.parse().unwrap()),
            "type" => raw.events.push(Event::Text(arg.into())),
            "size" => ctx.send_viewport_cmd(ViewportCommand::InnerSize(two().into())),
            "shot" => {
                self.saving = Some(arg.into());
                ctx.send_viewport_cmd(ViewportCommand::Screenshot);
            }
            x => panic!("unknown step {x}"),
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.update(ctx, frame);
        ctx.request_repaint();
    }
}

fn main() {
    assert!(usual::test_dir().is_some(), "set USUAL_DATA_DIR to a test folder first");
    // The window should look as it does while measuring.
    let _measuring = usual::win::shell::only_one("recorder");
    let mut a = std::env::args().skip(1);
    let out: std::path::PathBuf = a.next().unwrap().into();
    std::fs::create_dir_all(&out).unwrap();
    let icon = std::fs::File::create(out.join("icon.png")).unwrap();
    let mut p = png::Encoder::new(icon, 256, 256);
    p.set_color(png::ColorType::Rgba);
    p.write_header().unwrap().write_image_data(&usual::icon::rgba(256, false)).unwrap();
    let steps = a.collect();
    let mut o = usual::gui::options();
    o.viewport = o.viewport.with_position([-3000.0, 100.0]).with_active(false).with_taskbar(false);
    eframe::run_native("usual-shot", o, Box::new(move |cc| Ok(Box::new(Driver {
        app: usual::gui::App::new(cc), out, steps, wait: 10, saving: None,
    })))).unwrap();
}
