# Testing

`make test` builds an image (Rust 1.100, pinned by its digest) and runs everything in it with no network:

| Step | What |
|---|---|
| `cargo fmt --check`, `cargo clippy` | format and lint: a warning fails it |
| `cargo llvm-cov` | all tests, and every line and function of both crates covered (but the window: see below) |
| `cargo test --doc` | the code in the comments of both crates |
| `cargo doc` | the reference: a broken link fails it |
| `parity.rs` | what every recording says, against the golden files, byte for byte |

| Tests (`crates/pdigger-outdoors-sdk/tests/all`) | What they check |
|---|---|
| `recordings.rs` | every recording and damaged file of `fixtures/` gives its golden texts and data |
| `flows.rs`, `rules.rs` | what is asked for, waited and given, by simple and by advanced mode |
| `replays.rs` | calls on recordings, by `Replay`, `Yard` and `blocking::Yard` |
| `docs.rs`, `examples.rs` | every code block of the README and the tutorials, and every example, against the fake unit |
| `text.rs` | the small vectors: numbers, words, times |
| `http.rs` | real HTTP, against a small server on 127.0.0.1 |
| `package.rs` | the names of the contract, the files of the package, its version |
| the others | one part of the SDK each |

Tests of inner parts (event streams, JSON, replies of the API) are at the end of their modules in `src`.

| Tests of the views (`crates/pdigger-outdoors-viz`) | What they check |
|---|---|
| `tests/viz.rs` | the views without a window: egui contexts fed with clicks, drags, scrolls, hovers and keys; what they paint, and pictures painted in software; the viewer on the fixture recordings and on the fake unit (its thread of asks, a live place followed, its arguments) |
| the ends of the modules in `src` | the inner parts: the orbit and the faces of boxes, map areas, pictures in blocks, the Craft theme, the software painter |

The coverage run leaves out the two files that only open a window, because `eframe::run_native` needs a display and a GL
context, which the test image does not have (`--ignore-filename-regex 'crates/pdigger-outdoors-viz/src/(bin/|native\.rs)'`):
`crates/pdigger-outdoors-viz/src/native.rs` and `crates/pdigger-outdoors-viz/src/bin/pdigger-outdoors-viewer.rs`.
What the window shows is `ViewerApp::ui`, and the tests run that. `make pictures` makes the pictures of `docs/img` the
same way, from the fixture recording `yard-synthetic`.

The fixtures are made by the maintainers' tools (not published) and copied here. `MANIFEST.json` lists each file with its
sha256, and a test checks that they are the ones listed.

To run it all on your own machine, with your own Rust: `cargo install cargo-llvm-cov --version 0.9.1 --locked`, then
`make check`.

The compiler cannot read code in Markdown. So `tests/all/pages.rs` holds a copy of the pages' code, made by
`make pages`, which also writes into the pages what that code prints. A test fails when a page and the copy differ.

`cargo run --example parity -- describe <recording>` prints everything a recording says. The other languages have the
same program, and print the same.
