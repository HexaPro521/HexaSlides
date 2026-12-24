# HexaSlides

A presentation editor for Windows, Linux and macOS, written in Rust.

    cargo build --release          # target/release/hexaslides
    cargo test                     # set HEXA_OUT to an existing folder to keep the test pictures
    hexaslides --convert in.pptx out.pdf    # also .pptx, .hexa, or a folder for PNGs
    hexaslides --show talk.pptx             # start presenting right away

Files are saved as `.hexa` (a zip with `document.json` and media) or `.pptx`.
Press F1 in the program for keyboard shortcuts.

Known limits: no spell check, no editing of slide masters, EMF/WMF pictures show a
placeholder, nested groups are flattened to one level.

On Linux, building needs `libfontconfig1-dev` and `libfreetype-dev`. Fonts that a presentation
names but the computer lacks are replaced by similar ones; installing Carlito, Caladea and
Liberation keeps the line breaks of Calibri, Cambria, Arial and Times New Roman.

Source: `model` (document), `render` (drawing; `d2d` uses Direct2D on Windows, `skia` is for the
other systems and can be tried on Windows with `--features skia`), `textedit`, `pptx_read`/`pptx_write`,
`export`, `storage`, and the interface in `app/`.

To publish a version, create a draft release for its tag (`gh release create v1.0.1 --draft`),
then push the tag. GitHub builds the programs for all systems and adds them to it. Pushing a branch called
`try/linux`, `try/macos` or `try/windows` builds and checks one system without a release.

The icons outside Windows are from Phosphor (MIT license, `assets/Phosphor-LICENSE.txt`).
