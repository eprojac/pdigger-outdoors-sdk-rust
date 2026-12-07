//! [`ViewerApp`]: a place from above and in interactive 3-D, one of its cameras, the chosen visit and events, as a
//! recording or a unit has it: played back, stepped through, or followed live.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, ColorImage, Layout, Rect, RichText, Stroke, TextureHandle, TextureOptions, Ui, UiBuilder, pos2,
    vec2,
};
use pdigger_outdoors_sdk::text::{clock, day_time};
use pdigger_outdoors_sdk::{
    ClientOptions, DateTime, ErrorCode, Event, EventsQuery, Frame, FrameHistory, FramesQuery, LiveQuery, Message, Now,
    OutdoorsClient, OutdoorsError, Path, PictureQuery, Place, Replay, Result, Results, Stream, VisitReport,
    VisitsQuery, Yard,
};

use crate::craft::theme::{GUTTER, caption};
use crate::craft::{IconButton, IconButtonStyle, SplitAxis, SplitSize, Tokens, split_rect};
use crate::look::{Chosen, PALETTE, color_of};
use crate::{
    CameraBox, CameraView, EventFeed, FeedLine, Layers, MapArea, MapView, Orbit, SceneView, Trail, VisitCard, picture,
};

/// What the viewer was asked to open (its first argument).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewerInput {
    /// A recording in a file (`.ndjson` or `.ndjson.gz`), as `Yard::save` and `OutdoorsClient::record` write them.
    File(PathBuf),
    /// A recording on the web (`https://example.com/yard.ndjson.gz`).
    RecordingUrl(String),
    /// A unit (`http://outdoors-orin.local:8130`).
    Unit(String),
}

impl ViewerInput {
    /// Reads an argument: an `http(s)` address (in any case) whose path, before `?` or `#`, ends in `.ndjson` or
    /// `.ndjson.gz` is a recording on the web, any other address a unit, anything else a file.
    pub fn parse(arg: &str) -> ViewerInput {
        let path = without_query(arg);
        let recording = path.ends_with(".ndjson") || path.ends_with(".ndjson.gz");
        let web = ["http://", "https://"].iter().any(|s| arg.get(..s.len()).is_some_and(|h| h.eq_ignore_ascii_case(s)));
        match (web, recording) {
            (true, true) => ViewerInput::RecordingUrl(arg.to_owned()),
            (true, false) => ViewerInput::Unit(arg.to_owned()),
            (false, _) => ViewerInput::File(PathBuf::from(arg)),
        }
    }
}

/// How `pdigger-outdoors-viewer` is called.
pub const USAGE: &str = "usage: pdigger-outdoors-viewer [RECORDING | UNIT_URL] [--place PLACE] [--camera STREAM] \
    [--at TIME] [--visit VISIT] [--focus VISIT,VISIT] [--area X0,Y0,X1,Y1] [--view dashboard|map|3d] \
    [--preset three|top] [--mode advanced|simple] [--blocks PIXELS]";

/// Which spatial panels the native viewer shows alongside its camera, report and feed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewLayout {
    /// Both the overhead map and the interactive 3-D scene.
    #[default]
    Dashboard,
    /// A larger overhead map.
    Map,
    /// A larger 3-D scene.
    Scene,
}

/// Initial 3-D camera orientation. The viewer can orbit either preset afterwards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraPreset {
    /// Perspective from above and to one side of the place.
    #[default]
    ThreeQuarter,
    /// Look down with north up.
    Top,
}

/// What supplies the boxes over a unit's camera picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxSource {
    /// Use the nearest stored camera frame when available.
    #[default]
    Advanced,
    /// Use the boxes on the place snapshot, as the browser's simple Yard mode does.
    Simple,
}

/// What the viewer is asked to show: `pdigger-outdoors-viewer [INPUT] [--place P] [--camera S] [--at T] [--visit V]
/// [--blocks N]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewerOptions {
    /// What to open. Without it: the unit at `PDIGGER_OUTDOORS_URL`, else at the usual address.
    pub input: Option<ViewerInput>,
    /// The place, by its id or its name. Without it: the first place that has a map.
    pub place: Option<String>,
    /// The camera shown (a stream's id). Without it: the place's first.
    pub camera: Option<String>,
    /// The time shown first: a time (`2026-12-03T06:57:00Z`) or the SDK's words for one (`-15m`). Without it: the middle
    /// of `visit`, else the newest.
    pub at: Option<String>,
    /// A visit chosen from the start.
    pub visit: Option<String>,
    /// The camera's pictures in blocks of so many pixels (0: as they are), for pictures that others will see.
    pub blocks: usize,
    /// Additional visits to highlight, in palette order.
    pub focus: Vec<String>,
    /// Initial area in the place's coordinates.
    pub area: Option<MapArea>,
    /// Spatial panels visible on opening.
    pub view: ViewLayout,
    /// 3-D camera orientation on opening.
    pub preset: CameraPreset,
    /// Source of camera boxes when connected to a unit.
    pub mode: BoxSource,
}

impl ViewerOptions {
    /// Reads the arguments (without the program's name); the error says what is wrong.
    pub fn parse<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> std::result::Result<ViewerOptions, String> {
        let mut options = ViewerOptions::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let arg = arg.as_ref();
            let mut value = || args.next().map(|v| v.as_ref().to_owned()).ok_or(format!("{arg} needs a value"));
            match arg {
                "--place" => options.place = Some(value()?),
                "--camera" | "--stream" => options.camera = Some(value()?),
                "--at" => options.at = Some(value()?),
                "--visit" => options.visit = Some(value()?),
                "--blocks" => options.blocks = value()?.parse().map_err(|_| "--blocks is a number of pixels")?,
                "--focus" => options
                    .focus
                    .extend(value()?.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned)),
                "--view" => {
                    options.view = match value()?.as_str() {
                        "dashboard" => ViewLayout::Dashboard,
                        "map" => ViewLayout::Map,
                        "3d" => ViewLayout::Scene,
                        _ => return Err("--view expects dashboard, map or 3d".into()),
                    }
                }
                "--preset" => {
                    options.preset = match value()?.as_str() {
                        "three" => CameraPreset::ThreeQuarter,
                        "top" => CameraPreset::Top,
                        _ => return Err("--preset expects three or top".into()),
                    }
                }
                "--mode" => {
                    options.mode = match value()?.as_str() {
                        "advanced" => BoxSource::Advanced,
                        "simple" => BoxSource::Simple,
                        _ => return Err("--mode expects advanced or simple".into()),
                    }
                }
                "--area" => {
                    let text = value()?;
                    let values =
                        text.split(',').map(|s| s.trim().parse::<f64>()).collect::<std::result::Result<Vec<_>, _>>();
                    let area = values.ok().and_then(|v| <[f64; 4]>::try_from(v).ok());
                    let Some([x0, y0, x1, y1]) =
                        area.filter(|v| v.iter().all(|x| x.is_finite()) && v[2] > v[0] && v[3] > v[1])
                    else {
                        return Err("--area expects four finite coordinates x0,y0,x1,y1 with increasing bounds".into());
                    };
                    options.area = Some(MapArea::new([x0, y0], [x1, y1]));
                }
                _ if arg.starts_with("--") => return Err(format!("there is no option {arg}")),
                _ if options.input.is_some() => return Err(format!("one recording or unit, not also {arg}")),
                _ => options.input = Some(ViewerInput::parse(arg)),
            }
        }
        Ok(options)
    }
}

