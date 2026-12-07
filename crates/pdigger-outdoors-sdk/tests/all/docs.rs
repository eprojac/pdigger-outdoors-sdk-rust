//! Every piece of code in the README, the tutorials and the examples runs against a fake unit and prints what it should.
//!
//! The compiler reads the pieces from `pages.rs`, which is made from the pages and the examples. `make pages` makes it
//! again, and writes what the pieces print into the pages.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use pdigger_outdoors_sdk::testing::{FakeUnit, is_exhausted, use_fake};
use pdigger_outdoors_sdk::{OutdoorsError, Result};

use crate::pages::PIECES;
use crate::support::{Folder, frames, read, root, yard_builder, yard_file};

/// Writes `pages.rs` and what the pieces print, instead of comparing.
const UPDATE: &str = "UPDATE_PAGES";
const COMMANDS: [&str; 2] = [
    "cargo add --git https://github.com/eprojac/pdigger-outdoors-sdk-rust --tag v0.1.0 pdigger-outdoors-sdk",
    "export PDIGGER_OUTDOORS_URL=http://outdoors-orin.local:8130",
];

// ---- what the pieces use --------------------------------------------------------------------------------------------
thread_local! {
    static PRINTED: RefCell<String> = const { RefCell::new(String::new()) };
    static ARGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Takes the place of `println!`.
pub fn print(line: &str) {
    PRINTED.with_borrow_mut(|printed| {
        printed.push_str(line);
        printed.push('\n');
    });
}

/// Takes the place of `std::env::args`.
pub fn args() -> std::vec::IntoIter<String> {
    ARGS.with_borrow(Clone::clone).into_iter()
}

/// Runs a piece of async code.
pub fn block_on(piece: impl Future<Output = Result<()>>) -> Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(piece)
}

/// What a piece prints with these arguments, and how it ends. A stream of the fake that has nothing left to send is a good
/// end.
pub fn run(name: &str, args: &[&str], fake: &FakeUnit) -> (String, Result<()>) {
    let (_, piece) = PIECES.iter().find(|(known, _)| *known == name).unwrap_or_else(|| panic!("no piece {name}"));
    ARGS.set(std::iter::once(name).chain(args.iter().copied()).map(str::to_owned).collect());
    PRINTED.set(String::new());
    let using = use_fake(fake);
    let ended = piece();
    drop(using);
    let ended = ended.or_else(|error: OutdoorsError| if is_exhausted(&error) { Ok(()) } else { Err(error) });
    (PRINTED.take(), ended)
}

/// The program runs in a folder of its own, one test at a time.
pub struct InFolder {
    pub folder: Folder,
    before: PathBuf,
    _only_one: MutexGuard<'static, ()>,
}

impl InFolder {
    pub fn new() -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let only_one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let (folder, before) = (Folder::new(), std::env::current_dir().unwrap());
        std::fs::copy(yard_file(), folder.path("yard.ndjson")).unwrap();
        std::env::set_current_dir(folder.path("")).unwrap();
        Self { folder, before, _only_one: only_one }
    }
}

impl Drop for InFolder {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.before).unwrap();
    }
}

// ---- the pages ------------------------------------------------------------------------------------------------------
/// The files of a folder with this ending, by name.
fn files(folder: &str, ending: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(root().join(folder)).unwrap();
    let mut files: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
    files.retain(|path| path.extension().is_some_and(|extension| extension == ending));
    files.sort();
    files
}

fn pages() -> Vec<PathBuf> {
    let mut pages = vec![root().join("README.md")];
    pages.extend(files("docs/tutorials", "md"));
    pages
}

/// The examples; `parity` is a test tool with a test of its own.
pub fn examples() -> Vec<PathBuf> {
    let mut examples = files("crates/pdigger-outdoors-sdk/examples", "rs");
    examples.retain(|path| stem(path) != "parity");
    examples
}

/// The name of a file without its ending.
pub fn stem(path: &Path) -> String {
    path.file_stem().unwrap().to_str().unwrap().to_owned()
}

