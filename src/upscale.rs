//! Upscale 4x dengan memanggil program realesrgan-ncnn-vulkan.
//! Program dan modelnya ada di folder `upscaler` di samping .exe.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

pub const SCALE: u32 = 4;
/// Batas gambar masukan (setara 2000x2000) agar memori tidak habis.
pub const MAX_PIXELS: u64 = 4_000_000;
pub const CANCELLED: &str = "Dibatalkan.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    General,
    Anime,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Model::General => "realesrgan-x4plus",
            Model::Anime => "realesrgan-x4plus-anime",
        }
    }
}

#[derive(Clone)]
pub struct Upscaler {
    program: PathBuf,
    models: PathBuf,
}

impl Upscaler {
    /// `None` jika folder `upscaler` tidak ada atau tidak lengkap.
    pub fn find() -> Option<Self> {
        Self::in_folder(&std::env::current_exe().ok()?.parent()?.join("upscaler"))
    }

    fn in_folder(folder: &Path) -> Option<Self> {
        let program = folder.join("realesrgan-ncnn-vulkan.exe");
        let models = folder.join("models");
        let complete = program.is_file()
            && [Model::General, Model::Anime].iter().all(|m| {
                ["bin", "param"]
                    .iter()
                    .all(|ext| models.join(format!("{}.{ext}", m.name())).is_file())
            });
        complete.then_some(Self { program, models })
    }

    /// `output` harus berakhiran .png, .jpg, atau .webp; itu menentukan formatnya.
    pub fn run(
        &self,
        input: &Path,
        output: &Path,
        model: Model,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(f32),
    ) -> Result<(), String> {
        let mut command = Command::new(&self.program);
        command
            .arg("-i")
            .arg(input)
            .arg("-o")
            .arg(output)
            .args(["-n", model.name()])
            .arg("-m")
            .arg(&self.models)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("Gagal menjalankan program upscale: {e}"))?;

        // Kemajuan ditulis program ke stderr; dibaca di thread lain supaya
        // tombol Batal tetap ditanggapi.
        let stderr = child.stderr.take().expect("stderr dipipa");
        let (sender, receiver) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                if let Some(percent) = parse_percent(&String::from_utf8_lossy(&line)) {
                    let _ = sender.send(percent);
                }
            }
        });

        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CANCELLED.into());
            }
            while let Ok(percent) = receiver.try_recv() {
                on_progress(percent / 100.0);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(format!("Program upscale bermasalah: {e}")),
            }
        };
        // Program bisa keluar dengan kode 0 walau gagal, jadi hasilnya juga dicek.
        let written = fs::metadata(output).is_ok_and(|m| m.len() > 0);
        if status.success() && written {
            Ok(())
        } else {
            Err("Upscale gagal. Coba perbarui driver grafis atau pakai gambar lebih kecil.".into())
        }
    }
}

/// Baris kemajuan berbentuk "16,67%" atau "16.67%", tergantung pengaturan wilayah.
fn parse_percent(line: &str) -> Option<f32> {
    line.trim()
        .strip_suffix('%')?
        .replace(',', ".")
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_progress_lines() {
        assert_eq!(parse_percent("16,67%\r"), Some(16.67));
        assert_eq!(parse_percent("50.00%"), Some(50.0));
        assert_eq!(parse_percent("[0 Intel(R) UHD Graphics 620]"), None);
    }

    #[test]
    fn missing_folder_is_not_usable() {
        assert!(Upscaler::in_folder(Path::new("tidak-ada")).is_none());
    }
}
