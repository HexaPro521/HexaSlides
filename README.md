# HexaSlides

A presentation editor for Windows, written in Rust.

    cargo build --release          # target/release/hexaslides.exe
    cargo test                     # set HEXA_OUT to an existing folder to keep the test pictures
    hexaslides --convert in.pptx out.pdf    # also .pptx, .hexa, or a folder for PNGs
    hexaslides --show talk.pptx             # start presenting right away

Files are saved as `.hexa` (a zip with `document.json` and media) or `.pptx`.
Press F1 in the program for keyboard shortcuts.

Known limits: no spell check, no editing of slide masters, EMF/WMF pictures show a
placeholder, nested groups are flattened to one level.

Source: `model` (document), `render` (Direct2D), `textedit`, `pptx_read`/`pptx_write`,
`export`, `storage`, and the interface in `app/`.

To publish a version, create a draft release for its tag (`gh release create v1.0.1 --draft`),
then push the tag. GitHub builds the 64-bit, 32-bit and ARM programs and adds them to it.
