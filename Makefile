# make test   the tests in Docker, with no network: format, lint, tests at 100 % coverage, the documents' code
#             (make test DOCKER_BUILD_FLAGS=--no-cache rebuilds the image from nothing)
# make check  the same with your own Rust (it needs cargo-llvm-cov 0.9.1)
# make pages  writes what the code of the README and the tutorials prints into them (see TESTING.md)
# make pictures  the pictures of docs/img: the viewer drawn without a window, from the recording yard-synthetic
# make viewer    the viewer on the recording yard-synthetic (it needs a display; the views need Rust 1.95)
# make clean  remove what was built

IMAGE := pdigger-outdoors-sdk-rust-test
DOCKER_BUILD_FLAGS ?=
DOCKER_RUN_FLAGS ?=

.PHONY: test image check pages pictures viewer clean

test: image
	docker run --rm --network none $(DOCKER_RUN_FLAGS) $(IMAGE)

image:
	docker build $(DOCKER_BUILD_FLAGS) -t $(IMAGE) -f Dockerfile.test .

check:
	sh scripts/test.sh

# the first run takes the code from the pages, the second one runs it
PAGES := crates/pdigger-outdoors-sdk/tests/all/pages.rs
pages:
	echo 'pub const PIECES: &[(&str, fn() -> pdigger_outdoors_sdk::Result<()>)] = &[];' > $(PAGES)
	UPDATE_PAGES=1 cargo test -q -p pdigger-outdoors-sdk --test all docs:: || true
	UPDATE_PAGES=1 cargo test -q -p pdigger-outdoors-sdk --test all docs:: || true
	cargo test -q -p pdigger-outdoors-sdk --test all docs::

pictures:
	cargo run -q -p pdigger-outdoors-viz --locked --example screenshots -- docs/img

viewer:
	cargo run -p pdigger-outdoors-viz --release --locked --bin pdigger-outdoors-viewer -- \
	  fixtures/recordings/yard-synthetic.ndjson --visit weighbridge-V000027

clean:
	cargo clean
