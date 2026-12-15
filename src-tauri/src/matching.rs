//! Finding which recomp a downloaded game belongs to: a copy the launcher gets from a download
//! source is matched against each recomp's manifest by what the manifest checks (a file the copy
//! must hold, disc or cartridge ids, a known good dump's CRC32 and size), never by its name alone.
//!
//! The recomp registry is the Catalogue and the Library (catalog.rs, library.rs); this module only
//! says how well a folder fits one recomp's game copy, so the setup can then take it as its input.

use crate::profile::{self, GameCopy};
use std::io::Read;
use std::path::{Path, PathBuf};

/// How many files a scan looks at: a game folder can hold tens of thousands (a disc image
/// unpacked), and the copies a recomp reads are always among the first few thousand.
pub const MAX_FILES: usize = 5000;

/// Every file under a folder (breadth first, so shallow files come first), at most `max`.
pub fn files_in(dir: &Path, max: usize) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut queue = vec![dir.to_path_buf()];
    while let Some(d) = queue.first().cloned() {
        queue.remove(0);
        let Ok(read) = std::fs::read_dir(&d) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                queue.push(path);
            } else if kind.is_file() {
                out.push(path);
                if out.len() >= max {
                    return out;
                }
            }
        }
    }
    out
}

/// CRC32 of a whole file, as the dumps list it (hex, lower case in the manifest).
pub fn crc32_file(p: &Path) -> std::io::Result<u32> {
    let mut f = std::fs::File::open(p)?;
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize())
}

/// One file of the downloaded folder, as read once: its path, size and lower-case name.
#[derive(Debug, Clone)]
pub struct FileInfo {
    pub path: PathBuf,
    pub size: u64,
    pub name: String,
}

/// Every file of a folder, read once. A candidate recomp is then checked against it with no
/// more than the reads its own manifest asks for: a marker's name or a dump's size first, and
/// the file itself only when one of those says it may be the copy.
#[derive(Debug, Default)]
pub struct FileIndex {
    pub files: Vec<FileInfo>,
}

impl FileIndex {
    pub fn scan(dir: &Path, max: usize) -> FileIndex {
        let files = files_in(dir, max)
            .into_iter()
            .map(|path| {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                FileInfo { path, size, name }
            })
            .collect();
        FileIndex { files }
    }

    fn named(&self, name: &str) -> impl Iterator<Item = &FileInfo> {
        let n = name.to_lowercase();
        self.files.iter().filter(move |f| f.name == n)
    }

    fn sized(&self, size: u64) -> impl Iterator<Item = &FileInfo> {
        self.files.iter().filter(move |f| size == 0 || f.size == size)
    }

    /// The files an id or build id could be read from: disc images, ROMs and packages, at most
    /// `max` of them. Reading every file of a big folder would take minutes for nothing.
    fn maybe_image(&self, max: usize) -> Vec<&FileInfo> {
        const EXT: &[&str] = &["iso", "nup", "nx", "n64", "z64", "v64", "rom", "gcm", "wbfs", "xci", "nsp", "bin", "img", "gdi", "chd", "cso", "rvz", "wad", "xbe", "xex", "dol", "gba", "nds", "3ds", "cia", "zip", "7z"];
        self.files
            .iter()
            .filter(|f| f.path.extension().and_then(|e| e.to_str()).map(|e| EXT.contains(&e.to_lowercase().as_str())).unwrap_or(false))
            .take(max)
            .collect()
    }
}

/// The check asks for a file inside the copy and nothing more (see profile::check_copy: a
/// file's own name isn't checked, so a check like that passes on any file and means nothing).
fn only_a_marker(c: &profile::Check) -> bool {
    !c.file.is_empty() && c.xdvdfs.is_empty() && c.iso9660.is_empty() && c.nup_build_id.is_empty() && c.n64_region.is_empty() && c.n64_id.is_empty() && c.n64_rev.is_none() && c.ids.is_empty()
}

/// The best file of a folder for one recomp's copy: (points, copy). None when nothing fits.
/// 3: a known good dump (its size and CRC32 both match). 2: the manifest's own check passed.
/// Only what the manifest names is read: a marker's file name or a dump's size first, and the
/// file itself only when one of those says it may be the copy.
pub fn best_for(copy: &GameCopy, index: &FileIndex) -> Option<(u32, PathBuf)> {
    // A dump's size narrows it to a few files, and only those are read whole (their CRC32).
    for dump in &copy.dumps {
        for f in index.sized(dump.size).take(20) {
            if let Ok(c) = crc32_file(&f.path) {
                if format!("{c:08x}").eq_ignore_ascii_case(dump.crc32.trim()) {
                    return Some((3, f.path.clone()));
                }
            }
        }
    }
    if copy.check.is_empty() {
        return None;
    }
    // The check asks for a marker inside the copy: the folder that holds it is the copy. The
    // copy's own kind (an iso, say) is about the input's formats, checked again when it's picked,
    // and would refuse a folder before the marker is even looked at.
    let try_folder = |marker: &str| -> Option<(u32, PathBuf)> {
        for f in index.named(marker).take(20) {
            let parent = f.path.parent()?;
            let mut as_folder = copy.clone();
            as_folder.kind = "iso_or_folder".into();
            if profile::check_copy(&as_folder, parent).is_ok() {
                return Some((2, parent.to_path_buf()));
            }
        }
        None
    };
    if only_a_marker(&copy.check) {
        return try_folder(&copy.check.file);
    }
    // A check on a file itself (a disc or cartridge id, a build id): only plausible images are
    // read, and only the first ones.
    for f in index.maybe_image(50) {
        if profile::check_copy(copy, &f.path).is_ok() {
            return Some((2, f.path.clone()));
        }
    }
    if !copy.check.file.is_empty() {
        return try_folder(&copy.check.file);
    }
    None
}