/// Playback speeds offered, in times real time.
pub const SPEEDS: [f32; 6] = [0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

/// How far a step goes (the buttons beside play, and the arrow keys), in seconds.
pub const STEP_S: f64 = 1.0;

/// How much of a unit's history a viewer holds, in seconds: half of it before and half after the time asked for, else
/// the newest.
pub const WINDOW_S: u64 = 3600;

/// Moments are asked for at whole steps of the unit (0.2 s).
const TICK_MS: i64 = 200;

/// What the viewer shows of one time: what was at the place, and what one camera saw.
#[derive(Debug, Clone)]
pub struct Moment {
    /// The time.
    pub time: DateTime,
    /// The camera whose boxes and picture these are.
    pub camera: Option<String>,
    /// What was at the place ([`Yard::at`], [`Replay::at`]); none when there was no data.
    pub now: Option<Now>,
    /// The boxes in the camera's picture: of its stored frame nearest to the time (a unit), else of the place's objects.
    pub boxes: Vec<CameraBox>,
    /// The camera's picture nearest to the time, decoded (a unit has them; a recording has none).
    pub picture: Option<ColorImage>,
    /// When that picture was taken.
    pub picture_time: Option<DateTime>,
    /// Time of the camera frame supplying its boxes.
    pub frame_time: Option<DateTime>,
    /// Recent paths sampled from the place's snapshots, in place coordinates.
    pub recent: Vec<Trail>,
}

impl Moment {
    /// What `now` says of `time`, with the boxes the place's objects have in `camera`'s picture.
    pub fn of(time: DateTime, now: Option<Now>, camera: Option<&str>) -> Moment {
        let boxes = now.as_ref().zip(camera).map_or(Vec::new(), |(now, camera)| CameraBox::of_now(now, camera));
        Moment {
            time,
            camera: camera.map(str::to_owned),
            now,
            boxes,
            picture: None,
            picture_time: None,
            frame_time: None,
            recent: Vec::new(),
        }
    }
}

/// The places a visit's object was, in the order of time.
pub type Way = Vec<(DateTime, [f64; 2])>;

/// What a camera picture is of: the time shown, the camera, and when it was taken.
type PictureOf = (DateTime, Option<String>, Option<DateTime>);

/// Where the viewer's answers come from.
enum Source {
    /// A recording: it answers at once.
    Replay(Replay),
    /// A unit: what is asked of its worker ([`serve`]), and what it answers.
    Unit(Sender<Ask>, Receiver<Answer>),
}

/// What the worker of a unit is asked.
#[derive(Debug)]
enum Ask {
    /// What was at the place at a time, and what a camera saw then.
    Moment(DateTime, Option<String>),
    /// The way of a visit ([`OutdoorsClient::path`]).
    Way(String),
    /// The report of a visit ([`Yard::visit`]).
    Visit(String),
}

/// What it answers.
enum Answer {
    Moment(Box<Moment>),
    Way(String, Way),
    Visit(Box<VisitReport>),
    Failed(String),
}

/// One camera notification, with its own frame time and the picture requested for that frame.
struct CameraUpdate {
    frame: Frame,
    picture: Option<ColorImage>,
    picture_time: Option<DateTime>,
}

struct LiveCamera {
    newest: std::sync::Arc<std::sync::Mutex<Option<CameraUpdate>>>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

/// The viewer: a top bar (step, play, speed, 3-D, camera, the time and a scrub bar) over the place from above (or in
/// 3-D), the camera's picture with its boxes, the card of the visit chosen and what happened. It plays a recording (all
/// of it in memory) or an hour of a unit's history ([`WINDOW_S`]; the unit's answers come from a thread of their own),
/// and follows a unit whose place is live. A click on a vehicle or a person chooses its visit: it is drawn in its colour
/// with its facts, its way is drawn, and its report is the card. [`ViewerApp::ui`] draws it into any `Ui`; the
/// `pdigger-outdoors-viewer` binary puts it in a window.
pub struct ViewerApp {
    title: String,
    place: Place,
    streams: Vec<Stream>,
    camera: Option<String>,
    refresh_camera: bool,
    source: Source,
    start: DateTime,
    end: DateTime,
    /// The time shown, in milliseconds (with their parts, for smooth playback).
    position: f64,
    playing: bool,
    speed: f32,
    following: bool,
    events: Vec<Event>,
    visits: Vec<VisitReport>,
    ways: HashMap<String, Vec<Way>>,
    moment: Option<Moment>,
    /// The moment asked of the unit and not answered yet.
    asked: Option<DateTime>,
    /// Asks of the unit not answered yet.
    pending: usize,
    /// The picture shown, and what it is of: the time, the camera and when it was taken.
    texture: Option<(PictureOf, TextureHandle)>,
    feed: EventFeed,
    fed: usize,
    visit_news: Vec<FeedLine>,
    fed_news: usize,
    /// The visits chosen, oldest first, with the number of their colour.
    chosen: Vec<(String, usize)>,
    hovered: Option<String>,
    view: ViewLayout,
    preset: CameraPreset,
    layers: Layers,
    framing: Option<MapArea>,
    area: Option<MapArea>,
    orbit: Option<Orbit>,
    status: Option<String>,
    live: Option<Receiver<Result<Message>>>,
    live_client: Option<OutdoorsClient>,
    live_camera: Option<LiveCamera>,
    latest_now: Option<Now>,
    latest_camera: Option<CameraUpdate>,
    mode: BoxSource,
    blocks: usize,
    /// Held only to be dropped with the app: that ends the thread that reads the live messages.
    _stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl ViewerApp {
    fn new(
        title: String,
        place: Place,
        streams: Vec<Stream>,
        source: Source,
        (start, end): (DateTime, DateTime),
    ) -> Self {
        ViewerApp {
            title,
            camera: place
                .cameras
                .first()
                .map(|camera| camera.stream.clone())
                .or_else(|| place.streams.first().cloned()),
            place,
            streams,
            refresh_camera: false,
            source,
            start: start.min(end),
            end,
            position: end.ms() as f64,
            playing: false,
            speed: 1.0,
            following: false,
            events: Vec::new(),
            visits: Vec::new(),
            ways: HashMap::new(),
            moment: None,
            asked: None,
            pending: 0,
            texture: None,
            feed: EventFeed::default(),
            fed: 0,
            visit_news: Vec::new(),
            fed_news: 0,
            chosen: Vec::new(),
            hovered: None,
            view: ViewLayout::Dashboard,
            preset: CameraPreset::ThreeQuarter,
            layers: Layers::default(),
            framing: None,
            area: None,
            orbit: None,
            status: None,
            live: None,
            live_client: None,
            live_camera: None,
            latest_now: None,
            latest_camera: None,
            mode: BoxSource::Advanced,
            blocks: 0,
            _stop: None,
        }
    }

    /// Opens what `options` name, as `pdigger-outdoors-viewer` does: a recording (a file, or at an address) is read and
    /// replayed; a unit is asked for its place, an hour of its history and, while it is live, its live messages. Waits
    /// until that is read, so call it outside an async runtime.
    pub fn open(options: &ViewerOptions) -> Result<ViewerApp> {
        match &options.input {
            Some(ViewerInput::File(path)) => {
                let name =
                    path.file_name().map_or_else(|| "recording".to_owned(), |n| n.to_string_lossy().into_owned());
                ViewerApp::of_replay(&name, Replay::open(path)?, options)
            }
            Some(ViewerInput::RecordingUrl(url)) => {
                ViewerApp::of_replay(recording_name(url), Replay::open(url)?, options)
            }
            Some(ViewerInput::Unit(url)) => ViewerApp::of_unit(url.as_str(), options),
            None => ViewerApp::of_unit(ClientOptions::new(), options),
        }
    }

    /// A viewer of a recording, read already: the place, the camera and the visit of `options`, from the time they say
    /// (else the end). The map's objects come from the recording's `now` messages (a recording of live messages,
    /// `OutdoorsClient::record`, has them), and so do the ways of the visits chosen; it has no pictures.
    pub fn of_replay(name: &str, replay: Replay, options: &ViewerOptions) -> Result<ViewerApp> {
        let place = pick_place(&replay.places()?, options.place.as_deref())?;
        let streams = replay.place(&place.id)?.streams()?.into_vec();
        let bounds = replay.bounds(Some(&place.id))?;
        let here = place.id.as_str();
        let events = replay.events(EventsQuery::new().place(here)).map(Results::into_vec).unwrap_or_default();
        let visits =
            replay.visits(VisitsQuery::new().place(here).kind("all")).map(Results::into_vec).unwrap_or_default();
        let at = match &options.at {
            Some(at) => replay.at(at.as_str(), here)?.time,
            None => None,
        };
        let ways = recorded_ways(&replay, here);
        let title = format!("{} · {name}", place.name.as_deref().unwrap_or(&place.id));
        let mut app = ViewerApp::new(title, place, streams, Source::Replay(replay), bounds);
        (app.events, app.visits, app.ways) = (events, visits, ways);
        app.begin(at, options);
        Ok(app)
    }

    /// A viewer of a unit (an address, or [`ClientOptions`]): the place, the camera and the visit of `options`, an hour
    /// of history around the time they say (else the last hour), and, while the place is live and no time or visit is
    /// asked for, its live messages. What was at the place at a time, the camera's frames and pictures, and the ways and
    /// reports of the visits chosen are asked by a thread of its own; the live messages are read by another. Both end
    /// when the viewer is dropped.
    pub fn of_unit(unit: impl Into<ClientOptions>, options: &ViewerOptions) -> Result<ViewerApp> {
        let unit = unit.into();
        let (yard, client) = (Yard::new(unit.clone())?, OutdoorsClient::new(unit)?);
        let rt = runtime();
        let place = pick_place(&rt.block_on(yard.places())?, options.place.as_deref())?;
        let here = yard.place(&place.id);
        let streams = rt.block_on(here.streams())?.into_vec();
        let visit = options.visit.as_deref().map(|v| rt.block_on(yard.visit(v))).transpose()?;
        let at = match &options.at {
            Some(at) => rt.block_on(here.at(at.as_str(), ()))?.time,
            None => None,
        };
        let newest = place.end.unwrap_or_else(DateTime::now);
        let half = Duration::from_secs(WINDOW_S / 2);
        let (from, to) = match at.or(visit.as_ref().map(middle_of)) {
            Some(centre) => (centre - half, (centre + half).min(newest)),
            None => (newest - 2 * half, newest),
        };
        let from = place.start.map_or(from, |start| from.max(start)).min(to);
        let events = rt.block_on(here.events(EventsQuery::new().since(from).until(to)))?.into_vec();
        let visits = rt.block_on(here.visits(VisitsQuery::new().kind("all").since(from).until(to)))?.into_vec();
        let (asks, asked) = channel();
        let (answer, answers) = channel();
        let worker = Unit {
            yard: yard.clone(),
            client: client.clone(),
            place: place.id.clone(),
            blocks: options.blocks,
            mode: options.mode,
            history: Default::default(),
        };
        std::thread::spawn(move || serve(worker, asked, answer));
        let title = format!(
            "{} · {}",
            place.name.as_deref().unwrap_or(&place.id),
            if options.blocks > 0 { "unit" } else { yard.url() }
        );
        // A timed recording publishes the same live messages while its cameras advance, although
        // the place correctly reports that its source is a recording.
        let advancing = place.live == Some(true) || streams.iter().any(|s| s.state.as_deref() == Some("replaying"));
        let live = advancing && options.at.is_none() && options.visit.is_none();
        let query = LiveQuery::new().place(place.id.as_str()).kinds(["visit", "event", "now"]).since(to);
        let mut app = ViewerApp::new(title, place, streams, Source::Unit(asks, answers), (from, to));
        (app.events, app.visits) = (events, visits);
        app.visits.retain(|r| Some(r.id()) != visit.as_ref().map(VisitReport::id));
        app.visits.extend(visit);
        app.begin(at, options);
        if live {
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            // `stop` is dropped with the viewer: that ends the wait of `stopped`
            let (messages, task) = live_until(client.clone(), query, stopped);
            std::thread::spawn(move || runtime().block_on(task));
            (app.live, app._stop, app.following) = (Some(messages), Some(stop), true);
            app.live_client = Some(client);
            app.subscribe_camera();
        }
        Ok(app)
    }

    /// Shows the first time: `at`, else the middle of the visit of `options`, else the newest; shows the camera of
    /// `options` and chooses its visit.
    fn begin(&mut self, at: Option<DateTime>, options: &ViewerOptions) {
        self.view = options.view;
        self.preset = options.preset;
        self.mode = options.mode;
        self.blocks = options.blocks;
        self.framing = options.area;
        self.area = options.area;
        if let Some(camera) = &options.camera {
            self.camera = Some(camera.clone());
        }
        let middle = options.visit.as_deref().and_then(|v| self.report(v)).map(middle_of);
        self.seek(at.or(middle).unwrap_or(self.end));
        if let Some(visit) = &options.visit {
            self.choose(visit);
        }
        for visit in &options.focus {
            if !self.chosen.iter().any(|(id, _)| id == visit) {
                self.choose(visit);
            }
        }
    }

    /// What is written in the top bar: the place, and the recording or the unit.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The place shown.
    pub fn place(&self) -> &Place {
        &self.place
    }

    /// The first and the last time that can be shown.
    pub fn bounds(&self) -> (DateTime, DateTime) {
        (self.start, self.end)
    }

    /// The time shown.
    pub fn time(&self) -> DateTime {
        DateTime::from_ms(self.position as i64)
    }

    /// What is shown of it, once it is there (a unit's comes a little later: [`ViewerApp::wait`]).
    pub fn moment(&self) -> Option<&Moment> {
        self.moment.as_ref()
    }

    /// The events held, oldest first.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The visits held: those of the recording, of the hour of the unit's history, and those chosen.
    pub fn visits(&self) -> &[VisitReport] {
        &self.visits
    }

    /// The report of a visit held.
    pub fn report(&self, visit: &str) -> Option<&VisitReport> {
        self.visits.iter().find(|r| r.id() == visit)
    }

    /// What happened up to the time shown.
    pub fn feed(&self) -> &EventFeed {
        &self.feed
    }

    /// The camera shown.
    pub fn camera(&self) -> Option<&str> {
        self.camera.as_deref()
    }

    /// All camera streams of the current place.
    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }

    /// Shows another camera (a stream's id).
    pub fn set_camera(&mut self, camera: Option<&str>) {
        if self.camera.as_deref() == camera {
            return;
        }
        self.camera = camera.map(str::to_owned);
        self.refresh_camera = true;
        self.texture = None;
        if let Some(moment) = &mut self.moment {
            moment.picture = None;
            moment.picture_time = None;
            moment.frame_time = None;
            moment.boxes.clear();
        }
        self.subscribe_camera();
        self.ask_moment();
    }

    /// Shows the place's next camera (the first after the last).
    pub fn next_camera(&mut self) {
        let ids = &self.place.streams;
        let next = ids.iter().position(|id| Some(id) == self.camera.as_ref()).map_or(0, |i| (i + 1) % ids.len());
        let camera = ids.get(next).cloned();
        self.set_camera(camera.as_deref());
    }

    /// The name of the camera shown.
    pub fn camera_name(&self) -> &str {
        let Some(id) = self.camera.as_deref() else { return "no camera" };
        self.streams.iter().find(|s| s.id == id).and_then(|s| s.name.as_deref()).unwrap_or(id)
    }

    /// Whether the current layout includes the interactive 3-D scene.
    pub fn three_d(&self) -> bool {
        self.view != ViewLayout::Map
    }

    /// Shows the place in 3-D, or from above.
    pub fn set_three_d(&mut self, three_d: bool) {
        self.view = if three_d { ViewLayout::Scene } else { ViewLayout::Map };
    }

    /// The current dashboard, map or scene layout.
    pub fn layout(&self) -> ViewLayout {
        self.view
    }

    /// Selects a spatial layout while keeping the current time, selection and camera.
    pub fn set_layout(&mut self, view: ViewLayout) {
        self.view = view;
    }

    /// Returns the current 3-D camera after rendering the scene or applying a preset.
    pub fn orbit(&self) -> Option<Orbit> {
        self.orbit
    }

    /// Frames the configured area with the chosen viewpoint.
    pub fn set_preset(&mut self, preset: CameraPreset) {
        self.preset = preset;
        self.orbit = Some(self.initial_orbit());
    }

    fn initial_orbit(&self) -> Orbit {
        let area = self
            .framing
            .unwrap_or_else(|| MapArea::of_place(&self.place, self.moment.as_ref().and_then(|m| m.now.as_ref())));
        let orbit = Orbit::of_area(&area);
        match self.preset {
            CameraPreset::ThreeQuarter => orbit,
            CameraPreset::Top => Orbit::top(orbit.target, orbit.distance),
        }
    }

    /// The layers common to both spatial views.
    pub fn layers(&self) -> Layers {
        self.layers
    }

    /// Change the visible layers in both spatial views.
    pub fn set_layers(&mut self, layers: Layers) {
        self.layers = layers;
    }

    /// Shows this part of the place from above (the whole place when not set; a double click shows it again).
    pub fn set_area(&mut self, area: MapArea) {
        self.area = Some(area);
        self.framing = Some(area);
    }

    /// Looks at the place in 3-D from here.
    pub fn set_orbit(&mut self, orbit: Orbit) {
        self.orbit = Some(orbit);
    }

    /// Playing (or following a live place).
    pub fn is_playing(&self) -> bool {
        self.playing || (self.live.is_some() && self.following)
    }

    /// Whether live messages come.
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// The playback speed.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Sets the playback speed (0.1 to 64 times real time); NaN leaves it as it is.
    pub fn set_speed(&mut self, speed: f32) {
        if !speed.is_nan() {
            self.speed = speed.clamp(0.1, 64.0);
        }
    }

    /// The next of [`SPEEDS`].
    pub fn cycle_speed(&mut self) {
        let next = SPEEDS.iter().position(|s| *s == self.speed).map_or(1, |i| (i + 1) % SPEEDS.len());
        self.set_speed(SPEEDS[next]);
    }

    /// The last thing that went wrong (a unit that did not answer, a live stream that ended).
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Shows time `t` (within the bounds); the feed then holds what happened up to it. Stops following a live place.
    pub fn seek(&mut self, t: DateTime) {
        self.following = false;
        self.position = t.ms().clamp(self.start.ms(), self.end.ms()) as f64;
        self.catch_up();
        self.ask_moment();
    }

    /// Moves `seconds` on (back when below 0), at most to the first or the last time; NaN does not move.
    pub fn step(&mut self, seconds: f64) {
        self.seek(DateTime::from_ms(self.time().ms().saturating_add((seconds * 1000.0) as i64)));
    }

    /// Plays or pauses (from the start when at the end); of a live place, follows what is newest or stops following it.
    pub fn play_pause(&mut self) {
        if self.live.is_some() {
            self.following = !self.following;
            return;
        }
        if !self.playing && self.time() >= self.end {
            self.seek(self.start);
        }
        self.playing = !self.playing;
    }

    /// Moves playback on by `dt` seconds of real time (at the speed), and stops at the end; shows what is newest of a
    /// live place that is followed. A `dt` below 0, or no number, does not move it.
    pub fn advance(&mut self, dt: f64) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let end = self.end.ms() as f64;
        if self.live.is_some() && self.following {
            self.position = end;
        } else if self.playing {
            self.position = (self.position + dt * 1000.0 * f64::from(self.speed)).min(end);
            self.playing = self.position < end;
        }
        self.catch_up();
        self.ask_moment();
    }

    /// The feed holds the events up to the time shown.
    fn catch_up(&mut self) {
        let time = self.time();
        let shown = self.events.partition_point(|e| e.time <= time);
        let news = self.visit_news.partition_point(|line| line.time <= time);
        if shown < self.fed || news < self.fed_news {
            self.feed.clear();
            (self.fed, self.fed_news) = (0, 0);
        }
        while self.fed < shown || self.fed_news < news {
            if self.fed < shown
                && (self.fed_news == news || self.events[self.fed].time <= self.visit_news[self.fed_news].time)
            {
                self.feed.push_event(&self.events[self.fed]);
                self.fed += 1;
            } else {
                self.feed.push(self.visit_news[self.fed_news].clone());
                self.fed_news += 1;
            }
        }
    }

    /// Shows the first coming or going (an `arrived` or a `left` event) after the time shown, and returns it.
    pub fn next_coming(&mut self) -> Option<Event> {
        let time = self.time();
        let event = self.events.iter().find(|e| is_coming(e) && e.time > time)?.clone();
        self.seek(event.time);
        Some(event)
    }

    /// Shows the last coming or going before the time shown, and returns it.
    pub fn previous_coming(&mut self) -> Option<Event> {
        let time = self.time();
        let event = self.events.iter().rev().find(|e| is_coming(e) && e.time < time)?.clone();
        self.seek(event.time);
        Some(event)
    }

    /// Chooses a visit, or lets it go when it is chosen. A chosen visit is drawn in its colour with its facts, its way is
    /// drawn, and the report of the last one chosen is the card. Six at most: a seventh lets the first go.
    pub fn choose(&mut self, visit: &str) {
        if let Some(at) = self.chosen.iter().position(|(id, _)| id == visit) {
            self.chosen.remove(at);
            return;
        }
        if self.chosen.len() == PALETTE.len() {
            self.chosen.remove(0);
        }
        let free = (0..PALETTE.len()).find(|n| self.chosen.iter().all(|(_, c)| c != n)).unwrap_or(0);
        self.chosen.push((visit.to_owned(), free));
        if !self.ways.contains_key(visit) {
            self.ask(Ask::Way(visit.to_owned()));
        }
        if self.report(visit).is_none() {
            self.ask(Ask::Visit(visit.to_owned()));
        }
    }

    /// The visits chosen, with their colours and labels.
    pub fn chosen(&self) -> Vec<Chosen> {
        let chosen = |(id, n): &(String, usize)| match self.report(id) {
            Some(report) => Chosen::new(&report.visit, *n),
            None => Chosen { visit: id.clone(), color: color_of(*n), label: id.clone() },
        };
        self.chosen.iter().map(chosen).collect()
    }

    /// The ways of the visits chosen, up to the time shown.
    pub fn trails(&self) -> Vec<Trail> {
        let time = self.time();
        self.chosen
            .iter()
            .flat_map(|(id, _)| {
                self.ways.get(id).into_iter().flatten().map(move |part| Trail {
                    visit: id.clone(),
                    points: part.iter().filter(|(t, _)| *t <= time).map(|(_, p)| *p).collect(),
                })
            })
            .collect()
    }

    /// The selected visit paths together with the preceding twenty seconds for other tracked objects.
    pub fn displayed_trails(&self) -> Vec<Trail> {
        let mut out = self.trails();
        if let Some(moment) = &self.moment {
            let has_full: std::collections::HashSet<_> =
                out.iter().filter(|t| t.points.len() >= 2).map(|t| t.visit.clone()).collect();
            out.extend(moment.recent.iter().filter(|t| !has_full.contains(&t.visit)).cloned());
        }
        out
    }

    /// Sends an ask to the unit's worker (a recording needs none).
    fn ask(&mut self, ask: Ask) {
        if let Source::Unit(asks, _) = &self.source {
            let _ = asks.send(ask);
            self.pending += 1;
        }
    }

    /// Asks for the moment of the time shown (to the unit's step), unless it is shown or one is asked already: a
    /// recording answers at once, a unit's worker later.
    fn ask_moment(&mut self) {
        let tick = DateTime::from_ms(self.time().ms().div_euclid(TICK_MS) * TICK_MS);
        let shown =
            !self.refresh_camera && self.moment.as_ref().is_some_and(|m| m.time == tick && m.camera == self.camera);
        if shown || self.asked.is_some() {
            return;
        }
        match &self.source {
            Source::Replay(replay) => {
                let now = replay.at(tick, self.place.id.as_str()).ok();
                let mut moment = Moment::of(tick, now, self.camera.as_deref());
                let from = tick - Duration::from_secs(20);
                moment.recent = self
                    .ways
                    .iter()
                    .flat_map(|(visit, parts)| parts.iter().map(move |way| (visit, way)))
                    .filter_map(|(visit, way)| {
                        let first = way.partition_point(|(at, _)| *at < from);
                        let end = way.partition_point(|(at, _)| *at <= tick);
                        (end > first + 1).then(|| Trail {
                            visit: visit.clone(),
                            points: way[first..end].iter().map(|(_, p)| *p).collect(),
                        })
                    })
                    .collect();
                moment.recent.sort_by(|a, b| a.visit.cmp(&b.visit));
                self.moment = Some(moment);
                self.refresh_camera = false;
            }
            Source::Unit(..) => {
                self.ask(Ask::Moment(tick, self.camera.clone()));
                self.asked = Some(tick);
            }
        }
    }

    /// Takes what the unit's worker and the live stream sent.
    pub fn poll(&mut self) {
        let answers: Vec<Answer> = match &self.source {
            Source::Unit(_, answers) => answers.try_iter().collect(),
            Source::Replay(_) => Vec::new(),
        };
        for answer in answers {
            self.take(answer);
        }
        self.poll_live();
        if let Some(update) = self.live_camera.as_ref().and_then(|c| c.newest.lock().unwrap().take()) {
            self.latest_camera = Some(update);
        }
        if self.following
            && let Some(moment) = &mut self.moment
        {
            if let Some(now) = &self.latest_now
                && moment.now.as_ref() != Some(now)
            {
                if self.mode == BoxSource::Simple
                    && let Some(camera) = self.camera.as_deref()
                {
                    moment.boxes = CameraBox::of_now(now, camera);
                }
                moment.now = Some(now.clone());
            }
            if let Some(update) = &self.latest_camera
                && Some(&update.frame.stream) == self.camera.as_ref()
                && (moment.frame_time != Some(update.frame.time) || moment.camera != self.camera)
            {
                moment.camera = self.camera.clone();
                moment.frame_time = Some(update.frame.time);
                moment.boxes = CameraBox::of_frame(&update.frame);
                moment.picture_time = update.picture_time;
                moment.picture.clone_from(&update.picture);
            }
        }
    }

    /// Waits (at most `timeout`) until the unit has answered all that was asked, and takes it; true when nothing is
    /// asked any more. For pictures without a window and for tests: the window takes the answers as they come.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        while self.pending > 0
            && let Source::Unit(_, answers) = &self.source
            && let Ok(answer) = answers.recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            self.take(answer);
        }
        self.pending == 0
    }

    fn take(&mut self, answer: Answer) {
        self.pending = self.pending.saturating_sub(1);
        match answer {
            Answer::Moment(moment) => {
                self.asked = None;
                if moment.camera == self.camera {
                    self.moment = Some(*moment);
                    self.refresh_camera = false;
                }
                self.ask_moment();
            }
            Answer::Way(visit, way) => {
                self.ways.insert(visit, vec![way]);
            }
            Answer::Visit(report) => match self.visits.iter_mut().find(|r| r.id() == report.id()) {
                Some(held) => *held = *report,
                None => self.visits.push(*report),
            },
            Answer::Failed(error) => self.status = Some(error),
        }
    }

    /// Takes the live messages that came: `now` moves the end on, events join the feed, a visit that changed is asked
    /// for anew.
    fn poll_live(&mut self) {
        let Some(messages) = &self.live else { return };
        let (mut fresh, mut ended) = (Vec::new(), false);
        loop {
            match messages.try_recv() {
                Ok(Ok(message)) => fresh.push(message),
                Ok(Err(error)) => self.status = Some(error.to_string()),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
        if ended {
            self.live = None;
            self.status = self.status.take().or(Some("the live stream ended".to_owned()));
        }
        // the unit sends only what is of the place; the rest (a gap in its log, ...) says nothing new here
        let place = self.place.id.clone();
        for message in fresh {
            if let Message::Now(m) = &message
                && m.now.place == place
            {
                self.end = m.now.time.map_or(self.end, |t| t.max(self.end));
                self.latest_now = Some(Now::clone(&m.now));
            }
            if let Message::Event(m) = &message
                && m.event.place.as_deref() == Some(&place)
            {
                self.hold_event(Event::clone(&m.event));
            }
            if let Message::Visit(m) = &message
                && m.visit.place.as_deref() == Some(&place)
            {
                if (self.mode == BoxSource::Advanced || m.visit.state == "closed")
                    && let Some(line) = FeedLine::message(&message)
                {
                    let end = self.visit_news.partition_point(|old| old.time <= line.time);
                    let start = self.visit_news.partition_point(|old| old.time < line.time);
                    if !self.visit_news[start..end].contains(&line) {
                        if self.feed.lines().next().is_some_and(|old| old.time > line.time) {
                            self.feed.clear();
                            (self.fed, self.fed_news) = (0, 0);
                        }
                        self.end = self.end.max(line.time);
                        self.visit_news.insert(end, line);
                    }
                }
                self.ask(Ask::Visit(m.visit.id.clone()));
                if self.chosen.iter().any(|(id, _)| *id == m.visit.id) {
                    self.ask(Ask::Way(m.visit.id.clone()));
                }
            }
        }
    }

    /// Holds a live event once (the history may hold it already), in the order of time; the end moves on to it, and a
    /// feed that is past it is filled anew.
    fn hold_event(&mut self, event: Event) {
        let from = self.events.partition_point(|e| e.time < event.time);
        let at = self.events.partition_point(|e| e.time <= event.time);
        if self.events[from..at].contains(&event) {
            return;
        }
        if at < self.fed || self.feed.lines().next().is_some_and(|old| old.time > event.time) {
            self.feed.clear();
            (self.fed, self.fed_news) = (0, 0);
        }
        self.end = self.end.max(event.time);
        self.events.insert(at, event);
    }

    /// Subscribe to the *selected* live camera. Dropping the previous stop handle cancels its stream and picture read.
    fn subscribe_camera(&mut self) {
        self.live_camera = None;
        self.latest_camera = None;
        let (Some(client), Some(camera)) = (self.live_client.clone(), self.camera.clone()) else { return };
        if self.mode == BoxSource::Simple
            || !self.streams.iter().any(|s| s.id == camera && s.state.as_deref() != Some("stored"))
        {
            return;
        }
        let newest = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = newest.clone();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let blocks = self.blocks;
        std::thread::spawn(move || {
            runtime().block_on(async move {
                let receive = async {
                    let mut frames = client.streams.frames(&camera, FramesQuery::new().every(1.0));
                    while let Some(Ok(frame)) = frames.next().await {
                        let image = client
                            .streams
                            .picture(&camera, pdigger_outdoors_sdk::api::GetStreamPicture::new().at(frame.time))
                            .await
                            .ok();
                        let picture =
                            image.as_ref().and_then(|p| picture::decode(&p.jpeg)).map(|p| picture::blocks(&p, blocks));
                        let picture_time = image.and_then(|p| p.time);
                        *slot.lock().unwrap() = Some(CameraUpdate { frame, picture, picture_time });
                    }
                };
                tokio::select! { biased; _ = stopped => {}, _ = receive => {} }
            })
        });
        self.live_camera = Some(LiveCamera { newest, _stop: stop });
    }

    /// Puts the picture of the moment shown into a texture of `ctx`, once for each time and camera.
    fn load_picture(&mut self, ctx: &egui::Context) {
        let picture =
            self.moment.as_ref().and_then(|m| Some(((m.time, m.camera.clone(), m.picture_time), m.picture.as_ref()?)));
        match picture {
            Some((of, image)) if self.texture.as_ref().is_none_or(|(held, _)| *held != of) => {
                self.texture = Some((of, ctx.load_texture("camera picture", image.clone(), TextureOptions::LINEAR)));
            }
            Some(_) => {}
            None => self.texture = None,
        }
    }

    /// Draws the viewer into `ui` (and moves playback on by the frame's `dt`). Keys: space plays and pauses, the arrows
    /// step a second, `[` and `]` show the coming or going before and after.
    pub fn ui(&mut self, ui: &mut Ui) {
        let dt = ui.input(|i| f64::from(i.stable_dt));
        let keys = [
            egui::Key::Space,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::OpenBracket,
            egui::Key::CloseBracket,
        ];
        let [space, left, right, back, on] = ui.input(|i| keys.map(|k| i.key_pressed(k)));
        self.poll();
        if let Some(view) = ui.input(|i| {
            [
                (egui::Key::Num1, ViewLayout::Dashboard),
                (egui::Key::Num2, ViewLayout::Map),
                (egui::Key::Num3, ViewLayout::Scene),
            ]
            .into_iter()
            .find_map(|(key, view)| i.key_pressed(key).then_some(view))
        }) {
            self.set_layout(view);
        }
        if ui.input(|i| i.key_pressed(egui::Key::T)) {
            self.set_preset(CameraPreset::Top);
        }
        if ui.input(|i| i.key_pressed(egui::Key::R)) {
            self.set_preset(CameraPreset::ThreeQuarter);
        }
        if self.three_d() {
            let turn = ui.input(|i| {
                vec2(
                    f32::from(i.key_down(egui::Key::E)) - f32::from(i.key_down(egui::Key::Q)),
                    f32::from(i.key_down(egui::Key::W)) - f32::from(i.key_down(egui::Key::S)),
                )
            });
            if turn != egui::Vec2::ZERO {
                let mut orbit = self.orbit.unwrap_or_else(|| self.initial_orbit());
                orbit.orbit(turn * (dt as f32).min(0.1) * 95.0);
                self.orbit = Some(orbit);
                ui.ctx().request_repaint();
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::C)) {
            self.next_camera();
        }
        if space {
            self.play_pause();
        }
        if left || right {
            self.step(if left { -STEP_S } else { STEP_S });
        }
        if back {
            self.previous_coming();
        }
        if on {
            self.next_coming();
        }
        self.advance(dt);
        if self.is_playing() || self.asked.is_some() || self.live.is_some() {
            ui.ctx().request_repaint();
        }
        self.load_picture(ui.ctx());
        let t = Tokens::get(ui.ctx());
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, t.chrome);
        let Some(areas) = Areas::of(full) else { return };
        self.top_bar(ui, areas.top, &t);
        if self.orbit.is_none() {
            self.orbit = Some(self.initial_orbit());
        }
        let (chosen, trails, lit) = (self.chosen(), self.displayed_trails(), self.hovered.clone());
        let lit = lit.as_deref();
        let now = self.moment.as_ref().and_then(|m| m.now.as_ref());
        let mut picked = None;
        let mut hovered = None;
        let (map_rect, scene_rect) = match self.view {
            ViewLayout::Dashboard => {
                let split = split_rect(areas.place, SplitAxis::Vertical, SplitSize::Ratio(0.46), GUTTER, 40.0);
                (split.map(|r| r.first), split.map(|r| r.second))
            }
            ViewLayout::Map => (Some(areas.place), None),
            ViewLayout::Scene => (None, Some(areas.place)),
        };
        if let Some(rect) = map_rect {
            panel(ui, rect, &t, "The place from above", &mut |ui| {
                let area = self.area.get_or_insert_with(|| MapArea::of_place(&self.place, now));
                let map =
                    MapView::new(&self.place, now, area).layers(self.layers).streams(&self.streams).chosen(&chosen);
                let shown = map.highlight(lit).trails(&trails).show(ui);
                if shown.response.double_clicked()
                    && let Some(home) = self.framing
                {
                    *area = home;
                }
                picked = shown.hovered.clone().filter(|_| shown.response.clicked());
                hovered = shown.hovered;
            });
        }
        if let Some(rect) = scene_rect {
            let reset = self.initial_orbit();
            panel(ui, rect, &t, "The place in 3-D", &mut |ui| {
                let orbit = self.orbit.get_or_insert(reset);
                let shown = SceneView::new(&self.place, now, orbit)
                    .streams(&self.streams)
                    .layers(self.layers)
                    .chosen(&chosen)
                    .highlight(lit)
                    .trails(&trails)
                    .interact(ui);
                if shown.response.double_clicked() {
                    *orbit = reset;
                }
                picked = picked.take().or(shown.hovered.clone().filter(|_| shown.response.clicked()));
                hovered = hovered.take().or(shown.hovered);
            });
        }
        let picture_time = self.moment.as_ref().and_then(|m| m.picture_time);
        let camera_title = match picture_time {
            Some(at) => format!("{} · picture of {}", self.camera_name(), clock(at, at)),
            None => self.camera_name().to_owned(),
        };
        panel(ui, areas.camera, &t, &camera_title, &mut |ui| {
            let boxes = self.moment.as_ref().map_or(&[][..], |m| &m.boxes);
            let stream = self.streams.iter().find(|s| Some(&s.id) == self.camera.as_ref());
            let size = stream.and_then(|s| Some([s.width?.max(1) as usize, s.height?.max(1) as usize]));
            let mut view = CameraView::new(boxes).chosen(&chosen).highlight(lit).size(size.unwrap_or([1280, 720]));
            if let Some((_, texture)) = &self.texture {
                view = view.picture(texture.id(), texture.size());
            }
            let shown = view.show(ui);
            picked = picked.take().or(shown.hovered.clone().filter(|_| shown.response.clicked()));
            hovered = hovered.take().or(shown.hovered);
        });
        let card = self.chosen.iter().rev().find_map(|(id, n)| Some((self.report(id)?, color_of(*n))));
        panel(ui, areas.card, &t, "Visit", &mut |ui| match card {
            Some((report, color)) => {
                let scroll = egui::ScrollArea::vertical().id_salt("visit-card").auto_shrink([false, false]);
                scroll.show(ui, |ui| VisitCard::new(report, color).show(ui));
            }
            None => {
                ui.label(RichText::new("Click a vehicle or a person to choose its visit").color(t.text_dim));
            }
        });
        let mut said = None;
        panel(ui, areas.feed, &t, "", &mut |ui| said = self.feed.show(ui, &chosen));
        self.hovered = hovered.or(said);
        if let Some(visit) = picked {
            self.choose(&visit);
        }
    }

    /// The top bar: back, play, on, speed, 3-D and the camera at fixed places (x 8, 40, 72, 104, 154 and 204), the scrub
    /// bar, the time, and the title on the right.
    fn top_bar(&mut self, ui: &mut Ui, rect: Rect, t: &Tokens) {
        ui.painter().rect_filled(rect, t.cr(), t.panel);
        let style = IconButtonStyle::from_tokens(t);
        let mut bar = ui.new_child(
            UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 6.0))).layout(Layout::left_to_right(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 6.0;
        let size = vec2(26.0, 26.0);
        if IconButton::new("A second back", size, &style).show(&mut bar, paint_back).clicked() {
            self.step(-STEP_S);
        }
        let playing = self.is_playing();
        let play = IconButton::new(if playing { "Pause" } else { "Play" }, size, &style).selected(playing);
        if play.show(&mut bar, move |ui, r, c| paint_play(ui, r, c, playing)).clicked() {
            self.play_pause();
        }
        if IconButton::new("A second on", size, &style).show(&mut bar, paint_forward).clicked() {
            self.step(STEP_S);
        }
        if self.live.is_some() {
            let word = RichText::new(if self.following { "LIVE" } else { "live" }).color(t.accent);
            bar.add_sized(vec2(44.0, 26.0), egui::Label::new(word));
        } else if bar.add_sized(vec2(44.0, 26.0), egui::Button::new(format!("{}x", self.speed))).clicked() {
            self.cycle_speed();
        }
        if bar
            .add_sized(vec2(44.0, 26.0), egui::Button::selectable(self.view == ViewLayout::Scene, "3-D"))
            .on_hover_text("Expand the scene or return to the dashboard")
            .clicked()
        {
            self.view = if self.view == ViewLayout::Scene { ViewLayout::Dashboard } else { ViewLayout::Scene };
        }
        let camera = egui::Button::new(self.camera_name().to_owned()).truncate();
        let camera_width = if rect.width() >= 1100.0 { 165.0 } else { 120.0 };
        if bar
            .add_sized(vec2(camera_width, 26.0), camera)
            .on_hover_text(format!("{} · next camera", self.camera_name()))
            .clicked()
        {
            self.next_camera();
        }
        let span = self.end.seconds_since(self.start);
        let mut at = self.time().seconds_since(self.start);
        bar.spacing_mut().slider_width = (rect.width() * 0.22).max(80.0);
        let slider = egui::Slider::new(&mut at, 0.0..=span.max(1.0)).show_value(false);
        if bar.add_enabled(span > 0.0, slider).changed() {
            self.seek(DateTime::from_ms(self.start.ms() + (at * 1000.0) as i64));
        }
        bar.label(RichText::new(day_time(self.time())).monospace().color(t.text_strong));
        bar.menu_button("Views", |ui| {
            for (layout, caption) in
                [(ViewLayout::Dashboard, "Dashboard"), (ViewLayout::Map, "Map only"), (ViewLayout::Scene, "3-D only")]
            {
                ui.selectable_value(&mut self.view, layout, caption);
            }
            ui.separator();
            if ui.button("Three-quarter view").clicked() {
                self.set_preset(CameraPreset::ThreeQuarter);
            }
            if ui.button("Top view · north up").clicked() {
                self.set_preset(CameraPreset::Top);
            }
            ui.separator();
            ui.label("Camera");
            let mut picked = None;
            for stream in &self.streams {
                let name = stream.name.as_deref().unwrap_or(&stream.id);
                if ui.selectable_label(self.camera.as_ref() == Some(&stream.id), name).clicked() {
                    picked = Some(stream.id.clone());
                }
            }
            if let Some(id) = picked {
                self.set_camera(Some(&id));
            }
        });
        bar.menu_button("Layers", |ui| {
            let layers = &mut self.layers;
            for (layer, name) in [
                (&mut layers.grid, "Ground grid"),
                (&mut layers.zones, "Zones"),
                (&mut layers.gates, "Gates"),
                (&mut layers.cameras, "Cameras and sight lines"),
                (&mut layers.objects, "People and vehicles"),
                (&mut layers.trails, "Paths"),
                (&mut layers.labels, "Labels"),
            ] {
                ui.checkbox(layer, name);
            }
        });
        bar.with_layout(Layout::right_to_left(Align::Center), |bar| {
            bar.label(caption(&self.title));
            if rect.width() >= 1180.0
                && let Some(now) = self.moment.as_ref().and_then(|m| m.now.as_ref())
            {
                bar.label(format!(
                    "{} vehicles · {} {}",
                    now.vehicles,
                    now.people,
                    if now.people == 1 { "person" } else { "people" }
                ));
            }
            if let Some(status) = &self.status {
                bar.label(RichText::new(status).color(t.warning));
            }
        });
    }
}

