#!/bin/sh
# Writes empty sources for every target of the workspace's manifests, so that Dockerfile.test can fetch and compile the
# dependencies in a layer of their own.
set -eu
mkdir -p crates/pdigger-outdoors-sdk/src crates/pdigger-outdoors-sdk/examples \
         crates/pdigger-outdoors-viz/src/bin crates/pdigger-outdoors-viz/examples
echo '//! stub' > crates/pdigger-outdoors-sdk/src/lib.rs
echo 'fn main() {}' > crates/pdigger-outdoors-sdk/examples/parity.rs
echo '//! stub' > crates/pdigger-outdoors-viz/src/lib.rs
echo 'fn main() {}' > crates/pdigger-outdoors-viz/src/bin/pdigger-outdoors-viewer.rs
# an example, so that the dependencies of the examples are compiled here too
echo 'fn main() {}' > crates/pdigger-outdoors-viz/examples/screenshots.rs
