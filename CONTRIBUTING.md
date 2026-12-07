# Contributing

1. Change the code and its tests. Plain words in everything a person reads.
2. `make test` must pass: it runs in Docker, without a network, and asks for 100 % coverage.
3. What the SDK writes and sends is one contract for all four languages: [spec/SDK-DESIGN.md](spec/SDK-DESIGN.md). A
   change there begins in the maintainers' shared project (not published), with new golden files, and goes into all four.
4. No `unsafe` code, and a doc comment for every public name.
5. Public files hold no customer names, no addresses and no accounts.
6. Each crate carries copies of `LICENSE`, `NOTICE` and `CHANGELOG.md`:
   `cp LICENSE NOTICE CHANGELOG.md crates/pdigger-outdoors-sdk/` and the same for `crates/pdigger-outdoors-viz/`.
7. The views (`crates/pdigger-outdoors-viz`) need Rust 1.95 for egui 0.37; the SDK itself keeps to Rust 1.88. A change
   to a view comes with a test that looks at what it paints (TESTING.md), and `make pictures` for the pictures of
   `docs/img`, which show only the fixtures.
