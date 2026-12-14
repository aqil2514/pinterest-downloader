// Tanpa jendela konsol pada build rilis di Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod pinterest;
mod upscale;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};

use eframe::egui;
use pinterest::{Kind, Pin};
use upscale::{Model, Upscaler};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 700.0])
            .with_min_inner_size([380.0, 460.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Pinterest Downloader",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}

/// Media yang sedang ditampilkan: dari Pinterest atau dari komputer.
#[derive(Clone)]
enum Source {
    Pin(Pin),
    File {
        path: PathBuf,
        size: Option<(u32, u32)>,
    },
}

impl Source {
    fn title(&self) -> String {
        match self {
            Source::Pin(pin) => pin.title.clone(),
            Source::File { path, .. } => file_name(path),
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        match self {
            Source::Pin(pin) => pin.size,
            Source::File { size, .. } => *size,
        }
    }

    fn can_upscale(&self) -> bool {
        match self {
            Source::Pin(pin) => pin.kind == Kind::Image,
            Source::File { .. } => true,
        }
    }

    fn upscaled_name(&self) -> String {
        let stem = match self {
            Source::Pin(pin) => format!("pinterest_{}", pin.id),
            Source::File { path, .. } => path
                .file_stem()
                .map_or_else(|| "gambar".into(), |s| s.to_string_lossy().into_owned()),
        };
        format!("{stem}_4x.png")
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

enum Event {
    Loaded(Result<(Source, Option<egui::ColorImage>), String>),
    Downloading(u64, Option<u64>),
    Upscaling(f32),
    Saved(Result<PathBuf, String>),
}

enum State {
    Idle,
    Loading,
    Downloading(u64, Option<u64>),
    Upscaling(f32),
}

struct App {
    agent: ureq::Agent,
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    upscaler: Option<Upscaler>,
    model: Model,
    link: String,
    state: State,
    source: Option<Source>,
    preview: Option<egui::TextureHandle>,
    error: Option<String>,
    saved: Option<PathBuf>,
    /// Pekerjaan simpan yang sedang berjalan, dan tanda untuk membatalkannya.
    job: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
}

impl App {
    fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            agent: pinterest::agent(),
            sender,
            receiver,
            upscaler: Upscaler::find(),
            model: Model::General,
            link: String::new(),
            state: State::Idle,
            source: None,
            preview: None,
            error: None,
            saved: None,
            job: None,
            cancel: Arc::default(),
        }
    }

    fn start_loading(&mut self) {
        self.state = State::Loading;
        self.source = None;
        self.preview = None;
        self.error = None;
        self.saved = None;
    }

    fn fetch_pin(&mut self, ctx: &egui::Context) {
        self.start_loading();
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
                (Source::Pin(pin), preview)
            });
            let _ = sender.send(Event::Loaded(result));
            ctx.request_repaint();
        });
    }

    fn pick_file(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Gambar", &["jpg", "jpeg", "png", "webp"])
            .pick_file()
        else {
            return;
        };
        self.start_loading();
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            let result = fs::read(&path)
                .map_err(|e| format!("Gagal membaca file: {e}"))
                .and_then(|bytes| {
                    let preview =
                        decode_image(&bytes).ok_or("File ini bukan gambar yang bisa dibaca.")?;
                    let size = image::image_dimensions(&path).ok();
                    Ok((Source::File { path, size }, Some(preview)))
                });
            let _ = sender.send(Event::Loaded(result));
            ctx.request_repaint();
        });
    }

    fn download(&mut self, ctx: &egui::Context) {
        let Some(Source::Pin(pin)) = &self.source else {
            return;
        };
        let extension = pin.extension();
        let Some(destination) = rfd::FileDialog::new()
            .set_file_name(pin.file_name())
            .add_filter(pin.kind.label(), &[extension.as_str()])
            .save_file()
        else {
            return;
        };
        let (agent, url) = (self.agent.clone(), pin.media_url.clone());
        self.start_job(ctx, State::Downloading(0, None), move |report, cancel| {
            download_with_progress(&agent, &url, &destination, report, cancel)?;
            Ok(destination)
        });
    }

    fn upscale(&mut self, ctx: &egui::Context) {
        let (Some(source), Some(upscaler)) = (self.source.clone(), self.upscaler.clone()) else {
            return;
        };
        let Some(destination) = rfd::FileDialog::new()
            .set_file_name(source.upscaled_name())
            .add_filter("PNG", &["png"])
            .add_filter("JPEG", &["jpg"])
            .add_filter("WebP", &["webp"])
            .save_file()
        else {
            return;
        };
        let (agent, model) = (self.agent.clone(), self.model);
        self.start_job(ctx, State::Upscaling(0.0), move |report, cancel| {
            // Semua file sementara ada di satu folder, dihapus setelah selesai.
            let work =
                std::env::temp_dir().join(format!("pinterest-upscale-{}", std::process::id()));
            fs::create_dir_all(&work)
                .map_err(|e| format!("Gagal membuat folder sementara: {e}"))?;
            let result = (|| {
                let input = match source {
                    Source::Pin(pin) => {
                        let input = work.join(pin.file_name());
                        download_with_progress(&agent, &pin.media_url, &input, report, cancel)?;
                        input
                    }
                    Source::File { path, .. } => path,
                };
                report(Event::Upscaling(0.0));
                let extension = destination
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .filter(|e| matches!(e.as_str(), "png" | "jpg" | "webp"))
                    .unwrap_or_else(|| "png".into());
                let output = work.join(format!("hasil.{extension}"));
                upscaler.run(&input, &output, model, cancel, |fraction| {
                    report(Event::Upscaling(fraction))
                })?;
                // Disalin baru setelah lengkap, agar pembatalan tidak menyisakan file rusak.
                fs::copy(&output, &destination).map_err(|e| format!("Gagal menulis file: {e}"))?;
                Ok(destination)
            })();
            let _ = fs::remove_dir_all(&work);
            result
        });
    }

    /// Menjalankan pekerjaan simpan di thread lain.
    fn start_job(
        &mut self,
        ctx: &egui::Context,
        state: State,
        job: impl FnOnce(&dyn Fn(Event), &AtomicBool) -> Result<PathBuf, String> + Send + 'static,
    ) {
        self.state = state;
        self.error = None;
        self.saved = None;
        self.cancel = Arc::default();
        let (sender, ctx, cancel) = (self.sender.clone(), ctx.clone(), self.cancel.clone());
        self.job = Some(thread::spawn(move || {
            let report = |event| {
                let _ = sender.send(event);
                ctx.request_repaint();
            };
            let result = job(&report, &cancel);
            report(Event::Saved(result));
        }));
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Loaded(Ok((source, image))) => {
                    self.preview =
                        image.map(|i| ctx.load_texture("preview", i, Default::default()));
                    self.source = Some(source);
                    self.state = State::Idle;
                }
                Event::Loaded(Err(error)) => {
                    self.error = Some(error);
                    self.state = State::Idle;
                }
                Event::Downloading(done, total) => self.state = State::Downloading(done, total),
                Event::Upscaling(fraction) => self.state = State::Upscaling(fraction),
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

    fn status_ui(&mut self, ui: &mut egui::Ui) {
        match self.state {
            State::Idle => {}
            State::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Memuat...");
                });
            }
            State::Downloading(done, total) => {
                let megabytes = done as f32 / 1_048_576.0;
                let fraction = total.map_or(0.0, |t| done as f32 / t.max(1) as f32);
                ui.add(
                    egui::ProgressBar::new(fraction).text(format!("Mengunduh {megabytes:.1} MB")),
                );
            }
            State::Upscaling(fraction) => {
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .text(format!("Memperbesar gambar {:.0}%", fraction * 100.0)),
                );
            }
        }
        if matches!(self.state, State::Downloading(..) | State::Upscaling(_))
            && ui.button("Batal").clicked()
        {
            self.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(path) = &self.saved {
            ui.label(format!("Tersimpan di {}", path.display()));
        }
    }

    fn source_ui(&mut self, ui: &mut egui::Ui) {
        let Some(source) = &self.source else { return };
        let idle = matches!(self.state, State::Idle);
        let (mut download, mut upscale) = (false, false);

        ui.separator();
        ui.strong(source.title());
        let kind = match source {
            Source::Pin(pin) => pin.kind.label(),
            Source::File { .. } => "File di komputer",
        };
        match source.size() {
            Some((w, h)) if source.can_upscale() => ui.label(format!("{kind} · {w} × {h}")),
            _ => ui.label(kind),
        };
        if let Source::Pin(pin) = source {
            if pin.media_count > 1 {
                ui.label(format!(
                    "Pin ini berisi {} media. Versi ini hanya mengambil yang pertama.",
                    pin.media_count
                ));
            }
            download = ui
                .add_enabled(idle, egui::Button::new("Unduh..."))
                .clicked();
        }

        if source.can_upscale() {
            ui.add_space(8.0);
            let too_large = source
                .size()
                .is_some_and(|(w, h)| u64::from(w) * u64::from(h) > upscale::MAX_PIXELS);
            ui.add_enabled_ui(idle && self.upscaler.is_some() && !too_large, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Model:");
                    ui.radio_value(&mut self.model, Model::General, "Umum");
                    ui.radio_value(&mut self.model, Model::Anime, "Anime/Kartun");
                });
                ui.horizontal(|ui| {
                    upscale = ui.button("Upscale 4x...").clicked();
                    if let Some((w, h)) = source.size() {
                        let scale = |v: u32| u64::from(v) * u64::from(upscale::SCALE);
                        ui.label(format!("hasil: {} × {}", scale(w), scale(h)));
                    }
                });
            });
            if self.upscaler.is_none() {
                ui.label(
                    "Upscale tidak tersedia: folder \"upscaler\" tidak ada di samping aplikasi.",
                );
            } else if too_large {
                ui.label("Gambar terlalu besar untuk di-upscale (maksimal 4 megapiksel).");
            } else if source
                .size()
                .is_some_and(|(w, h)| u64::from(w) * u64::from(h) > 500_000)
            {
                ui.label("Gambar ini cukup besar; prosesnya bisa memakan beberapa menit.");
            }
        }

        if let Some(texture) = &self.preview {
            ui.add_space(8.0);
            ui.add(egui::Image::new(texture).max_size(ui.available_size()));
        }
        let ctx = ui.ctx().clone();
        if download {
            self.download(&ctx);
        }
        if upscale {
            self.upscale(&ctx);
        }
    }
}

impl Drop for App {
    /// Menutup aplikasi saat proses berjalan juga menghentikan program upscale.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}

fn download_with_progress(
    agent: &ureq::Agent,
    url: &str,
    destination: &Path,
    report: &dyn Fn(Event),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut last_step = 0;
    pinterest::download(agent, url, destination, |done, total| {
        // Cukup perbarui UI setiap 256 KB.
        if done / (256 * 1024) != last_step {
            last_step = done / (256 * 1024);
            report(Event::Downloading(done, total));
        }
        !cancel.load(Ordering::Relaxed)
    })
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
            let (clicked, pick) = ui
                .horizontal(|ui| {
                    (
                        ui.add_enabled(ready, egui::Button::new("Cari media"))
                            .clicked(),
                        ui.add_enabled(idle, egui::Button::new("Pilih file..."))
                            .clicked(),
                    )
                })
                .inner;
            if ready && (enter || clicked) {
                self.fetch_pin(&ctx);
            }
            if pick {
                self.pick_file(&ctx);
            }

            ui.add_space(8.0);
            self.status_ui(ui);
            self.source_ui(ui);
        });
    }
}
