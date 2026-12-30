# Notices

`engine/` is WebSfM, Copyright (c) 2026 Felix Dahle, under the MIT license, with its
third-party parts. Keep `engine/LICENSE`, `engine/THIRD_PARTY.md`, `engine/licenses/` and
`engine/src/wasm/third-party.json` with any copy of this project or its build.

The order of work in `src/engine/sparse/` follows ideas in the published design notes of Spirula
Studio (github.com/harry7557558/spirula-studio), which follow COLMAP. The code is this
project's own; none of theirs, which is under the GPL, is in here.

Interface type: Hanken Grotesk, SIL Open Font License 1.1 (`@fontsource-variable/hanken-grotesk`).
Other packages are listed in `package.json`, each under its own license.

Cutting out the object uses SAM 2.1 (tiny) by Meta, Apache License 2.0, in the ONNX files made by
the osam project (MIT, github.com/wkentaro/osam). `scripts/get-models.py` fetches them and stores
their numbers as 16 bit; nothing else is changed. Finding an object by its name uses Grounding DINO
(tiny) by IDEA Research, Apache License 2.0, which the browser loads from Hugging Face
(onnx-community/grounding-dino-tiny-ONNX) only when a word is used. Both run on ONNX Runtime Web (MIT).

`public/examples/` holds photo sets by other people under CC BY 4.0. Who made each one, where
it came from and what was changed: `public/examples/CREDITS.md`.

The rest of this project is Copyright (c) 2026 Eammon Littler, under the MIT license in `LICENSE`.
The example sets are not part of that: they keep their own licenses.

The desktop app has its own list: [`desktop/NOTICE.md`](desktop/NOTICE.md).