/// A recomp's copy as the manifest describes it, if the manifest says anything to check it by
/// (otherwise any file would "match" and the association would be silent nonsense).
pub fn checkable(copy: &GameCopy) -> bool {
    copy.checks_anything()
}

fn add_name(out: &mut Vec<(String, String)>, field: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    out.push((field.to_string(), value.to_string()));
}

fn add_json_names(out: &mut Vec<(String, String)>, field: &str, value: Option<&serde_json::Value>) {
    let Some(value) = value else { return };
    if let Some(one) = value.as_str() {
        add_name(out, field, one);
        return;
    }
    let Some(many) = value.as_array() else { return };
    for item in many {
        if let Some(one) = item.as_str() {
            add_name(out, field, one);
        }
    }
}

fn repo_name(repo: &str) -> String {
    let repo = repo.trim().trim_end_matches(['/', '\\']);
    let last = repo.rsplit(['/', '\\', ':']).next().unwrap_or(repo);
    let last = last.strip_suffix(".git").unwrap_or(last);
    last.replace(['-', '_'], " ")
}

/// Names on a recomp which can identify its original game. Nothing here asserts that a source
/// title really is that game: `name_match` only offers a player-confirmed suggestion.
pub fn recomp_name_queries(entry: &serde_json::Value, name: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
    };
    add_name(&mut out, "game", text("game"));
    add_name(&mut out, "name", name);
    add_name(&mut out, "name", text("name"));
    add_name(&mut out, "alias", text("alias"));
    add_json_names(&mut out, "alias", entry.get("aliases"));
    add_json_names(&mut out, "alias", entry.get("alternate_titles"));
    add_json_names(&mut out, "alias", entry.get("alternateTitles"));
    add_name(&mut out, "alias", text("original"));
    add_name(&mut out, "alias", text("original_name"));
    add_name(&mut out, "alias", text("originalName"));
    if let Some(about) = entry.get("about") {
        if let Some(original) = about.get("name").and_then(serde_json::Value::as_str) {
            add_name(&mut out, "metadata", original);
        }
    }
    if let Some(launcher) = entry.get("launcher") {
        if let Some(original) = launcher.get("name").and_then(serde_json::Value::as_str) {
            add_name(&mut out, "metadata", original);
        }
        // An input label is prose for the player ("Your ... game files: the folder with
        // default.xex"), not the original title: using it as a name suggests unrelated games.
    }
    add_name(&mut out, "repo", &repo_name(text("repo")));
    out
}

/// The words of a game name that mean something, with the usual noise folded out: case,
/// punctuation, roman numerals ("III" is "3"), and words like "the" or "edition".
fn words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let s = s.to_lowercase().replace('&', " and ").replace(['\'', '’'], "");
    for w in s.split(|c: char| !c.is_alphanumeric()) {
        if w.is_empty() || matches!(w, "the" | "a" | "an" | "of" | "and" | "edition" | "remastered" | "enhanced" | "definitive" | "deluxe") {
            continue;
        }
        let w = match w {
            "iii" => "3",
            "ii" => "2",
            "iv" => "4",
            "vi" => "6",
            "vii" => "7",
            "viii" => "8",
            "ix" => "9",
            "v" => "5",
            other => other,
        };
        out.push(w.to_string());
    }
    out
}

/// A source title that resembles one of the recomp's names. A hint for the player to confirm,
/// never a match on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameMatch {
    pub points: u32,
    pub field: String,
    pub query: String,
}

/// Minimum `name_score` for a source title to be offered. This filters suggestions only:
/// choosing one still needs the player's confirmation, and verified matching checks the files.
pub const NAME_SUGGESTION_MIN: u32 = 50;

/// The stronger bar for offering a download, or for calling a copy a name (`metadata`) match:
/// a weak resemblance is too easy to get wrong when what is offered is a whole game to fetch.
/// A check the manifest itself makes (`verified`) has no bar, and a copy with nothing to check
/// by (`manual`) keeps the lower one, because the player is asked to set it up by hand anyway.
pub const NAME_STRONG_MIN: u32 = 70;

/// A game name taken apart once: the words that mean something (see `words`), sorted so two
/// names can be compared by what they share without either being taken apart again. A source
/// list of sixty thousand titles is compared against a recomp's names over and over, and taking
/// every title apart for every name is what made that slow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    words: Vec<String>,
}

impl Name {
    /// The name's words, ready to be compared.
    pub fn new(name: &str) -> Name {
        let mut words = words(name);
        words.sort();
        Name { words }
    }

    /// The name's meaningful words, sorted (`words` may repeat a word a title says twice).
    /// A caller indexing many titles by word reads these instead of taking titles apart again.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    /// Whether the name has this word.
    fn has(&self, word: &str) -> bool {
        self.words.binary_search_by(|w| w.as_str().cmp(word)).is_ok()
    }

