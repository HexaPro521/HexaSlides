# HexaSlides

HexaSlides is a presentation editor for Windows, Linux, macOS and the browser, written in Rust with egui/eframe.
It is one of the Hexa apps, which look and work alike. `README.md` says what it can do.

## Code
- `model.rs`: the document; lengths are in points, a 16:9 slide is 960 x 540. `storage.rs`: files, settings, recovery.
- `pptx_read.rs`, `pptx_write.rs`, `export.rs`: PowerPoint, PDF and pictures.
- `render/`: draws slides, with Direct2D (`d2d.rs`), Skia (`skia.rs`) or the browser (`web.rs`).
- `app/`: the interface; `app/show.rs` is the slide show. `web.rs`: what the browser version needs.

## Checks
- Run `cargo test` before every commit and, after touching `#[cfg]` lines or web code, build the website.
- Set `HEXA_OUT` to an existing folder to keep the pictures of the tests. `HEXA_GPU=1` draws slides in place.
- Website: `packaging/web.sh` writes `target/site`.

## Rules
- A change to drawing has to be made in all three renderers.
- Its files end in `.hexaslides`. Older `.hexa` files must keep opening.
- The look comes from `vendor/hexa-ui`, a copy of the shared `Software\Shared\hexa-ui`. Never edit the copy: change the
  shared one and run `Software\Shared\sync.ps1`. Without that folder, leave the shared look as it is and say so.
- For colours use `hexa_ui::Palette` or this app's own theme constants. Dark is the default and greys stay neutral.
- It must work on phones: below 620 points (`hexa_ui::narrow`) nothing may stick out, everything works by touch, and the
  `phone` test stays green.
- The Android app is its website in a small shell (`Software\Shared\android`); `release.ps1 -For android` makes it.
- Releases and the website are made only with `Software\release.ps1`. Raise the version in `Cargo.toml` first.
- Commit every finished change once its tests pass. Push and publish only when asked.
- The `target` folder holds only build output.
- The code is public, under 0BSD (`LICENSE`): commit no private data, addresses or keys. After changing a library or font, run
  `python -X utf8 Shared/licence/make.py <App>` in the `Software` folder, which renews `THIRD-PARTY.txt`.
- On the web, the program draws with wgpu where there is WebGPU, and with `glow` (WebGL) otherwise. Never use wgpu's own WebGL: it stays empty in Safari on the iPhone simulator.
