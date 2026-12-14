# Pinterest Downloader

Aplikasi desktop untuk mengunduh gambar, GIF, atau video dari satu pin Pinterest publik. Ditulis dengan Rust dan [egui](https://github.com/emilk/egui).

<img src="docs/screenshot.png" alt="Tampilan aplikasi: kolom link, judul pin, tombol Unduh, dan pratinjau gambar" width="420">

## Cara pakai

1. Tempel link pin (`https://www.pinterest.com/pin/...` atau `https://pin.it/...`).
2. Tekan Enter atau tombol **Cari media**.
3. Tekan **Unduh...** dan pilih lokasi simpan.

## Batasan

- Hanya pin publik.
- Pin yang berisi banyak media: hanya satu yang diunduh.
- Video yang hanya tersedia sebagai streaming HLS belum didukung.
- Link dengan ID berformat `e1_...` belum didukung.

## Build

```sh
cargo run --release
```

Tes, termasuk yang mengunduh dari Pinterest (butuh internet):

```sh
cargo test -- --include-ignored
```

Setiap push ke `main` juga di-build oleh GitHub Actions. File `.exe` bisa diunduh dari halaman hasil workflow.

## Catatan

Proyek portofolio ini tidak berafiliasi dengan Pinterest. Aplikasi memakai endpoint yang tidak resmi, sehingga bisa berhenti berfungsi sewaktu-waktu. Unduh hanya konten yang memang boleh Anda simpan, dan hormati hak cipta pembuatnya.
