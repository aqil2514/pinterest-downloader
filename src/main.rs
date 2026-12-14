// Tanpa jendela konsol pada build rilis di Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod pinterest;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use eframe::egui;
use pinterest::Pin;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 660.0])
            .with_min_inner_size([380.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Pinterest Downloader",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}

enum Event {
    Fetched(Result<(Pin, Option<egui::ColorImage>), String>),
    Progress(u64, Option<u64>),
    Saved(Result<PathBuf, String>),
}

enum State {
    Idle,
    Fetching,
    Downloading(u64, Option<u64>),
}

struct App {
    agent: ureq::Agent,
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    link: String,
    state: State,
    pin: Option<Pin>,
    preview: Option<egui::TextureHandle>,
    error: Option<String>,
    saved: Option<PathBuf>,
}

impl App {
    fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            agent: pinterest::agent(),
            sender,
            receiver,
            link: String::new(),
            state: State::Idle,
            pin: None,
            preview: None,
            error: None,
            saved: None,
        }
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        self.state = State::Fetching;
        self.pin = None;
        self.preview = None;
        self.error = None;
        self.saved = None;
        let (agent, sender, ctx) = (self.agent.clone(), self.sender.clone(), ctx.clone());
        let link = self.link.clone();
        thread::spawn(move || {
            let result = pinterest::fetch_pin(&agent, &link).map(|pin| {
                // Pratinjau boleh gagal; unduhan tetap bisa dilakukan.
                let preview = pin
                    .preview_url
                    .as_deref()
                    .and_then(|url| pinterest::fetch_bytes(&agent, url).ok())
                    .and_then(|bytes| decode_image(&bytes));
                (pin, preview)
            });
            let _ = sender.send(Event::Fetched(result));
            ctx.request_repaint();
        });
    }

    fn save(&mut self, ctx: &egui::Context) {
        let Some(pin) = &self.pin else { return };
        let extension = pin.extension();
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(pin.file_name())
            .add_filter(pin.kind.label(), &[extension.as_str()])
            .save_file()
        else {
            return;
        };
        self.state = State::Downloading(0, None);
        self.error = None;
        self.saved = None;
        let (agent, sender, ctx) = (self.agent.clone(), self.sender.clone(), ctx.clone());
        let url = pin.media_url.clone();
        thread::spawn(move || {
            let mut last_step = 0;
            let result = pinterest::download(&agent, &url, &path, |done, total| {
                // Cukup perbarui UI setiap 256 KB.
                if done / (256 * 1024) != last_step {
                    last_step = done / (256 * 1024);
                    let _ = sender.send(Event::Progress(done, total));
                    ctx.request_repaint();
                }
            });
            let _ = sender.send(Event::Saved(result.map(|()| path)));
            ctx.request_repaint();
        });
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Fetched(Ok((pin, image))) => {
                    self.preview =
                        image.map(|i| ctx.load_texture("preview", i, Default::default()));
                    self.pin = Some(pin);
                    self.state = State::Idle;
                }
                Event::Fetched(Err(error)) => {
                    self.error = Some(error);
                    self.state = State::Idle;
                }
                Event::Progress(done, total) => self.state = State::Downloading(done, total),
                Event::Saved(result) => {
                    match result {
                        Ok(path) => self.saved = Some(path),
                        Err(error) => self.error = Some(error),
                    }
                    self.state = State::Idle;
                }
            }
        }
    }
}

fn decode_image(bytes: &[u8]) -> Option<egui::ColorImage> {
    let image = image::load_from_memory(bytes).ok()?.thumbnail(1024, 1024);
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &rgba))
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            let ctx = ui.ctx().clone();
            let idle = matches!(self.state, State::Idle);

            ui.heading("Pinterest Downloader");
            ui.label("Tempel link pin publik (Ctrl+V), lalu tekan Enter.");
            ui.add_space(8.0);

            let input = ui.add(
                egui::TextEdit::singleline(&mut self.link)
                    .hint_text("https://pin.it/...")
                    .desired_width(f32::INFINITY),
            );
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = idle && !self.link.trim().is_empty();
            let clicked = ui
                .add_enabled(ready, egui::Button::new("Cari media"))
                .clicked();
            if ready && (enter || clicked) {
                self.fetch(&ctx);
            }

            ui.add_space(8.0);
            match self.state {
                State::Fetching => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Mengambil data pin...");
                    });
                }
                State::Downloading(done, total) => {
                    let megabytes = done as f32 / 1_048_576.0;
                    let fraction = total.map_or(0.0, |t| done as f32 / t.max(1) as f32);
                    ui.add(
                        egui::ProgressBar::new(fraction)
                            .text(format!("Mengunduh {megabytes:.1} MB")),
                    );
                }
                State::Idle => {}
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(path) = &self.saved {
                ui.label(format!("Tersimpan di {}", path.display()));
            }

            let Some(pin) = &self.pin else { return };
            ui.separator();
            ui.strong(&pin.title);
            ui.label(pin.kind.label());
            if pin.media_count > 1 {
                ui.label(format!(
                    "Pin ini berisi {} media. Versi ini hanya mengunduh yang pertama.",
                    pin.media_count
                ));
            }
            let download = ui
                .add_enabled(
                    matches!(self.state, State::Idle),
                    egui::Button::new("Unduh..."),
                )
                .clicked();
            if let Some(texture) = &self.preview {
                ui.add_space(8.0);
                ui.add(egui::Image::new(texture).max_size(ui.available_size()));
            }
            if download {
                self.save(&ctx);
            }
        });
    }
}