/// The name of the pieces of a page: `00-start-here.md` has `start_here_1` and so on.
fn piece_name(page: &Path, number: usize) -> String {
    let name = stem(page).to_lowercase().replace('-', "_");
    format!("{}_{number}", name.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_'))
}

/// A block of a page: its kind (`rust`, `sh`, `text`), what is in it, and what the page says it prints.
struct Block {
    kind: String,
    /// How many messages the unit has stored already, if the page says it.
    stored: Option<usize>,
    code: String,
    said: String,
    /// The line after its code, and the line after all of it.
    ends: (usize, usize),
}

fn blocks(page: &str) -> Vec<Block> {
    let lines: Vec<&str> = page.lines().collect();
    let end = |from: usize| (from..lines.len()).find(|at| lines[*at] == "```").unwrap();
    let inside = |from: usize, to: usize| lines[from..to].iter().map(|line| format!("{line}\n")).collect::<String>();
    let mut blocks = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let Some(kind) = lines[at].strip_prefix("```") else {
            at += 1;
            continue;
        };
        let mark = lines[at - 1].strip_prefix("<!-- stored=").and_then(|mark| mark.strip_suffix(" -->"));
        let close = end(at + 1);
        let mut block = Block {
            kind: kind.to_owned(),
            stored: mark.map(|mark| mark.parse().unwrap()),
            code: inside(at + 1, close),
            said: String::new(),
            ends: (close + 1, close + 1),
        };
        if kind == "rust" && lines.get(close + 1..close + 3) == Some(&["", "```text"]) {
            let close_said = end(close + 3);
            block.said = inside(close + 3, close_said);
            block.ends.1 = close_said + 1;
        }
        at = block.ends.1;
        blocks.push(block);
    }
    blocks
}

/// The page with what its pieces print.
fn updated(page: &str, blocks: &[Block], said: &[String]) -> String {
    let lines: Vec<&str> = page.lines().collect();
    let mut out = String::new();
    let mut copied = 0;
    for (block, said) in blocks.iter().filter(|block| block.kind == "rust").zip(said) {
        lines[copied..block.ends.0].iter().for_each(|line| writeln!(out, "{line}").unwrap());
        if !said.is_empty() {
            write!(out, "\n```text\n{said}```\n").unwrap();
        }
        copied = block.ends.1;
    }
    lines[copied..].iter().for_each(|line| writeln!(out, "{line}").unwrap());
    out
}

// ---- pages.rs -------------------------------------------------------------------------------------------------------
/// `pages.rs`, made from the pages and the examples.
fn made() -> String {
    let mut pieces = String::new();
    let mut names = String::new();
    let mut add = |name: String, (code, path): (String, String)| {
        pieces += &format!("\n{code}");
        names += &format!("    (\"{name}\", {path}),\n");
    };
    for page in pages() {
        let mut kept: Vec<String> = Vec::new();
        let blocks = blocks(&read(&page));
        for (i, block) in blocks.iter().filter(|block| block.kind == "rust").enumerate() {
            let name = piece_name(&page, i + 1);
            let is_program = block.code.contains("fn main()");
            add(
                name.clone(),
                if is_program { program(&name, &block.code) } else { fragment(&name, &kept, &block.code) },
            );
            kept.push(
                block.code.lines().filter(|line| is_kept(line)).map(|line| format!("{}\n", line.trim())).collect(),
            );
        }
    }
    for example in examples() {
        let code: Vec<String> =
            read(&example).lines().skip_while(|line| line.starts_with("//!")).map(line_of).collect();
        add(stem(&example), program(&stem(&example), &code.concat()));
    }
    format!(
        "// Made from the README, the tutorials and the examples (see docs.rs): `make pages` makes it again.\n\
         #![allow(clippy::items_after_test_module, clippy::type_complexity, unused_imports, unused_variables)]\n\n\
         /// Every piece of code: its name, and what runs it.\n\
         pub const PIECES: &[(&str, fn() -> pdigger_outdoors_sdk::Result<()>)] = &[\n{names}];\n\n\
         macro_rules! println {{\n    ($($arg:tt)*) => {{ crate::docs::print(&format!($($arg)*)) }};\n}}\n{pieces}"
    )
}

fn line_of(line: &str) -> String {
    format!("{line}\n")
}

/// What later pieces of a page may use.
fn is_kept(line: &str) -> bool {
    let line = line.trim();
    let names = ["use ", "let yard = ", "let unit = ", "let replay = "];
    names.iter().any(|name| line.starts_with(name)) && (line.ends_with(';') || line.contains("; //"))
}