    /// How alike two names are (0-100): the share of the shorter name's words the longer one
    /// has too. A hint for the player to confirm, never a match on its own.
    pub fn score(&self, other: &Name) -> u32 {
        if self.words.is_empty() || other.words.is_empty() {
            return 0;
        }
        let (small, big) = if self.words.len() <= other.words.len() { (self, other) } else { (other, self) };
        let hit = small.words.iter().filter(|w| big.has(w)).count();
        (hit * 100 / small.words.len()) as u32
    }
}

/// One name a recomp can be known by: where it came from, the name as the player sees it, and
/// its words, taken apart once.
#[derive(Debug, Clone)]
struct Query {
    field: String,
    text: String,
    name: Name,
}

/// The names a recomp can be known by, taken apart once each: the display name, the original
/// game, its aliases, the names in its metadata. Every source title is compared against them,
/// so they are not taken apart again for every title.
#[derive(Debug, Clone, Default)]
pub struct Queries {
    list: Vec<Query>,
    /// Each word to the names holding it, in list order: a name with no word in common with a
    /// title scores 0 against it, so only these can be worth offering, however many titles
    /// there are to look at.
    by_word: std::collections::HashMap<String, Vec<usize>>,
}

impl Queries {
    /// The same names, ready to be compared. A name said twice the same way (the display name
    /// is also the entry's) is kept once, with the first field it was read from.
    pub fn new(queries: &[(String, String)]) -> Queries {
        let mut list: Vec<Query> = vec![];
        for (field, text) in queries {
            let text = text.trim();
            if text.is_empty() || list.iter().any(|q| q.text == text) {
                continue;
            }
            list.push(Query { field: field.clone(), text: text.to_string(), name: Name::new(text) });
        }
        let mut by_word: std::collections::HashMap<String, Vec<usize>> = Default::default();
        for (i, q) in list.iter().enumerate() {
            for w in &q.name.words {
                let at = by_word.entry(w.clone()).or_default();
                if at.last() != Some(&i) {
                    at.push(i);
                }
            }
        }
        Queries { list, by_word }
    }

    /// Whether there is a name to compare a title with at all.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Every word any of these names is made of: the keys of `by_word`, which is also the whole
    /// set `match_title` can ever score against (a title sharing none of them scores 0). A
    /// caller scanning many recomp against many titles reads these to find the titles that
    /// could score at all, instead of comparing each title with each recomp.
    pub fn words(&self) -> Vec<&str> {
        self.by_word.keys().map(String::as_str).collect()
    }

    /// The best of these names for a title, if its score is worth offering.
    pub fn match_title(&self, title: &Name) -> Option<NameMatch> {
        // Only names sharing a word with the title can score at all. They are gathered in a
        // small stack buffer (a title meets a handful of names), each once; a tie goes to
        // the name read first, as comparing every name in list order would decide it.
        let mut small = [0usize; 64];
        let mut n = 0usize;
        let mut rest: Vec<usize> = vec![];
        for w in &title.words {
            if let Some(at) = self.by_word.get(w.as_str()) {
                for &i in at {
                    if small[..n].contains(&i) || rest.contains(&i) {
                        continue;
                    }
                    if n < small.len() {
                        small[n] = i;
                        n += 1;
                    } else {
                        rest.push(i);
                    }
                }
            }
        }
        let mut best: Option<NameMatch> = None;
        let mut best_at = usize::MAX;
        for i in small[..n].iter().copied().chain(rest.iter().copied()) {
            let q = &self.list[i];
            let points = q.name.score(title);
            if points < NAME_SUGGESTION_MIN {
                continue;
            }
            let replace = match &best {
                None => true,
                Some(old) => points > old.points || (points == old.points && i < best_at),
            };
            if replace {
                best = Some(NameMatch {
                    points,
                    field: q.field.clone(),
                    query: q.text.clone(),
                });
                best_at = i;
            }
        }
        best
    }
}

/// The best recomp name for a source title, if its score is worth offering. `queries` carries
/// (field, name) pairs: display name, original game, aliases, repo metadata, and so on.
pub fn name_match(queries: &[(String, String)], source_title: &str) -> Option<NameMatch> {
    Queries::new(queries).match_title(&Name::new(source_title))
}

/// How alike two game names are (0-100): the share of the shorter name's words the longer one
/// has too. A hint for the player to confirm, never a match on its own.
pub fn name_score(a: &str, b: &str) -> u32 {
    Name::new(a).score(&Name::new(b))
}

/// How alike a downloaded copy is to the recomp it may belong to, in levels: `verified` when
/// the manifest's own check passed on its files, `metadata` when only the names agree well
/// enough to offer it, `manual` when there is nothing to check by and the names agree at the
/// weaker bar. A name on a console the original game never ran on is no evidence at all, so
/// it decides neither name level — but a verified hit is the files speaking, and keeps its
/// level whatever the name says. None: not this recomp's copy.
pub fn copy_level(hit: bool, alike: u32, checkable: bool, console_ok: bool) -> Option<&'static str> {
    match (hit, alike) {
        (true, _) => Some("verified"),
        (false, n) if console_ok && n >= NAME_STRONG_MIN => Some("metadata"),
        (false, n) if console_ok && !checkable && n >= NAME_SUGGESTION_MIN => Some("manual"),
        _ => None,
    }
}

