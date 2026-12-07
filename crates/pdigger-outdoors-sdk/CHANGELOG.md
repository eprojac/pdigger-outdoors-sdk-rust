# Changelog

## 0.1.0 - 2026-12-07

The first version: simple mode (`Yard`, `blocking::Yard`, `Replay`), advanced mode (`OutdoorsClient`), and a fake unit for
tests.

With it, the crate `pdigger-outdoors-viz` (Rust 1.95, egui 0.37): views of what the SDK gives, in the Craft look of the
pDigger Factory SDK's viewer. A camera picture with the unit's boxes, the place from above, the place in 3-D, the event
feed and visit cards; and the `pdigger-outdoors-viewer` app, which plays a recording or an hour of a unit's history, or
follows a live place. The guide is `docs/viz.md`.

The map and the 3-D view draw every vehicle in the unit's own shape (its size, else its type's; an octagon as wide as it
is when its heading is not known), one answer at a time, and never two on one spot, as the unit checks its answers: of
two whose shapes overlap by more than a quarter of the smaller one (`OVERLAP`), or cross more than 0.75 m deep
(`CROSS_M`, `cross_depth`: two long vehicles that cross in a '+' or a 'V' share little of their area), the one not seen
then is left out, or moved by 0.4 m at most (`apart`: `placed(now, metres)`, `kept_apart(rows, share, step, cross)`,
`overlap_share`). In a place whose coordinates are not metres every object is a dot and none is weighed, as at the unit.
`footprint` gives the corners as a `Vec` (four, or eight). A visit's label says each trailer's load when the unit tells
it (`trailer_facts`).

Each trailer's load: `Load::per_trailer` is a `Vec` of `TrailerLoad` (`position` `front` or `rear`, `state`, `band`,
`text`), front first, when the unit tells it of a rig of two; empty when it does not (a row without a position is left
out). A visit's `describe()` then adds `load by trailer: front trailer 50-75 % full; rear trailer not visible` when the
trailers are not loaded alike or one of them cannot be seen (`text::trailer_words`, `text::trailer_load_words`).

The doubt `pieces` (near the camera it was boxed in pieces, and the pieces were joined to it) is a note, as
`one_camera`, `stitched` and `merged` are: a visit with it can be complete, and `describe()` lists it under `note:`.

- Secrets: a message shows of an address only what lies between the last `@` and the first `?` or `#` after `://`, and
  nothing after `://` when that `@` comes after them; `ClientOptions`' `Debug` shows its address so too. An error keeps
  the HTTP library's error as its source only when that names no secret (also further down).
- Headers: blanks and tabs at the ends of a token or a header's value are not sent; a token of blanks sends no
  `Authorization`. A header's name that is no token of RFC 9110 is `invalid_param` (field `headers`) when the client is
  made.
- Recording addresses: `http://` and `https://` in any case; an address with a user or a password, a blank, a control
  character, a `\`, a host that is not plain ASCII (or an IPv6 address in brackets) or a port over 65535 is
  `invalid_param` before anything is asked. A redirect is followed only to such an address, else `transport`. Of an
  error reply at most 1 MiB of the body is read. `read_recording_async` and `Replay::open_async` read and unpack on a
  blocking thread of the runtime.
- Streams: when the unit asks to wait over 30 s before a stream is opened again, the error is given at once.
  `Streams::frames` takes an `every` of 0 to 86400 seconds, else `invalid_param` before anything is asked. What the
  `random` of `ClientOptions` gives counts as 0 when it is no number, and as 0 or 1 when it is below or above them.
- `save`: the unit's export is read as a file is (CRLF, byte order marks and blank lines too), a line of over 64 MiB is
  `decode`, and an export of another schema is `decode` with no file left. `Saved::kinds` counts a kind that is no text
  as `None`. Events without an id (or with an empty one) are told apart by their time, kind, place, stream and visit.
  The file is closed before it is named or removed.
- On a recording saved without visits, `counts` says so (`no_data`, `it was saved without them`). `Now` and `Event`
  are equal when what was read is, whichever names they were read with. Names read while another read of them failed
  are kept.
- `text::fmt` writes at most 308 decimals, and NaN or an infinity as Rust does; `text::longest` leaves out durations
  that are no number. `From<DateTime> for SystemTime` says when it panics.
- The fake unit answers as the unit does: seconds with up to 20 decimals, a page's `from` and `to` where all the data
  lies beyond the one given, a thinned path's last point, and the order in which parameters are checked.
- The viewer: a signed address of a recording (`?` or `#` after its file) opens as a recording, `http://` and `https://`
  in any case, and its title shows only the file's name. Another camera at the same time shows its own picture. Live
  events are held once and in the order of time, and move the end on; a chosen visit that changed has its way asked
  for anew. `step` stops at the first or the last time; a step or a speed that is no number, and an `advance` that is
  no number or goes back, change nothing.
- The views: what is still on one spot after four rounds of moving is left out (the less seen or sure one). The map is
  not moved or zoomed in an empty rect, nor zoomed nearer than 0.001 or further than 10^7 (the place's units); a grid
  has at most 1000 lines; an empty rect is not painted. `scene::blunt` gives no outline of under three corners, of one
  spot, or of corners that are no numbers. `Snapshot::to_png` of an image without pixels is empty, and `rasterize`
  leaves out a triangle whose corners, or a pixel whose weights, are no numbers. `picture::blocks` sums in 64 bits. Two
  `EventFeed`s in one `Ui`, a copy too, scroll each on its own. `craft::theme::semibold` is egui's proportional font
  (egui has no semibold face). The example `screenshots` takes `--blocks 0` as said, and writes a place's name into file
  names without `/`.
