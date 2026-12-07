# Releasing

A version tag publishes `pdigger-outdoors-sdk` and `pdigger-outdoors-viz` to crates.io. The
[release workflow](.github/workflows/release.yml) also uploads viewer binaries for Linux, macOS (arm64) and Windows.
Set the repository secret `CARGO_REGISTRY_TOKEN` to a token that can publish both crates.

## Prepare the release

1. Date the version heading in `CHANGELOG.md` and copy the file into both crates with
   `for c in crates/*/; do cp CHANGELOG.md "$c"; done`.
2. Update `workspace.package.version` and the version of `pdigger-outdoors-sdk` in `workspace.dependencies` in
   `Cargo.toml`.
3. Run `cargo update -w` and include `Cargo.lock` in the release commit. Builds use `--locked`. Point the install lines
   of `README.md` and `docs/tutorials/00-start-here.md` at the new tag (`--tag`).
4. Run `make test`, commit the release files, merge to `main` and wait for CI to pass.
5. Tag that commit and push the tag. For version 0.1.0, use `git tag v0.1.0` and `git push origin v0.1.0`.

## What the workflow publishes

The workflow verifies the version, tests both crates and builds the viewer archives. It checks the release notes and
archives, runs `cargo publish --workspace --locked --dry-run` and compares any existing crate version with the
package SHA-256. A mismatch stops the job before upload.

After attaching the binaries to a draft GitHub release, it publishes the SDK first, then the viewer crate. Cargo
waits up to 60 seconds for the SDK to appear in the registry. The workflow retries up to five times at 30-second
intervals, then makes the GitHub release public.

If indexing, the second upload or the final GitHub step fails, choose **Re-run failed jobs** on the same run. The
workflow reuses the draft and skips matching crate versions already published.

## The viewer binaries

Each archive holds the viewer, `LICENSE`, `NOTICE`, `README.md` and `THIRD-PARTY-LICENSES.txt` (the licences of the
crates the binary is built from, written by `scripts/third-party-licenses.py`).

The macOS viewer is built on the runner. The Windows viewer is built on the runner with the C runtime linked
statically ([viewer-windows.yml](.github/workflows/viewer-windows.yml), `-C target-feature=+crt-static`), so it runs
without the Visual C++ Redistributable; the job fails if the binary still imports a C runtime DLL. The Linux viewer is
built in a manylinux_2_28 container ([viewer-linux.yml](.github/workflows/viewer-linux.yml), AlmaLinux 8), so it runs
on glibc 2.28 and later (RHEL 8, Debian 10, Ubuntu 20.04 and newer). The job fails if the binary needs a newer glibc.
None of the binaries is signed or notarised.

## Publish on GitHub only

Before pushing the tag, set the repository Actions variable `SDK_GITHUB_ONLY_TAG` to the full tag name, including
the leading `v`. The workflow tests the tag and builds the viewer for all three platforms. Download the three
`viewer-*` artifacts and attach the archives inside them when you publish the GitHub release. Version 0.1.0 was
released this way: it is not on crates.io.
