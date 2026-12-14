# Pinterest Downloader

Aplikasi desktop untuk mengunduh gambar, GIF, atau video dari satu pin Pinterest publik, dan memperbesar gambar 4x dengan AI. Ditulis dengan Rust dan [egui](https://github.com/emilk/egui).

<img src="docs/screenshot.png" alt="Tampilan aplikasi: kolom link, tombol Unduh, pilihan model Upscale 4x, dan pratinjau gambar" width="420">

## Cara pakai

1. Tempel link pin (`https://www.pinterest.com/pin/...` atau `https://pin.it/...`).
2. Tekan Enter atau tombol **Cari media**.
3. Tekan **Unduh...** dan pilih lokasi simpan.

## Upscale 4x

Untuk gambar (bukan video atau GIF), pilih model **Umum** atau **Anime/Kartun**, lalu tekan **Upscale 4x...**. Tombol **Pilih file...** memperbesar gambar yang sudah ada di komputer.

Proses berjalan di komputer sendiri memakai [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN), tanpa mengunggah gambar. Butuh GPU yang mendukung Vulkan. Gambar masukan maksimal 4 megapiksel.

## Batasan

- Hanya pin publik.
- Pin yang berisi banyak media: hanya satu yang diunduh.
- Video yang hanya tersedia sebagai streaming HLS belum didukung.
- Link dengan ID berformat `e1_...` belum didukung.
- Hasil upscale berisi detail tebakan AI, jadi bisa berbeda dari aslinya.

## Build

```sh
cargo build --release
pwsh scripts/fetch-upscaler.ps1 -Destination target/release
cargo run --release
```

Tes, termasuk yang mengunduh dari Pinterest (butuh internet):

```sh
cargo test -- --include-ignored
```

Setiap push ke `main` juga di-build oleh GitHub Actions. Paketnya (`.exe` beserta folder `upscaler`) bisa diunduh dari halaman hasil workflow. Lisensi program yang disertakan ada di [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

## Catatan

Proyek portofolio ini tidak berafiliasi dengan Pinterest. Aplikasi memakai endpoint yang tidak resmi, sehingga bisa berhenti berfungsi sewaktu-waktu. Unduh hanya konten yang memang boleh Anda simpan, dan hormati hak cipta pembuatnya.