/// An address without what follows `?` or `#` (a signature, say).
fn without_query(address: &str) -> &str {
    &address[..address.find(['?', '#']).unwrap_or(address.len())]
}

/// The name of a recording at an address: its file's, without what follows `?` or `#`; else `recording`.
fn recording_name(url: &str) -> &str {
    let name = without_query(url).rsplit('/').next().unwrap_or_default();
    if name.is_empty() { "recording" } else { name }
}

/// An `arrived` or a `left` event.
fn is_coming(event: &Event) -> bool {
    matches!(event.kind.as_str(), "arrived" | "left")
}

/// The middle of a visit (its start while it is open).
fn middle_of(report: &VisitReport) -> DateTime {
    let end = report.end().unwrap_or(report.start());
    DateTime::from_ms(report.start().ms() + (end.ms() - report.start().ms()) / 2)
}

/// The place asked for (its id or its name), else the first that has a map (zones, gates, or cameras that stand
/// somewhere), else the first.
fn pick_place(places: &[Place], asked: Option<&str>) -> Result<Place> {
    let found = match asked {
        Some(asked) => places.iter().find(|p| p.id == asked || p.name.as_deref() == Some(asked)),
        None => places.iter().find(|p| has_map(p)).or(places.first()),
    };
    found.cloned().ok_or_else(|| {
        let ids: Vec<&str> = places.iter().map(|p| p.id.as_str()).collect();
        let there = if ids.is_empty() { "there is none".to_owned() } else { format!("there are {}", ids.join(", ")) };
        OutdoorsError::new(ErrorCode::NotFound, format!("no place {}: {there}", asked.unwrap_or("to show")))
    })
}

