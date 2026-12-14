//! Mengambil informasi media dari satu pin publik dan mengunduhnya.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use ureq::{Agent, ResponseExt};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Video,
    Gif,
    Image,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Video => "Video",
            Kind::Gif => "GIF",
            Kind::Image => "Gambar",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Pin {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub media_url: String,
    pub preview_url: Option<String>,
    /// Ukuran asli gambar, jika diketahui.
    pub size: Option<(u32, u32)>,
    /// Jumlah media di dalam pin. Versi ini hanya mengunduh satu.
    pub media_count: usize,
}

impl Pin {
    pub fn file_name(&self) -> String {
        format!("pinterest_{}.{}", self.id, self.extension())
    }

    pub fn extension(&self) -> String {
        Path::new(&self.media_url)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or(match self.kind {
                Kind::Video => "mp4",
                Kind::Gif => "gif",
                Kind::Image => "jpg",
            })
            .to_ascii_lowercase()
    }
}

pub fn agent() -> Agent {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .build()
        .into()
}

/// Memisahkan URL menjadi host dan segmen path, tanpa query dan fragment.
fn split_url(url: &str) -> (String, Vec<&str>) {
    let url = url.trim();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or_default().to_ascii_lowercase();
    (host, parts.filter(|s| !s.is_empty()).collect())
}

/// Cocok untuk pinterest.com, id.pinterest.com, pinterest.co.uk, dan sejenisnya.
fn is_pinterest_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels
        .iter()
        .position(|l| *l == "pinterest")
        .is_some_and(|i| {
            let suffix = &labels[i + 1..];
            (1..=2).contains(&suffix.len()) && suffix.iter().all(|s| (2..=3).contains(&s.len()))
        })
}

fn pin_id_from_url(url: &str) -> Option<String> {
    let (host, path) = split_url(url);
    if !is_pinterest_host(&host) {
        return None;
    }
    let segment = path.iter().skip_while(|s| **s != "pin").nth(1)?;
    // Bentuk "judul-pin--123456" juga dipakai Pinterest.
    let id = segment.rsplit("--").next()?;
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_string())
    } else if segment.starts_with("e1_") {
        Some(segment.to_string())
    } else {
        None
    }
}

fn resolve_pin_id(agent: &Agent, input: &str) -> Result<String, String> {
    let input = input.trim();
    if let Some(id) = pin_id_from_url(input) {
        return Ok(id);
    }
    let (host, path) = split_url(input);
    if host != "pin.it" || path.is_empty() {
        return Err("Itu bukan link pin. Contoh: https://www.pinterest.com/pin/123.../ atau https://pin.it/xxxx".into());
    }
    let short = format!("https://pin.it/{}", path.join("/"));
    let response = agent.get(&short).call().map_err(network_error)?;
    pin_id_from_url(&response.get_uri().to_string())
        .ok_or_else(|| "Link pin.it ini tidak mengarah ke sebuah pin.".into())
}

fn network_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(404) => "Pin tidak ditemukan, sudah dihapus, atau privat.".into(),
        ureq::Error::StatusCode(code) => format!("Pinterest menolak permintaan (HTTP {code})."),
        other => format!("Gagal terhubung: {other}"),
    }
}

pub fn fetch_pin(agent: &Agent, input: &str) -> Result<Pin, String> {
    let id = resolve_pin_id(agent, input)?;
    if id.starts_with("e1_") {
        return Err("Format ID \"e1_...\" belum didukung. Salin link lewat menu Bagikan (pin.it) di aplikasi Pinterest.".into());
    }
    let data = serde_json::json!({
        "options": { "field_set_key": "unauth_react_main_pin", "id": id }
    })
    .to_string();
    let body = agent
        .get("https://www.pinterest.com/resource/PinResource/get/")
        .query("data", &data)
        .header("X-Pinterest-PWS-Handler", "www/[username].js")
        .call()
        .map_err(network_error)?
        .body_mut()
        .read_to_string()
        .map_err(network_error)?;
    let json: Value = serde_json::from_str(&body)
        .map_err(|_| "Jawaban Pinterest tidak bisa dibaca.".to_string())?;
    parse_pin(&id, &json["resource_response"]["data"])
}

