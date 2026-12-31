# HexaSlides

A presentation editor for Windows, Linux, macOS and the browser, written in Rust.
The web version is at https://hexapro521.github.io/HexaSlides/.

    cargo build --release          # target/release/hexaslides
    cargo test                     # set HEXA_OUT to an existing folder to keep the test pictures
    hexaslides --convert in.pptx out.pdf    # also .pptx, .hexaslides, or a folder for PNGs
    hexaslides --show talk.pptx             # start presenting right away

Files are saved as `.hexaslides` (older versions: `.hexa`; a zip with `document.json` and media) or `.pptx`.
Press F1 in the program for keyboard shortcuts.

Objects, or single lines of a text, can come in, leave, draw attention and move along paths; slides
change with 14 transitions. A show can run by itself and repeat until you stop it. With Morph, objects that are on both slides glide from one place to
the other: duplicate a slide and rearrange the copy. Objects are matched by their text, picture or
shape; names starting with `!!`, given in PowerPoint, count as well.

**Insert > Footnote** (Ctrl+Alt+F) puts a small number behind the text and starts the note at the foot of the slide.

While presenting: L is a laser pointer, S a spotlight, D a pen, B and W a black or white screen.

The interface itself moves too, unless the system asks for less motion (Windows and browsers);
**View > Animated interface** turns that on or off.

Known limits: no spell check, no editing of slide masters, EMF/WMF pictures show a
placeholder, nested groups are flattened to one level.

On Linux, building needs `libfontconfig1-dev` and `libfreetype-dev`. Fonts that a presentation
names but the computer lacks are replaced by similar ones; installing Carlito, Caladea and
Liberation keeps the line breaks of Calibri, Cambria, Arial and Times New Roman.

There are 32-bit versions for Windows (`i686-pc-windows-msvc`) and Linux (`i686` for old PCs with
SSE2, `armv7` for ARMv7 boards with a 32-bit system, such as the Raspberry Pi 4). The Linux
ones need Debian 12 or newer, and Vulkan or OpenGL ES 3 from the graphics chip or Mesa's software drivers; `packaging/linux32.sh` builds them there, Skia included. macOS has
no 32-bit programs any more. `vendor/wgpu-hal` is a copy of that library with a one-line fix that 32-bit
Windows needs.

Source: `model` (document), `motion` (animations and Morph), `render` (drawing; `d2d` uses Direct2D on Windows, `skia` is for the
other systems and can be tried on Windows with `--features skia`; `shown` draws in place), `textedit`, `pptx_read`/`pptx_write`,
`export`, `storage`, and the interface in `app/`.

The window and the slides use the graphics chip through DirectX 12 on Windows, Metal on macOS
and Vulkan on Linux. Slides are drawn straight into the window's textures; where the chip or
driver can't do that, they are drawn apart and copied. Help > About shows what is in use.
`WGPU_BACKEND=vulkan` (or `dx12`, `gl`) forces an interface, `HEXA_GPU=1 cargo test` runs the
interface tests with slides drawn in place, and `cargo run --release --example speed` compares.

The web version draws with the canvas of the browser (`render/web`) and shows it with WebGPU or
WebGL. Files are opened and saved by the page itself and are never uploaded; unsaved work is kept in
the browser. `bash packaging/web.sh` builds it into `target/site`, and
`..\release.ps1 HexaSlides -Site` publishes what `..\release.ps1 HexaSlides -For web` made.
It has no second window for the presenter, and exports PDFs as pictures.

To publish a version, create a draft release for its tag (`gh release create v1.0.1 --draft`),
then push the tag. GitHub builds the programs for all systems and adds them to it. Pushing a branch called
`try/linux`, `try/linux32`, `try/macos` or `try/windows` builds and checks one system without a release.

The icons outside Windows are from Phosphor (MIT license, `assets/Phosphor-LICENSE.txt`).

## Releases

`release.ps1` in the folder above this one makes the downloads of every Hexa app in the same way:

    ..\release.ps1 HexaSlides

They go to `Releases\HexaSlides\<version>` there, as `HexaSlides-<version>-<system>`, with their checksums.
The look (colours, fonts, the gradient, icons) is shared too: change it in `Shared\hexa-ui`, then run
`Shared\sync.ps1`, which updates the copy in `vendor/hexa-ui`.

## Phones

It works by touch on Android (the `.apk` of a release) and on iPhones and iPads (open the website and choose
**Share > Add to Home Screen**).

## Licence

HexaSlides is free and open source under the [BSD Zero Clause License](LICENSE): use it, change it, share it or sell it, for any
purpose. Naming the author is welcome, but not needed. Libraries and fonts by other people keep their own licences, which are
in [THIRD-PARTY.txt](THIRD-PARTY.txt); pass that file on with the app.