/// One console, said three ways: the catalog's `origin` code, the long name the metadata
/// lists ("PlayStation 2"), and the tag a source title carries ("(PS2)"). This table is the
/// one place they are kept in step, so a suggestion is never filtered by a second, drifting
/// copy of the same list. A console nobody lists here is unknown, not a different one.
///
/// Every console code our catalog uses is listed (the canonical spelling is that code), so
/// a recomp for Genesis, GameCube, PS1 and the rest filters by console like the PS2 ones
/// always did. Two readings are pinned here: a bare "PlayStation" is the PS1 — that is how
/// `ghinfo` already reads the word, and there is no unnumbered PlayStation console — and
/// "dc" in a copy's suffix is the Dreamcast, its dominant sense there. "pc" is deliberately
/// absent: "(PC)" is not a console suffix, so it filters nothing (see `title_console`).
fn console_key(raw: &str) -> Option<&'static str> {
    let s = raw.trim().trim_matches(['(', ')', '[', ']']).trim().to_lowercase();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.as_str() {
        "ps1" | "psx" | "psone" | "playstation" | "playstation 1" | "playstation1" | "playstation one" => Some("ps1"),
        "ps2" | "playstation 2" | "playstation2" => Some("ps2"),
        "ps3" | "playstation 3" | "playstation3" => Some("ps3"),
        "ps4" | "playstation 4" | "playstation4" => Some("ps4"),
        "ps5" | "playstation 5" | "playstation5" => Some("ps5"),
        "psp" | "playstation portable" => Some("psp"),
        "vita" | "ps vita" | "psvita" | "playstation vita" => Some("vita"),
        "x360" | "xbx360" | "xbox 360" | "xbox360" => Some("x360"),
        "xseries" | "xbox series" | "xbox series x" | "xbox series s" | "xbox series x/s" | "xbox series x|s" => Some("xseries"),
        "xone" | "xbox one" | "xboxone" => Some("xone"),
        "xbox" | "original xbox" => Some("xbox"),
        "switch" | "nintendo switch" => Some("switch"),
        "switch2" | "switch 2" | "switch-2" | "nintendo switch 2" | "nintendo switch2" => Some("switch2"),
        "3ds" | "nintendo 3ds" => Some("3ds"),
        "ds" | "nintendo ds" | "nds" => Some("ds"),
        "wiiu" | "wii u" | "nintendo wii u" => Some("wiiu"),
        "wii" | "nintendo wii" => Some("wii"),
        "gc" | "gamecube" | "game cube" | "nintendo gamecube" | "ngc" => Some("gc"),
        "n64" | "nintendo 64" | "nintendo64" => Some("n64"),
        "snes" | "super nintendo" | "super nes" | "super nintendo entertainment system" | "super famicom" => Some("snes"),
        "nes" | "nintendo entertainment system" | "famicom" => Some("nes"),
        "gb" | "game boy" | "gameboy" | "nintendo game boy" => Some("gb"),
        "gbc" | "game boy color" | "gameboy color" | "game boy colour" | "gameboy colour" | "nintendo game boy color" => Some("gbc"),
        "gba" | "game boy advance" | "gameboy advance" | "gameboyadvance" | "game boyadvance" | "nintendo game boy advance" => Some("gba"),
        "vb" | "virtual boy" | "nintendo virtual boy" => Some("vb"),
        "genesis" | "mega drive" | "megadrive" | "sega genesis" | "sega mega drive" | "md" => Some("genesis"),
        "s32x" | "32x" | "sega 32x" | "sega32x" => Some("s32x"),
        "saturn" | "sega saturn" => Some("saturn"),
        "dc" | "dreamcast" | "sega dreamcast" => Some("dc"),
        "gg" | "game gear" | "sega game gear" => Some("gg"),
        "amiga" | "commodore amiga" => Some("amiga"),
        "arcade" => Some("arcade"),
        "atari-2600" | "atari 2600" | "atari2600" | "2600" => Some("atari-2600"),
        "cdi" | "cd-i" | "philips cdi" | "philips cd-i" => Some("cdi"),
        "pce" | "pc engine" | "pc-engine" | "pcengine" | "turbografx-16" | "turbografx16" | "turbografx 16" | "turbografx" | "turbo grafx 16" => Some("pce"),
        "mobile" | "android" | "ios" => Some("mobile"),
        "other" => Some("other"),
        _ => None,
    }
}

/// The console a recomp targets, from its catalog entry, in the canonical spelling
/// `console_key` gives. `origin` is the one console this recomp is a recompilation for,
/// so when it is known, only that console's copies are worth suggesting:
/// `about.platforms` lists every platform the original game appeared on in the metadata,
/// which is far too broad to suggest from. The platforms are only a fallback for an entry
/// with no known `origin`. Empty when the entry names none the launcher knows: then
/// nothing is filtered, exactly as before this said anything — a recomp whose console is
/// unknown is never refused a suggestion on a guess.
pub fn accepted_consoles(entry: &serde_json::Value) -> Vec<&'static str> {
    if let Some(origin) = entry.get("origin").and_then(serde_json::Value::as_str) {
        if let Some(c) = console_key(origin) {
            return vec![c];
        }
    }
    let mut out: Vec<&'static str> = vec![];
    let mut add = |raw: &str| {
        if let Some(c) = console_key(raw) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    };
    match entry.pointer("/about/platforms") {
        Some(serde_json::Value::String(one)) => add(one),
        Some(serde_json::Value::Array(many)) => {
            for one in many {
                if let Some(one) = one.as_str() {
                    add(one);
                }
            }
        }
        _ => {}
    }
    out
}