/// Hanya menerima file dari CDN Pinterest.
fn cdn_url(value: &Value) -> Option<String> {
    let url = value.as_str()?;
    let (host, _) = split_url(url);
    (url.starts_with("https://") && host.ends_with(".pinimg.com")).then(|| url.to_string())
}

/// MP4 dengan resolusi terbesar. Playlist HLS (.m3u8) dilewati.
fn best_mp4(video_list: &Value) -> Option<String> {
    video_list
        .as_object()?
        .values()
        .filter_map(|v| {
            let url = cdn_url(&v["url"]).filter(|u| u.ends_with(".mp4"))?;
            let area = v["width"].as_u64().unwrap_or(0) * v["height"].as_u64().unwrap_or(0);
            Some((area, url))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, url)| url)
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn parse_pin(id: &str, data: &Value) -> Result<Pin, String> {
    if !data.is_object() {
        return Err("Pin tidak ditemukan atau tidak bisa diakses.".into());
    }
    let title = ["title", "grid_title"]
        .iter()
        .filter_map(|key| data[*key].as_str())
        .map(str::trim)
        .find(|t| !t.is_empty())
        .unwrap_or("Tanpa judul")
        .to_string();
    let images = &data["images"];
    let preview_url = ["736x", "474x", "orig"]
        .iter()
        .find_map(|size| cdn_url(&images[*size]["url"]));

    let blocks: Vec<&Value> = items(&data["story_pin_data"]["pages"])
        .flat_map(|page| items(&page["blocks"]))
        .collect();
    let mut videos: Vec<String> = best_mp4(&data["videos"]["video_list"])
        .into_iter()
        .collect();
    let mut has_video = data["videos"]["video_list"].is_object();
    let mut story_images = Vec::new();
    let mut story_size = None;
    for block in &blocks {
        if block["video"]["video_list"].is_object() {
            has_video = true;
            videos.extend(best_mp4(&block["video"]["video_list"]));
        } else if let Some(url) = cdn_url(&block["image"]["images"]["originals"]["url"]) {
            if story_images.is_empty() {
                story_size = image_size(&block["image"]["images"]["originals"]);
            }
            story_images.push(url);
        }
    }
    videos.dedup();

    let carousel_len = items(&data["carousel_data"]["carousel_slots"]).count();
    let media_count = (videos.len() + story_images.len()).max(carousel_len).max(1);

    let size = if story_images.is_empty() {
        image_size(&images["orig"])
    } else {
        story_size
    };

    let (kind, media_url) = if let Some(url) = videos.into_iter().next() {
        (Kind::Video, url)
    } else if has_video {
        return Err("Video pin ini hanya tersedia sebagai streaming (HLS), belum didukung.".into());
    } else {
        let url = story_images
            .into_iter()
            .next()
            .or_else(|| cdn_url(&images["orig"]["url"]))
            .ok_or("Tidak ada media yang bisa diunduh di pin ini.")?;
        let kind = if url.ends_with(".gif") {
            Kind::Gif
        } else {
            Kind::Image
        };
        (kind, url)
    };

    Ok(Pin {
        id: id.to_string(),
        title,
        kind,
        media_url,
        preview_url,
        size,
        media_count,
    })
}

fn image_size(image: &Value) -> Option<(u32, u32)> {
    let width = u32::try_from(image["width"].as_u64()?).ok()?;
    let height = u32::try_from(image["height"].as_u64()?).ok()?;
    Some((width, height))
}

pub fn fetch_bytes(agent: &Agent, url: &str) -> Result<Vec<u8>, String> {
    agent
        .get(url)
        .call()
        .map_err(network_error)?
        .body_mut()
        .read_to_vec()
        .map_err(network_error)
}

/// Mengunduh ke file sementara ".part", lalu mengganti namanya jika lengkap.
pub fn download(
    agent: &Agent,
    url: &str,
    destination: &Path,
    mut on_progress: impl FnMut(u64, Option<u64>) -> bool,
) -> Result<(), String> {
    let mut part = destination.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);

    let result = (|| {
        let response = agent.get(url).call().map_err(network_error)?;
        let total = response.body().content_length();
        let mut reader = response.into_body().into_reader();
        let mut file = File::create(&part).map_err(file_error)?;
        let mut buffer = vec![0; 64 * 1024];
        let mut done = 0;
        loop {
            let n = reader
                .read(&mut buffer)
                .map_err(|e| format!("Unduhan terputus: {e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n]).map_err(file_error)?;
            done += n as u64;
            if !on_progress(done, total) {
                return Err(crate::upscale::CANCELLED.into());
            }
        }
        if total.is_some_and(|t| t != done) {
            return Err("Unduhan tidak lengkap, coba lagi.".into());
        }
        drop(file);
        fs::rename(&part, destination).map_err(file_error)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn file_error(error: std::io::Error) -> String {
    format!("Gagal menulis file: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_pin_id_from_links() {
        for url in [
            "https://www.pinterest.com/pin/123456/",
            "https://id.pinterest.com/pin/123456/?utm=x",
            "pinterest.co.uk/pin/some-title--123456",
            " https://www.pinterest.com/pin/123456/sent/?invite_code=1 ",
        ] {
            assert_eq!(pin_id_from_url(url).as_deref(), Some("123456"), "{url}");
        }
    }

    #[test]
    fn rejects_other_links() {
        for url in [
            "https://example.com/pin/123456/",
            "https://pinterest.evil.example.com/pin/123456/",
            "https://www.pinterest.com/someone/board/",
            "https://www.pinterest.com/pin/",
            "",
        ] {
            assert_eq!(pin_id_from_url(url), None, "{url}");
        }
    }

    #[test]
    fn picks_largest_mp4_from_story_pin() {
        let data = json!({
            "images": { "orig": { "url": "https://i.pinimg.com/originals/cover.jpg" } },
            "story_pin_data": { "pages": [{ "blocks": [{ "video": { "video_list": {
                "V_EXP3": { "url": "https://v1.pinimg.com/small.mp4", "width": 360, "height": 640 },
                "V_EXP7": { "url": "https://v1.pinimg.com/big.mp4", "width": 720, "height": 1280 },
                "V_HLS": { "url": "https://v1.pinimg.com/list.m3u8", "width": 1080, "height": 1920 }
            } } }] }] }
        });
        let pin = parse_pin("1", &data).unwrap();
        assert_eq!(pin.kind, Kind::Video);
        assert_eq!(pin.media_url, "https://v1.pinimg.com/big.mp4");
        assert_eq!(pin.file_name(), "pinterest_1.mp4");
    }

    #[test]
    fn detects_gif_and_ignores_foreign_hosts() {
        let gif =
            json!({ "images": { "orig": { "url": "https://i.pinimg.com/originals/a.gif" } } });
        assert_eq!(parse_pin("1", &gif).unwrap().kind, Kind::Gif);
        let foreign = json!({ "images": { "orig": { "url": "https://example.com/a.jpg" } } });
        assert!(parse_pin("1", &foreign).is_err());
    }

    /// Butuh internet: cargo test -- --ignored
    #[test]
    #[ignore]
    fn downloads_real_pins() {
        let agent = agent();
        for (id, kind) in [
            ("664281013778109217", Kind::Video),
            ("1084663891475263837", Kind::Video),
            ("99360735500167749", Kind::Image),
        ] {
            let link = format!("https://www.pinterest.com/pin/{id}/");
            let pin = fetch_pin(&agent, &link).unwrap();
            assert_eq!(pin.kind, kind, "{id}");
            let path = std::env::temp_dir().join(pin.file_name());
            download(&agent, &pin.media_url, &path, |_, _| true).unwrap();
            let size = fs::metadata(&path).unwrap().len();
            println!("{id}: {} {size} byte, {}", pin.kind.label(), pin.media_url);
            assert!(size > 1024);
            fs::remove_file(path).unwrap();
        }
    }
}