/// Whether a place has something to draw from above.
fn has_map(place: &Place) -> bool {
    !place.zones.is_empty() || !place.gates.is_empty() || place.cameras.iter().any(|c| c.x.is_some() && c.y.is_some())
}

/// Where each visit's object was in a recording's `now` messages of a place, in their order (the objects that belong to
/// no visit by their own id).
fn recorded_ways(replay: &Replay, place: &str) -> HashMap<String, Vec<Way>> {
    let mut tracks: BTreeMap<(String, String), Way> = BTreeMap::new();
    for (time, now) in replay.watch(place).flatten().filter_map(|now| Some((now.time?, now))) {
        for point in ObjectPosition::of(&now) {
            tracks.entry((point.visit, point.object)).or_default().push((time, point.position));
        }
    }
    let mut ways = HashMap::new();
    for ((visit, _), track) in tracks {
        ways.entry(visit).or_insert_with(Vec::new).push(track);
    }
    ways
}

/// The places of a visit's path, in the order of time.
fn way_of(path: &Path) -> Way {
    path.points.iter().filter_map(|p| Some((p.time, [p.x?, p.y?]))).collect()
}

/// A runtime of its own, for one thread.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime")
}

/// A unit's live messages for a viewer, and the future that reads them: spawn it on your runtime. It ends when the
/// stream ends, or at the first message after the receiver is dropped (a quiet place sends none for a long time:
/// [`live_until`] ends it at once).
pub fn live(
    client: OutdoorsClient,
    query: LiveQuery,
) -> (Receiver<Result<Message>>, impl Future<Output = ()> + Send + 'static) {
    live_until(client, query, std::future::pending::<()>())
}

