# Fork: kamera eksplisit di API WASM/Node (Jalur C)

Fork lokal dari https://github.com/wrong-nebula/sculta (GPL-3.0, fork tetap
terbuka dengan lisensi yang sama). Tidak di-push ke GitHub, tidak ada PR.

## Temuan awal

Core Sculta upstream ternyata sudah punya kamera perspektif:
`crates/sculta-core/src/render/camera.rs` (`Camera { eye, target, up, width,
height, ortho_height, fov_y_degrees }`, proyeksi perspektif + near-plane
clipping) dan CLI sudah mengeksposnya lewat `--camera FILE` JSON serta
`--turntable`. Yang belum ada: jalur WASM/Node `exportViewPngBytes` hanya
menerima view tetap (front/back/right/left/top/iso/quad) + auto-frame
bounding box. Fork ini mengekspos kamera core yang sudah ada itu ke
WASM/Node, bukan menulis renderer baru.

## Perubahan (4 file, +154/-1 baris; patch: `sculta-camera-fork.patch`
## di folder project video)

- `crates/sculta-core/src/render.rs`: tambah
  `render_camera_png_with_options` dan `render_camera_bytes_with_options`
  agar render kamera mendukung `PreviewOptions` (mis. latar transparan
  untuk compositing). `render_camera_bytes` lama jadi wrapper, perilaku
  tidak berubah.
- `crates/sculta-wasm/src/lib.rs`: ekspor C-ABI baru
  `sculta_session_export_camera_png(id, part, camera_json, is_scene,
  transparent, mark_rendered)`. `camera_json` adalah objek JSON
  `{eye, target, up, width, height, fov_y_degrees}` atau
  `ortho_height` sebagai pengganti FOV. Kamera eksplisit mematikan
  auto-frame.
- `lib/edge.mjs`: method baru `session.exportCameraPngBytes({part, scene,
  camera, transparent, markRendered})`. Melempar error jelas bila wasm
  lama tidak punya ekspornya.
- `lib/index.d.ts`: tipe `ScultaCamera` + deklarasi method.

Kompatibilitas: tanpa kamera, `exportViewPngBytes` berperilaku persis
seperti upstream (view tetap + auto-frame). Terverifikasi render
`view:'front'` tetap jalan di fork ini.

## Build

Butuh Rust + target wasm32 (rustup di home VM):

```sh
rustup target add wasm32-unknown-unknown
npm run build:wasm   # cargo profile wasm-release + SIMD, hasil wasm/sculta.wasm
```

Build pertama di VM ini: profile release 2m51s, lalu `build:wasm`
(wasm-release) 1m38s. Sekali build, render per frame sama cepatnya
dengan upstream.

## Pakai dari Node

```js
import { loadSculta } from './lib/index.mjs';
const eng = await loadSculta();
const s = eng.createSession();
s.eval(code, { strict: false });
const png = s.exportCameraPngBytes({
  scene: true, transparent: true,
  camera: { eye: [0, -10, 3.95], target: [0, 0, 3.55], up: [0, 0, 1],
            width: 1080, height: 1920, fov_y_degrees: 40 },
});
```

Koordinat Z-up scene Sculta. Width/height masing-masing 1..=2048.

## Sculta Plus: pencahayaan ala Three.js (26 Des 2026)

`exportCameraPngBytes` menerima `camera.lighting` opsional (aditif;
tanpa opsi ini perilaku lama persis). Semua warna sRGB 0..1:

```js
camera.lighting = {
  hemisphere: { sky: [1, 0.949, 0.867], ground: [0.541, 0.416, 0.29], intensity: 0.85 },
  key:  { direction: [-4, -7, 9], color: [1, 0.851, 0.627], intensity: 2.4 },
  fill: { direction: [5, -8, 4], color: [1, 0.91, 0.8], intensity: 0.55 },
  point: { position: [-4.7, 1.6, 7.1], color: [1, 0.788, 0.475], intensity: 2.2, range: 12 },
  shadow: { map_size: 1024, strength: 0.42, bias: 0.2, radius: 1 },
  exposure: 1.12,      // ACES Narkowicz + sRGB
  antialias: false,    // FXAA opsional; terukur mahal, default mati
};
```

- `direction` = arah dari scene menuju lampu (Z-up).
- Shadow: depth map ortografis dari key light + PCF, dievaluasi di grid
  setengah resolusi lalu di-upsample bilinear. `bias` ~0.2 menghilangkan
  shadow acne pada skala scene contoh.
- Build ulang WASM: `npm run build:wasm`.
- Patch lengkap (kamera C + Plus, menggantikan sculta-camera-fork.patch):
  `~/workspace/video-projects/contoh-style-kang-nasir/sculta-plus-fork.patch`.
- Bukti: `contoh-style-kang-nasir-sculta-plus.mp4`, 557 frame 1080x1920,
  render 172 dtk (4 worker, VM 1.5 CPU) vs Three.js ~462 dtk total dan
  Jalur C ~86 dtk tanpa pencahayaan/shadow.