/// A piece that is a whole program, and the path of what runs it.
fn program(name: &str, code: &str) -> (String, String) {
    let code = code.replace("std::env::args()", "crate::docs::args()");
    let run = "pub fn run() -> pdigger_outdoors_sdk::Result<()> {\n    main()\n}\n";
    (format!("mod {name} {{\n{}\n{}}}\n", indented(&code), indented(run)), format!("{name}::run"))
}

/// A piece that goes into a function, after what earlier pieces made.
fn fragment(name: &str, kept: &[String], code: &str) -> (String, String) {
    let mut body = format!("{code}Ok(())\n");
    for before in kept.iter().rev().filter(|before| !before.is_empty()) {
        body = format!("{before}{{\n{}}}\n", indented(&body));
    }
    if body.contains(".await") || body.contains("join!(") {
        body = format!("crate::docs::block_on(async {{\n{}}})\n", indented(&body));
    }
    (format!("fn {name}() -> pdigger_outdoors_sdk::Result<()> {{\n{}}}\n", indented(&body)), name.to_owned())
}

fn indented(code: &str) -> String {
    code.lines().map(|line| if line.is_empty() { "\n".to_owned() } else { format!("    {line}\n") }).collect()
}

// ---- tests ----------------------------------------------------------------------------------------------------------
#[test]
fn the_code_is_that_of_the_pages() {
    let path = root().join("crates/pdigger-outdoors-sdk/tests/all/pages.rs");
    if std::env::var_os(UPDATE).is_some() {
        std::fs::write(&path, made()).unwrap();
    }
    assert!(read(&path) == made(), "pages.rs is not what the pages and the examples say: run make pages");
}

#[test]
fn the_code_prints_what_the_pages_say() {
    for path in pages() {
        let here = InFolder::new();
        let page = read(&path);
        let blocks = blocks(&page);
        let mut said = Vec::new();
        for (i, block) in blocks.iter().filter(|block| block.kind == "rust").enumerate() {
            let name = piece_name(&path, i + 1);
            let mut builder = yard_builder().frames("cam-a", &frames()).stored_frames(25);
            if let Some(stored) = block.stored {
                builder = builder.stored(stored).stored_frames(20);
            }
            let (printed, ended) = run(&name, &[], &builder.build());
            assert!(ended.is_ok(), "{name}: {ended:?}");
            if std::env::var_os(UPDATE).is_none() {
                assert_eq!(printed, block.said, "{name}");
            }
            said.push(printed);
        }
        drop(here);
        if std::env::var_os(UPDATE).is_some() {
            std::fs::write(&path, updated(&page, &blocks, &said)).unwrap();
        } else {
            assert_eq!(updated(&page, &blocks, &said), page);
        }
    }
    assert!(PIECES.len() > 40);
}

#[test]
fn commands_are_the_known_ones() {
    for path in pages() {
        for block in blocks(&read(&path)) {
            match block.kind.as_str() {
                "rust" => {}
                "sh" => assert!(block.code.lines().all(|line| COMMANDS.contains(&line)), "{}", block.code),
                other => panic!("{}: a block of {other}", path.display()),
            }
        }
    }
}

fn documents() -> Vec<PathBuf> {
    let more = ["CHANGELOG.md", "CONTRIBUTING.md", "TESTING.md", "spec/SDK-DESIGN.md"];
    pages().into_iter().chain(more.map(|name| root().join(name))).collect()
}

#[test]
fn links_lead_to_files() {
    let mut targets = BTreeSet::new();
    for path in documents() {
        for link in read(&path).split("](").skip(1) {
            let target = link.split([')', '#']).next().unwrap();
            if !target.is_empty() && !target.starts_with("http") {
                assert!(path.parent().unwrap().join(target).exists(), "{}: {target}", path.display());
                targets.insert(target.to_owned());
            }
        }
    }
    assert!(targets.len() > 10);
}

#[test]
fn lines_are_not_too_long() {
    for path in documents() {
        let mut inside = false;
        for (number, line) in read(&path).lines().enumerate() {
            inside ^= line.starts_with("```");
            let fine = inside || line.starts_with(['|', '#']) || line.starts_with("```") || line.contains("http");
            assert!(fine || line.chars().count() <= 128, "{}:{}", path.display(), number + 1);
        }
    }
}