/// [`live`], ending as soon as `stop` completes too, whatever it gives (the connection to the unit closes with it).
pub fn live_until(
    client: OutdoorsClient,
    query: LiveQuery,
    stop: impl Future + Send + 'static,
) -> (Receiver<Result<Message>>, impl Future<Output = ()> + Send + 'static) {
    let (tx, rx) = channel();
    let task = async move {
        let mut messages = client.live(query);
        let mut stop = std::pin::pin!(stop);
        loop {
            tokio::select! {
                biased; // a stop first: it ends the stream at once, even when messages wait
                _ = &mut stop => break,
                message = messages.next() => {
                    let Some(message) = message else { break };
                    if tx.send(message).is_err() {
                        break;
                    }
                }
            }
        }
    };
    (rx, task)
}

/// Keep the physical track key separate from its current visit. Two objects can share a visit during an uncertain join.
struct ObjectPosition {
    object: String,
    visit: String,
    position: [f64; 2],
}

impl ObjectPosition {
    fn of(now: &Now) -> Vec<Self> {
        now.objects
            .iter()
            .filter_map(|object| {
                let (x, y) = object.position()?;
                Some(Self {
                    object: object.id.clone(),
                    visit: object.visit.as_ref().unwrap_or(&object.id).clone(),
                    position: [x, y],
                })
            })
            .collect()
    }