/// The console a source title names at its end ("… (PS2)"), when it names one the launcher
/// knows. A tag that is not a known console ("(PC)", "(USA)") is not a console suffix: it
/// says nothing about what the copy is, so it filters nothing.
pub fn title_console(title: &str) -> Option<&'static str> {
    let t = title.trim();
    if let Some(inner) = t.strip_suffix(')').and_then(|t| t.rfind('(').map(|i| &t[i + 1..])) {
        return console_key(inner);
    }
    if let Some(inner) = t.strip_suffix(']').and_then(|t| t.rfind('[').map(|i| &t[i + 1..])) {
        return console_key(inner);
    }
    None
}

/// Whether a title on `console` may be offered for a game that ran on `accepted`: with no
/// accepted console known, or no console on the title, it may — a suffix-less title is the
/// copy the sources mostly carry, and filtering it out would take every suggestion with it.
pub fn console_allows(accepted: &[&'static str], console: Option<&'static str>) -> bool {
    accepted.is_empty() || console.map_or(true, |c| accepted.contains(&c))
}

/// `console_allows` for a title as written.
pub fn console_allowed(accepted: &[&'static str], title: &str) -> bool {
    console_allows(accepted, title_console(title))
}

/// One recomp's candidate, as the setup screen lists it.
pub fn describe(p: &profile::Profile) -> String {
    p.inputs.iter().find(|i| i.role == "game" || i.role == "disc").map(|i| i.label.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("recompdeck-match-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_known_dump_matches_by_size_and_crc32() {
        let d = temp("dump");
        let f = d.join("game.iso");
        std::fs::write(&f, b"hello world").unwrap();
        let index = FileIndex::scan(&d, 100);
        let crc = format!("{:08x}", crc32_file(&f).unwrap());
        let copy = GameCopy { dumps: vec![profile::Dump { name: "USA".into(), size: 11, crc32: crc.clone() }], ..Default::default() };
        assert_eq!(best_for(&copy, &index), Some((3, f.clone())));
        // Same dump, wrong CRC32: not that copy.
        let other = GameCopy { dumps: vec![profile::Dump { name: "USA".into(), size: 11, crc32: "00000000".into() }], ..Default::default() };
        assert_eq!(best_for(&other, &index), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_the_manifest_checks_matches_through_its_folder() {
        let d = temp("check");
        let f = d.join("default.xex");
        std::fs::write(&f, b"x").unwrap();
        let index = FileIndex::scan(&d, 100);
        let copy = GameCopy { check: profile::Check { file: "default.xex".into(), ..Default::default() }, ..Default::default() };
        // A marker alone: the folder that holds it is the copy the recomp reads.
        assert_eq!(best_for(&copy, &index), Some((2, d.clone())));
        let other = GameCopy { check: profile::Check { file: "other.xex".into(), ..Default::default() }, ..Default::default() };
        assert_eq!(best_for(&other, &index), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn names_are_compared_by_their_meaningful_words() {
        assert_eq!(name_score("Grand Theft Auto V Enhanced", "Grand Theft Auto V"), 100);
        assert_eq!(name_score("HellSlave II: Judgment of the Archon", "HellSlave 2 Judgment of the Archon"), 100);
        assert_eq!(name_score("The Witcher 3: Wild Hunt", "Witcher 3 Wild Hunt - Game of the Year Edition"), 100);
        assert!(name_score("Resident Evil 4", "Resident Evil 2") < 70);
        assert_eq!(name_score("", "Anything"), 0);
    }

    #[test]
    fn name_match_finds_original_game_when_display_name_differs() {
        let entry = serde_json::json!({"name": "Hell's Gate", "game": "Dante's Inferno"});
        let queries = recomp_name_queries(&entry, "Hell's Gate");
        let hit =
            name_match(&queries, "Dantes Inferno").expect("the original title is a suggestion");
        assert_eq!(hit.field, "game");
        assert_eq!(hit.query, "Dante's Inferno");
        assert_eq!(hit.points, 100);
    }

    #[test]
    fn prose_input_labels_are_not_game_names() {
        let entry = serde_json::json!({
            "name": "Hell's Gate",
            "game": "Dante's Inferno",
            "launcher": {"inputs": [{
                "id": "game",
                "label": "Your Dante's Inferno Xbox 360 game files: the folder with default.xex"
            }]}
        });
        let queries = recomp_name_queries(&entry, "Hell's Gate");
        assert!(!queries.iter().any(|(field, _)| field == "label"));
        assert!(name_match(&queries, "300k The Game").is_none());
    }

    #[test]
    fn name_match_reads_alternate_titles_and_metadata() {
        let entry = serde_json::json!({
            "name": "A Recomp",
            "aliases": ["Another Title", "A Third Name"],
            "alternate_titles": ["A Fourth Name"],
            "about": {"name": "The Original Game"},
            "launcher": {"name": "Original Game"},
            "repo": "someone/original-game-recomp"
        });
        let queries = recomp_name_queries(&entry, "A Recomp");
        assert!(name_match(&queries, "Another Title").is_some());
        assert!(name_match(&queries, "A Fourth Name").is_some());
        let hit = name_match(&queries, "The Original Game").expect("metadata title");
        assert_eq!(hit.field, "metadata");
        assert!(name_match(&queries, "Original Game").is_some());
    }

    #[test]
    fn name_match_can_return_several_ambiguous_source_titles() {
        let queries = vec![("game".to_string(), "Dante's Inferno".to_string())];
        let sources = [
            "Dantes Inferno",
            "Dantes Inferno Divine Edition",
            "Dantes Inferno (PS4)",
        ];
        let hits: Vec<NameMatch> = sources
            .iter()
            .filter_map(|title| name_match(&queries, title))
            .collect();
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn name_match_has_no_candidate_for_an_unrelated_title() {
        let queries = vec![
            ("game".to_string(), "Dante's Inferno".to_string()),
            ("name".to_string(), "Hell's Gate".to_string()),
        ];
        assert!(name_match(&queries, "Resident Evil 4").is_none());
    }

    #[test]
    fn hells_gate_matching_uses_synthetic_names_only() {
        let entry = serde_json::json!({"name": "Hell's Gate", "game": "Dante's Inferno", "repo": "florinp93/hells-gate-recomp"});
        let queries = recomp_name_queries(&entry, "Hell's Gate");
        let hit =
            name_match(&queries, "Dantes Inferno (PC)").expect("synthetic Hell's Gate fixture");
        assert_eq!(hit.query, "Dante's Inferno");
        assert!(!hit.query.contains("copyrighted"));
        assert!(name_match(&queries, "Dante's Inferno Xbox 360").is_some());
        assert!(name_match(&queries, "Dantes Inferno Xbox 360").is_some());
        assert!(name_match(&queries, "Dante's Inferno Xbox 360 - ROM").is_some());
    }

    #[test]
    fn a_verified_dump_does_not_depend_on_game_names() {
        let d = temp("dump-name-independent");
        let f = d.join("game.iso");
        std::fs::write(&f, b"synthetic test bytes").unwrap();
        let size = std::fs::metadata(&f).unwrap().len();
        let crc = format!("{:08x}", crc32_file(&f).unwrap());
        let copy = GameCopy {
            dumps: vec![profile::Dump {
                name: "Synthetic".into(),
                size,
                crc32: crc,
            }],
            ..Default::default()
        };
        // Name matching is only a way to choose what to download; verified matching reads content.
        let name_queries = vec![("name".to_string(), "An Unrelated Recomp".to_string())];
        assert!(name_match(&name_queries, "Resident Evil 4").is_none());
        assert_eq!(
            best_for(&copy, &FileIndex::scan(&d, 100)),
            Some((3, f.clone()))
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_with_nothing_to_check_is_not_matched() {
        let copy = GameCopy::default();
        assert!(!checkable(&copy));
    }

    #[test]
    fn files_come_back_breadth_first_and_stop_at_the_max() {
        let d = temp("files");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("top.bin"), b"1").unwrap();
        std::fs::write(d.join("sub").join("deep.bin"), b"2").unwrap();
        let all = files_in(&d, 10);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], d.join("top.bin"));
        assert_eq!(files_in(&d, 1).len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_best_file_of_a_folder_wins_over_a_weaker_one() {
        let d = temp("best");
        let weak = d.join("default.xex");
        std::fs::write(&weak, b"x").unwrap();
        let strong = d.join("disc.iso");
        std::fs::write(&strong, b"disc contents").unwrap();
        let crc = format!("{:08x}", crc32_file(&strong).unwrap());
        let size = std::fs::metadata(&strong).unwrap().len();
        let copy = GameCopy {
            check: profile::Check { file: "default.xex".into(), ..Default::default() },
            dumps: vec![profile::Dump { name: "USA".into(), size, crc32: crc }],
            ..Default::default()
        };
        let (points, file) = best_for(&copy, &FileIndex::scan(&d, 10)).unwrap();
        assert_eq!(points, 3);
        assert_eq!(file, strong);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_names_words_are_its_meaningful_words_sorted() {
        // The same folding `score` uses, readable by a caller indexing titles by word.
        assert_eq!(Name::new("The Witcher 3: Wild Hunt").words(), ["3", "hunt", "wild", "witcher"]);
        // And every word any query name is made of, for finding the titles that could score.
        let queries = Queries::new(&[("game".to_string(), "Original Quest Alpha".to_string()), ("name".to_string(), "Quest Recomp".to_string())]);
        let mut words = queries.words();
        words.sort();
        assert_eq!(words, ["alpha", "original", "quest", "recomp"]);
    }

    #[test]
    fn the_fast_path_agrees_with_name_match_on_every_title() {
        // The recomp's own name is not its original game's: the original is what must match.
        let entry = serde_json::json!({"name": "Quest Recomp", "game": "Original Quest Alpha Beta"});
        let queries = recomp_name_queries(&entry, "Quest Recomp");
        let titles = [
            "Original Quest Alpha Beta",
            "Original Quest Alpha",
            "Original Quest Zeta",
            "Quest Recomp",
            "An Unrelated Title Entirely",
        ];
        // Taken apart once (the fast path) and taken apart per title (`name_match`): the
        // same answer either way, weak resemblance included, before the stronger bar is put on.
        let ready = Queries::new(&queries);
        let fast: Vec<Option<NameMatch>> = titles.iter().map(|t| ready.match_title(&Name::new(t))).collect();
        let slow: Vec<Option<NameMatch>> = titles.iter().map(|t| name_match(&queries, t)).collect();
        assert_eq!(fast, slow);
        // The strong bar a download suggestion needs: the weak one ("Original Quest Zeta",
        // two of its three words) is offered by neither path past it.
        let offered = |hits: &[Option<NameMatch>]| hits.iter().flatten().filter(|h| h.points >= NAME_STRONG_MIN).count();
        assert_eq!(offered(&fast), offered(&slow));
        assert!(fast[2].as_ref().is_some_and(|h| h.points < NAME_STRONG_MIN));
        assert_eq!(fast[0].as_ref().map(|h| (h.field.as_str(), h.points)), Some(("game", 100)));
    }

    #[test]
    fn a_ps2_original_suggests_its_ps2_copy_not_its_3ds_one() {
        let entry = serde_json::json!({
            "name": "Vendetta Recomp", "game": "Def Jam Vendetta", "origin": "ps2",
            "about": {"platforms": ["PlayStation 2"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["ps2"]);
        assert!(console_allowed(&accepted, "Def Jam Vendetta (PS2)"));
        // Same title, another console: the name agrees completely, the console does not.
        assert!(!console_allowed(&accepted, "Def Jam Vendetta (3DS)"));
        assert!(!console_allowed(&accepted, "Vendetta (3DS)"));
    }

    #[test]
    fn a_title_with_no_console_suffix_is_still_suggested() {
        let entry = serde_json::json!({"origin": "ps2", "about": {"platforms": ["PlayStation 2"]}});
        let accepted = accepted_consoles(&entry);
        assert!(console_allowed(&accepted, "Def Jam Vendetta"));
        // A tag that is not a known console says nothing about the copy either.
        assert!(console_allowed(&accepted, "Def Jam Vendetta (PC)"));
    }

    #[test]
    fn a_recomp_with_no_known_console_keeps_suggesting_every_console() {
        let entry = serde_json::json!({"name": "Mystery Recomp", "game": "Some Game"});
        let accepted = accepted_consoles(&entry);
        assert!(accepted.is_empty());
        assert!(console_allowed(&accepted, "Some Game (3DS)"));
        assert!(console_allowed(&accepted, "Some Game (PS2)"));
    }

    #[test]
    fn a_verified_hit_keeps_its_level_on_the_wrong_console() {
        // The files matched a known dump: that speaks louder than the console in the name.
        assert_eq!(copy_level(true, 100, true, false), Some("verified"));
        // The same names without the files proving it: no level at all on the wrong console.
        assert_eq!(copy_level(false, 100, true, false), None);
        assert_eq!(copy_level(false, 100, true, true), Some("metadata"));
    }

    #[test]
    fn hells_gate_accepts_only_its_x360_origin() {
        let entry = serde_json::json!({
            "origin": "x360",
            "about": {"platforms": ["PlayStation 3", "PlayStation Portable", "Xbox 360"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["x360"]);
        assert!(!console_allowed(&accepted, "Dantes Inferno (PSP)"));
        assert!(console_allowed(&accepted, "Dantes Inferno (Xbox 360)"));
        assert!(console_allowed(&accepted, "Dantes Inferno"));
    }

    #[test]
    fn def_jam_vendetta_recomp_accepts_only_its_ps2_origin() {
        let entry = serde_json::json!({
            "origin": "ps2",
            "about": {"platforms": ["Nintendo GameCube", "PlayStation 2"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["ps2"]);
        assert!(console_allowed(&accepted, "Def Jam Vendetta (PS2)"));
        assert!(!console_allowed(&accepted, "Def Jam Vendetta (PSP)"));
    }

    #[test]
    fn about_platforms_are_the_fallback_when_origin_is_absent() {
        let entry = serde_json::json!({
            "about": {"platforms": ["PlayStation 3", "PlayStation Portable", "Xbox 360", "PlayStation 3"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["ps3", "psp", "x360"]);
        assert!(console_allowed(&accepted, "Dantes Inferno (PSP)"));
    }

    #[test]
    fn about_platforms_are_the_fallback_when_origin_is_unknown() {
        let entry = serde_json::json!({
            "origin": "some-unknown-console",
            "about": {"platforms": ["PlayStation 3", "Xbox 360"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["ps3", "x360"]);
    }

    #[test]
    fn title_console_reads_known_consoles_from_suffixes() {
        assert_eq!(title_console("A Game (PS Vita)"), Some("vita"));
        assert_eq!(title_console("A Game [Wii U]"), Some("wiiu"));
        assert_eq!(title_console("A Game (USA)"), None);
    }

    #[test]
    fn every_catalog_console_code_has_its_own_canonical_key() {
        // The distinct `console` values of our catalog (projects not `soon`), minus `pc`:
        // each code is its own canonical spelling, so no two consoles share a key.
        let codes = [
            "3ds", "amiga", "arcade", "atari-2600", "cdi", "dc", "ds", "gb", "gba", "gbc", "gc",
            "genesis", "gg", "mobile", "n64", "nes", "other", "pce", "ps1", "ps2", "ps3", "ps4",
            "ps5", "psp", "s32x", "saturn", "snes", "switch", "switch2", "vb", "vita", "wii",
            "wiiu", "x360", "xbox", "xone", "xseries",
        ];
        for code in codes {
            assert_eq!(console_key(code), Some(code), "{code} must be recognised");
        }
    }

    #[test]
    fn console_aliases_map_to_the_same_key_as_their_catalog_code() {
        let aliases = [
            ("Genesis", "genesis"),
            ("Mega Drive", "genesis"),
            ("MD", "genesis"),
            ("Sega Genesis", "genesis"),
            ("GameCube", "gc"),
            ("Nintendo GameCube", "gc"),
            ("NGC", "gc"),
            ("PSX", "ps1"),
            ("PlayStation", "ps1"),
            ("PlayStation 1", "ps1"),
            ("Nintendo 64", "n64"),
            ("Sega Saturn", "saturn"),
            ("Dreamcast", "dc"),
            ("Sega Dreamcast", "dc"),
            ("Super Nintendo", "snes"),
            ("Famicom", "nes"),
            ("Game Boy", "gb"),
            ("Game Boy Color", "gbc"),
            ("Game Boy Advance", "gba"),
            ("Virtual Boy", "vb"),
            ("PC Engine", "pce"),
            ("TurboGrafx-16", "pce"),
            ("32X", "s32x"),
            ("Sega 32X", "s32x"),
            ("Game Gear", "gg"),
            ("Atari 2600", "atari-2600"),
            ("Philips CD-i", "cdi"),
            ("PlayStation 5", "ps5"),
            ("Xbox One", "xone"),
            ("Xbox Series X", "xseries"),
            ("Nintendo Switch 2", "switch2"),
            ("Commodore Amiga", "amiga"),
            ("Arcade", "arcade"),
            ("Android", "mobile"),
            ("iOS", "mobile"),
            ("NDS", "ds"),
            ("Original Xbox", "xbox"),
        ];
        for (alias, canonical) in aliases {
            assert_eq!(console_key(alias), Some(canonical), "{alias}");
        }
        assert_eq!(title_console("Gunstar Heroes (Mega Drive)"), Some("genesis"));
        assert_eq!(title_console("Some Game [GameCube]"), Some("gc"));
    }

    #[test]
    fn pc_and_other_unknown_tags_are_still_not_consoles() {
        // "(PC)" is not a console suffix: it must keep filtering nothing, as must "(USA)",
        // an empty tag and a console nobody lists. A `pc` recomp therefore accepts every
        // console's copies, exactly as a recomp of unknown origin always has.
        assert_eq!(console_key("pc"), None);
        assert_eq!(console_key("(PC)"), None);
        assert_eq!(console_key(""), None);
        assert_eq!(console_key("USA"), None);
        assert_eq!(title_console("A Game (PC)"), None);
        assert_eq!(title_console("A Game (USA)"), None);
        assert_eq!(title_console("A Game"), None);
        let entry = serde_json::json!({"origin": "pc", "about": {"platforms": ["pc"]}});
        assert!(accepted_consoles(&entry).is_empty());
    }

    #[test]
    fn a_genesis_recomp_rejects_other_consoles_copies() {
        // The converted catalog shape: `origin` and `about.platforms` carry the same code.
        let entry = serde_json::json!({
            "name": "Gunstars", "game": "Gunstar Heroes", "origin": "genesis",
            "about": {"platforms": ["genesis"]}
        });
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["genesis"]);
        assert!(!console_allowed(&accepted, "Gunstar Heroes (PS3)"));
        assert!(!console_allowed(&accepted, "Gunstar Heroes (Xbox 360)"));
        assert!(!console_allowed(&accepted, "Gunstar Heroes (PS2)"));
        assert!(console_allowed(&accepted, "Gunstar Heroes (Genesis)"));
        assert!(console_allowed(&accepted, "Gunstar Heroes (Mega Drive)"));
        // No suffix, or a tag that is not a console, still says nothing: allowed.
        assert!(console_allowed(&accepted, "Gunstar Heroes"));
        assert!(console_allowed(&accepted, "Gunstar Heroes (PC)"));
    }

    #[test]
    fn a_ps2_recomp_rejects_a_genesis_copy() {
        let entry = serde_json::json!({"origin": "ps2", "about": {"platforms": ["genesis"]}});
        let accepted = accepted_consoles(&entry);
        assert_eq!(accepted, vec!["ps2"]);
        assert!(!console_allowed(&accepted, "Some Game (Genesis)"));
        assert!(console_allowed(&accepted, "Some Game (PS2)"));
    }

    #[test]
    fn a_converted_genesis_entry_is_recognised_through_the_platforms_fallback() {
        let origin_known = serde_json::json!({"origin": "genesis", "about": {"platforms": ["genesis", "ps3"]}});
        assert_eq!(accepted_consoles(&origin_known), vec!["genesis"]);
        let no_origin = serde_json::json!({"about": {"platforms": ["genesis"]}});
        assert_eq!(accepted_consoles(&no_origin), vec!["genesis"]);
        let unknown_origin = serde_json::json!({"origin": "some-unknown-console", "about": {"platforms": ["Mega Drive"]}});
        assert_eq!(accepted_consoles(&unknown_origin), vec!["genesis"]);
    }
}