    fn trails<'a>(points: impl IntoIterator<Item = &'a Self>) -> Vec<Trail> {
        let mut trails = BTreeMap::new();
        for point in points {
            let trail =
                trails.entry(&point.object).or_insert_with(|| Trail { visit: point.visit.clone(), points: Vec::new() });
            trail.visit.clone_from(&point.visit);
            trail.points.push(point.position);
        }
        trails.into_values().filter(|trail| trail.points.len() >= 2).collect()
    }
}

/// A unit, as the viewer's worker asks it.
struct Unit {
    yard: Yard,
    client: OutdoorsClient,
    place: String,
    blocks: usize,
    mode: BoxSource,
    history: BTreeMap<i64, Vec<ObjectPosition>>,
}

impl Unit {
    async fn answer(&mut self, ask: Ask) -> Answer {
        match ask {
            Ask::Moment(time, camera) => Answer::Moment(Box::new(self.moment(time, camera).await)),
            Ask::Way(visit) => match self.client.path(&visit, ()).await {
                Ok(path) => Answer::Way(visit, way_of(&path)),
                Err(error) => Answer::Failed(error.to_string()),
            },
            Ask::Visit(id) => match self.yard.visit(&id).await {
                Ok(report) => Answer::Visit(Box::new(report)),
                Err(error) => Answer::Failed(error.to_string()),
            },
        }
    }

    /// What was at the place at `time`; the boxes of the camera's stored frame nearest to it, and its picture.
    async fn moment(&mut self, time: DateTime, camera: Option<String>) -> Moment {
        let now = self.yard.at(time, self.place.as_str()).await.ok();
        let mut moment = Moment::of(time, now, camera.as_deref());
        moment.recent = self.recent(time, moment.now.as_ref()).await;
        if let Some(camera) = camera {
            let frame = if self.mode == BoxSource::Advanced { self.frame(&camera, time).await } else { None };
            if let Some(frame) = &frame {
                moment.boxes = CameraBox::of_frame(frame);
                moment.frame_time = Some(frame.time);
            }
            let query = PictureQuery::new().stream(camera).at(frame.map_or(time, |f| f.time));
            let found = self.yard.picture(query).await.ok();
            let image = found.as_ref().and_then(|p| picture::decode(&p.jpeg));
            moment.picture = image.map(|image| picture::blocks(&image, self.blocks));
            moment.picture_time = found.and_then(|p| p.time);
        }
        moment
    }

    /// All moving and stationary tracks in the last twenty seconds, sampled every two seconds.
    async fn recent(&mut self, time: DateTime, now: Option<&Now>) -> Vec<Trail> {
        let end = time.ms().div_euclid(2000) * 2000;
        let start = time.ms() - 20_000;
        self.history.retain(|at, _| *at >= start && *at <= end);
        for back in (0..=10).rev() {
            let at = end - back * 2000;
            if at < start || self.history.contains_key(&at) {
                continue;
            }
            let past;
            let snapshot = if at == time.ms() {
                now
            } else {
                past = self.yard.at(DateTime::from_ms(at), self.place.as_str()).await.ok();
                past.as_ref()
            };
            if let Some(snapshot) = snapshot {
                self.history.insert(at, ObjectPosition::of(snapshot));
            }
        }
        let tail = now.filter(|_| time.ms() != end).map(ObjectPosition::of).unwrap_or_default();
        ObjectPosition::trails(self.history.values().flatten().chain(&tail))
    }

    /// The camera's stored frame nearest to `time`, within one second.
    async fn frame(&self, camera: &str, time: DateTime) -> Option<Frame> {
        let near = Duration::from_secs(1);
        let query = FrameHistory::new().since(time - near).until(time + near).limit(20);
        let frames = self.client.streams.history(camera, query).take_vec(20).await.ok()?;
        frames.into_iter().min_by_key(|f| (f.time.ms() - time.ms()).abs())
    }
}

/// The worker of a unit: answers what is asked, one after the other, until the viewer is dropped.
fn serve(mut unit: Unit, asks: Receiver<Ask>, answers: Sender<Answer>) {
    let runtime = runtime();
    for ask in asks {
        let _ = answers.send(runtime.block_on(unit.answer(ask)));
    }
}

/// The viewer's layout: the top bar; the place on the left; the camera, the visit's card and the feed on the right.
struct Areas {
    top: Rect,
    place: Rect,
    camera: Rect,
    card: Rect,
    feed: Rect,
}

impl Areas {
    /// The areas of `full`; `None` when it is too small for them.
    fn of(full: Rect) -> Option<Areas> {
        let rows = split_rect(full, SplitAxis::Vertical, SplitSize::FixedFirst(40.0), GUTTER, 30.0)?;
        let main = split_rect(rows.second, SplitAxis::Horizontal, SplitSize::Ratio(0.56), GUTTER, 200.0)?;
        let right = split_rect(main.second, SplitAxis::Vertical, SplitSize::Ratio(0.5), GUTTER, 120.0)?;
        let lower = split_rect(right.second, SplitAxis::Vertical, SplitSize::Ratio(0.74), GUTTER, 60.0)?;
        Some(Areas { top: rows.first, place: main.first, camera: right.first, card: lower.first, feed: lower.second })
    }
}

/// A Craft card at `rect` with a caption (none when `title` is empty).
fn panel(ui: &mut Ui, rect: Rect, t: &Tokens, title: &str, body: &mut dyn FnMut(&mut Ui)) {
    ui.painter().rect_filled(rect, t.cr(), t.panel);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(8.0)).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect);
    if !title.is_empty() {
        child.label(caption(title));
    }
    body(&mut child);
}

fn paint_play(ui: &Ui, rect: Rect, color: Color32, playing: bool) {
    let c = rect.center();
    if playing {
        for dx in [-3.5, 3.5] {
            ui.painter().line_segment([pos2(c.x + dx, c.y - 6.0), pos2(c.x + dx, c.y + 6.0)], Stroke::new(3.0, color));
        }
    } else {
        let points = vec![pos2(c.x - 4.0, c.y - 6.0), pos2(c.x + 6.0, c.y), pos2(c.x - 4.0, c.y + 6.0)];
        ui.painter().add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

fn paint_back(ui: &Ui, rect: Rect, color: Color32) {
    let c = rect.center();
    let points = vec![pos2(c.x + 4.0, c.y - 5.0), pos2(c.x + 4.0, c.y + 5.0), pos2(c.x - 4.0, c.y)];
    ui.painter().add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

fn paint_forward(ui: &Ui, rect: Rect, color: Color32) {
    let c = rect.center();
    let points = vec![pos2(c.x - 4.0, c.y - 5.0), pos2(c.x + 4.0, c.y), pos2(c.x - 4.0, c.y + 5.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdigger_outdoors_sdk::testing::{make_event, make_visit};
    use serde_json::{Value, json};

    fn app() -> ViewerApp {
        let recording = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/recordings/yard-synthetic.ndjson");
        ViewerApp::of_replay("yard", Replay::open(recording).unwrap(), &ViewerOptions::default()).unwrap()
    }

    /// `app` reads these lines of a recording as live messages.
    fn live(app: &mut ViewerApp, lines: &[Value]) {
        let header = json!({"schema": "om3-record-1", "places": [], "streams": []});
        let lines = std::iter::once(&header).chain(lines).map(Value::to_string);
        let (sender, messages) = channel();
        for message in Replay::of_lines(lines).unwrap().messages() {
            sender.send(Ok(message.clone())).unwrap();
        }
        app.live = Some(messages);
        app.poll_live();
    }

    fn event(time: &str) -> Value {
        json!({"id": 1, "time": time, "kind": "event", "data": make_event("stopped", json!({"time": time}))})
    }

    #[test]
    fn recent_paths_do_not_join_two_tracks_when_the_visit_id_is_shared() {
        let first = Now::from_value(&json!({"place":"yard","objects":[
            {"id":"a","visit":"old","position":{"x":1.0,"y":2.0}},
            {"id":"b","visit":"same","position":{"x":12.0,"y":3.0}},
            {"id":"no-position"}
        ]}))
        .unwrap();
        let next = Now::from_value(&json!({"place":"yard","objects":[
            {"id":"a","visit":"same","position":{"x":2.0,"y":2.5}},
            {"id":"b","visit":"same","position":{"x":13.0,"y":3.5}},
            {"id":"new","position":{"x":20.0,"y":3.0}}
        ]}))
        .unwrap();
        let points = [ObjectPosition::of(&first), ObjectPosition::of(&next)];
        let paths = ObjectPosition::trails(points.iter().flatten());
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].visit, "same");
        assert_eq!(paths[0].points, [[1., 2.], [2., 2.5]]);
        assert_eq!(paths[1].points, [[12., 3.], [13., 3.5]]);
    }

    #[test]
    fn recorded_trails_keep_concurrent_objects_apart_before_and_after_selection() {
        let first = "2026-12-03T06:57:00Z";
        let last = "2026-12-03T06:57:02Z";
        let record = |time, x: i32| {
            json!({
            "time":time,"kind":"now","data":{"time":time,"place":"yard","objects":[
                {"id":"yard-A","visit":"yard-V","position":{"x":x,"y":0}},
                {"id":"yard-B","visit":"yard-V","position":{"x":x+40,"y":5}}
            ]}})
        };
        let header = json!({"schema":"om3-record-1","places":[{"id":"yard","streams":[]}],"streams":[]});
        let rows = [header, record(first, 0), record(last, 1)];
        let replay = Replay::of_lines(rows.iter().map(Value::to_string)).unwrap();
        let mut viewer = ViewerApp::of_replay("yard", replay, &ViewerOptions::default()).unwrap();
        viewer.seek(DateTime::parse(last).unwrap());
        let check = |lines: Vec<Trail>| {
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0].points, vec![[0., 0.], [1., 0.]]);
            assert_eq!(lines[1].points, vec![[40., 5.], [41., 5.]]);
        };
        check(viewer.displayed_trails());
        viewer.choose("yard-V");
        check(viewer.displayed_trails());
        assert!(viewer.streams().is_empty());
    }

    #[test]
    fn fresh_snapshots_replace_simple_boxes_and_preserve_paused_or_unrelated_cameras() {
        let mut app = app();
        let now = Now::from_value(&json!({"place":"weighbridge","time":"2026-12-03T07:00:20Z","objects":[]})).unwrap();
        app.set_camera(Some("cam-a"));
        app.set_camera(Some("cam-a"));
        app.mode = BoxSource::Simple;
        app.following = true;
        app.latest_now = Some(now.clone());
        app.poll();
        assert_eq!(app.moment().unwrap().now.as_ref(), Some(&now));
        assert!(app.moment().unwrap().boxes.is_empty());
        app.mode = BoxSource::Advanced;
        let later =
            Now::from_value(&json!({"place":"weighbridge","time":"2026-12-03T07:00:21Z","objects":[]})).unwrap();
        app.latest_now = Some(later.clone());
        app.poll();
        assert_eq!(app.moment().unwrap().now.as_ref(), Some(&later));
        app.moment = None;
        app.set_camera(None);
        assert!(app.camera().is_none());
    }

    #[test]
    fn the_current_camera_frame_is_applied_once_and_other_streams_cannot_replace_it() {
        let mut viewer = app();
        viewer.set_camera(Some("cam-a"));
        let frame = |camera: &str| {
            Frame::from_value(&json!({
                "time":"2026-12-03T07:00:20Z","g":11,"stream":camera,"objects":[]
            }))
            .unwrap()
        };
        let current = frame("cam-a");
        let time = current.time;
        let (stop, _stopped) = tokio::sync::oneshot::channel();
        let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(CameraUpdate {
            frame: current,
            picture_time: Some(time),
            picture: None,
        })));
        let (ask, _requests) = channel();
        let (answer, replies) = channel();
        answer.send(Answer::Failed("camera request expired".into())).unwrap();
        viewer.source = Source::Unit(ask, replies);
        viewer.following = true;
        viewer.live_camera = Some(LiveCamera { newest: slot.clone(), _stop: stop });
        viewer.poll();
        assert_eq!(viewer.status(), Some("camera request expired"));
        assert_eq!(viewer.moment().unwrap().frame_time, Some(time));
        assert_eq!(viewer.moment().unwrap().picture_time, Some(time));
        viewer.poll();
        assert_eq!(viewer.moment().unwrap().frame_time, Some(time));
        *slot.lock().unwrap() = Some(CameraUpdate { frame: frame("cam-b"), picture: None, picture_time: None });
        viewer.poll();
        assert_eq!(viewer.moment().unwrap().picture_time, Some(time));
    }

    #[test]
    fn delayed_and_repeated_closed_visit_messages_maintain_one_ordered_feed_entry() {
        let mut app = app();
        let late = DateTime::parse("2026-12-03T08:02:00Z").unwrap();
        app.feed.push(FeedLine { time: late, text: "Later event".into(), visit: None, kind: "stopped".into() });
        let visit = make_visit(json!({"id":"weighbridge-V009999","end":"2026-12-03T07:00:21Z"}));
        let update =
            json!({"id":3,"time":"2026-12-03T07:00:21Z","kind":"visit","data":{"change":"closed","visit":visit}});
        app.mode = BoxSource::Simple;
        let open = json!({"id":4,"time":"2026-12-03T07:00:22Z","kind":"visit","data":{"change":"updated","visit":make_visit(json!({"id":"weighbridge-V008888","end":null}))}});
        live(&mut app, &[update.clone(), update, open]);
        assert_eq!(
            app.visit_news.iter().filter(|line| line.visit.as_deref() == Some("weighbridge-V009999")).count(),
            1
        );
        assert!(app.feed.is_empty());
    }

    #[test]
    fn a_recent_trail_handles_a_place_with_no_observations_and_no_selected_camera() {
        let fake = pdigger_outdoors_sdk::testing::FakeUnit::new();
        let mut unit = Unit {
            yard: Yard::new(fake.options()).unwrap(),
            client: OutdoorsClient::new(fake.options()).unwrap(),
            place: "unrecorded-yard".into(),
            blocks: 0,
            mode: BoxSource::Advanced,
            history: Default::default(),
        };
        let at = DateTime::parse("2026-12-03T06:57:02Z").unwrap();
        assert!(runtime().block_on(unit.recent(at, None)).is_empty());
        let position = |x| {
            Now::from_value(&json!({"place":"unrecorded-yard","objects":[
                {"id":"a","visit":"a","position":{"x":x,"y":1.0}}
            ]}))
            .unwrap()
        };
        let before = position(2.);
        let after = position(3.);
        assert!(runtime().block_on(unit.recent(at, Some(&before))).is_empty());
        let next = DateTime::from_ms(at.ms() + 2200);
        let trails = runtime().block_on(unit.recent(next, Some(&after)));
        assert_eq!(trails.len(), 1);
        assert_eq!(trails[0].points, [[2., 1.], [3., 1.]]);
        let mut viewer = app();
        viewer.live_client = Some(unit.client);
        viewer.set_camera(Some("cam-a"));
        viewer.mode = BoxSource::Simple;
        viewer.subscribe_camera();
        assert!(viewer.live_camera.is_none());
        viewer.set_camera(None);
        viewer.following = true;
        viewer.latest_now =
            Some(Now::from_value(&json!({"place":"weighbridge","time":"2026-12-03T07:00:22Z","objects":[]})).unwrap());
        viewer.poll();
        assert!(viewer.moment().unwrap().boxes.is_empty());
    }

    #[test]
    fn a_live_clock_advances_and_a_stream_error_survives_disconnect() {
        let mut app = app();
        let latest = "2026-12-03T08:00:00Z";
        live(
            &mut app,
            &[json!({
                "time": latest, "kind": "now",
                "data": {"place": "weighbridge", "time": latest, "objects": []}
            })],
        );
        assert_eq!(app.bounds().1, DateTime::parse(latest).unwrap());

        let (sender, messages) = channel();
        let failure = OutdoorsError::new(ErrorCode::Transport, "fixture connection closed");
        let reason = failure.to_string();
        sender.send(Err(failure)).unwrap();
        drop(sender);
        app.live = Some(messages);
        app.poll();
        assert!(!app.is_live());
        assert_eq!(app.status(), Some(reason.as_str()));
    }

    #[test]
    fn a_picture_of_another_camera_at_the_same_time_is_loaded() {
        let (mut app, ctx) = (app(), egui::Context::default());
        let mut loaded = Vec::new();
        for camera in ["cam-a", "cam-a", "cam-b"] {
            let mut moment = Moment::of(app.time(), None, Some(camera));
            moment.picture = Some(ColorImage::new([1, 1], vec![Color32::WHITE]));
            app.moment = Some(moment);
            app.load_picture(&ctx);
            loaded.push(app.texture.as_ref().map(|(_, texture)| texture.id()));
        }
        assert!(loaded[0].is_some() && loaded[0] == loaded[1], "{loaded:?}");
        assert_ne!(loaded[1], loaded[2], "the other camera's picture");
    }

    #[test]
    fn live_events_are_held_once_in_the_order_of_time() {
        let mut app = app();
        let (count, end) = (app.events().len(), app.bounds().1);
        app.seek(end);
        let held = app.events()[3].to_value();
        let again = json!({"id": 1, "time": held["time"], "kind": "event", "data": held});
        live(&mut app, &[again, event("2026-12-03T06:00:00Z"), event("2026-12-03T06:00:00Z")]);
        assert_eq!(app.events().len(), count + 1, "each once");
        assert!(app.events().is_sorted_by_key(|e| e.time));
        assert!(app.feed().is_empty(), "the feed was past the new one: it is filled anew");
        app.seek(end);
        assert_eq!(app.feed().len(), count + 1);
        live(&mut app, &[event("2026-12-03T07:00:05Z")]);
        assert_eq!(app.bounds().1, DateTime::parse("2026-12-03T07:00:05Z").unwrap(), "the end moves on to it");
    }

    #[test]
    fn a_chosen_visit_that_changed_has_its_way_asked_for_anew() {
        let mut app = app();
        let (asks, asked) = channel();
        app.source = Source::Unit(asks, channel().1);
        app.chosen = vec![("weighbridge-V000027".to_owned(), 0)];
        let visit = |id: &str| {
            let data = json!({"change": "updated", "visit": make_visit(json!({"id": id, "end": null}))});
            json!({"id": 1, "time": "2026-12-03T06:59:00Z", "kind": "visit", "data": data})
        };
        live(&mut app, &[visit("weighbridge-V000027"), visit("weighbridge-V000031")]);
        let sent: Vec<String> = asked.try_iter().map(|ask| format!("{ask:?}")).collect();
        let (chosen, other) = ("\"weighbridge-V000027\"", "\"weighbridge-V000031\"");
        assert_eq!(sent, [format!("Visit({chosen})"), format!("Way({chosen})"), format!("Visit({other})")]);
    }

    #[test]
    fn a_recording_at_an_address_is_named_by_its_file() {
        assert_eq!(recording_name("https://x.test/yards/a.ndjson.gz?sig=secret/x#part"), "a.ndjson.gz");
        assert_eq!(recording_name("https://x.test/"), "recording");
    }
}
