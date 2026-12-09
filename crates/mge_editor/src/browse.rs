//! What the asset browser lists: an index of the project that is searched,
//! filtered and sorted without touching the disk again.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    hash::Hash,
    time::{Instant, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::project::{self, Project, Usage};

/// Seconds between two counts of what uses what.
const USAGE_EVERY: f32 = 3.0;
/// Longer texts are only matched up to here.
const MATCH_LIMIT: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Material,
    Prefab,
    Interface,
    Model,
    Animation,
    Behavior,
    Texture,
    Sound,
    Cue,
    Effect,
    SpriteSheet,
    Shader,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 13] = [
        Kind::Material,
        Kind::Prefab,
        Kind::Interface,
        Kind::Model,
        Kind::Animation,
        Kind::Behavior,
        Kind::Texture,
        Kind::Sound,
        Kind::Cue,
        Kind::Effect,
        Kind::SpriteSheet,
        Kind::Shader,
        Kind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Material => "Materials",
            Kind::Prefab => "Prefabs",
            Kind::Interface => "Interfaces",
            Kind::Model => "Models",
            Kind::Animation => "Animations",
            Kind::Behavior => "Behavior Trees",
            Kind::Texture => "Textures",
            Kind::Sound => "Sounds",
            Kind::Cue => "Sound Cues",
            Kind::Effect => "Effects",
            Kind::SpriteSheet => "Sprite Sheets",
            Kind::Shader => "Shaders",
            Kind::Other => "Other",
        }
    }

    fn of_file(file: &str) -> Self {
        if project::is_model(file) {
            Kind::Model
        } else if project::is_clip(file) || project::is_animator(file) {
            Kind::Animation
        } else if project::is_behavior(file) {
            Kind::Behavior
        } else if has_extension(file, &["png", "jpg", "jpeg", "webp", "ktx2", "hdr", "exr"]) {
            Kind::Texture
        } else if project::is_sound(file) {
            Kind::Sound
        } else if has_extension(file, &["wesl", "wgsl"]) {
            Kind::Shader
        } else {
            Kind::Other
        }
    }
}

fn has_extension(file: &str, extensions: &[&str]) -> bool {
    file.rsplit_once('.').is_some_and(|(_, end)| {
        extensions
            .iter()
            .any(|known| end.eq_ignore_ascii_case(known))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Sort {
    #[default]
    Name,
    Kind,
    Folder,
    Size,
    Modified,
    Uses,
}

impl Sort {
    pub const ALL: [Sort; 6] = [
        Sort::Name,
        Sort::Kind,
        Sort::Folder,
        Sort::Size,
        Sort::Modified,
        Sort::Uses,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Name => "Name",
            Sort::Kind => "Kind",
            Sort::Folder => "Folder",
            Sort::Size => "Size",
            Sort::Modified => "Last Changed",
            Sort::Uses => "Uses",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub kind: Kind,
    /// What is shown, files keep their extension.
    pub name: String,
    /// Path inside the project, it identifies the item.
    pub path: String,
    /// Index into the materials or prefabs of the project.
    pub index: usize,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// How often maps, prefabs and materials name it.
    pub uses: u32,
    lower_name: String,
    lower_path: String,
}

impl Item {
    fn new(kind: Kind, name: &str, path: &str, index: usize) -> Self {
        Self {
            kind,
            name: name.to_owned(),
            path: path.to_owned(),
            index,
            size: 0,
            modified: None,
            uses: 0,
            lower_name: name.to_lowercase(),
            lower_path: path.to_lowercase(),
        }
    }

    /// Folder the item lives in, without a slash at the end.
    pub fn folder(&self) -> &str {
        folder_of(&self.path)
    }
}

pub fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// Items in it and in the folders below.
    pub count: usize,
    pub parent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
    pub query: String,
    pub kind: Option<Kind>,
    pub folder: Option<String>,
    /// Only what nothing in the project names.
    pub unused: bool,
    pub sort: Sort,
    pub descending: bool,
}

#[derive(Default)]
pub struct Browser {
    pub items: Vec<Item>,
    pub folders: Vec<Folder>,
    pub counts: [usize; Kind::ALL.len()],
    pub filter: Filter,
    /// Indices into `items`, what the filter leaves in the order it is shown.
    pub results: Vec<u32>,
    /// Paths of the picked items.
    pub picked: BTreeSet<String>,
    /// Where a range picked with shift starts.
    pub anchor: Option<String>,
    /// The item the keyboard is on.
    pub cursor: Option<String>,
    /// The cursor moved and is to be scrolled into view.
    pub reveal: bool,
    pub open_folders: HashSet<String>,
    /// The search field takes the focus in the next frame.
    pub focus_search: bool,
    /// Something dragged out of the browser and let go over the viewport.
    pub dropped: Option<String>,
    signature: u64,
    applied: Option<(Filter, u64)>,
    counted: Option<Instant>,
    revision: u64,
    matcher: Matcher,
    /// Index into `items` by path.
    by_path: HashMap<String, u32>,
    /// Place in `results` of each item that is shown.
    places: HashMap<u32, usize>,
    usage: Usage,
}

impl Browser {
    /// Brings the index and the results up to date, cheap when nothing changed.
    pub fn refresh(&mut self, project: &Project) {
        let signature = project.revision;
        if signature != self.signature || self.revision == 0 {
            self.signature = signature;
            self.index(project);
            self.count_uses(project);
        } else if self
            .counted
            .is_none_or(|at| at.elapsed().as_secs_f32() > USAGE_EVERY)
        {
            self.count_uses(project);
        }
        let wanted = (self.filter.clone(), self.revision);
        if self.applied.as_ref() != Some(&wanted) {
            self.search();
            self.applied = Some(wanted);
        }
    }

    fn index(&mut self, project: &Project) {
        self.revision += 1;
        self.items.clear();
        for (index, material) in project.materials.iter().enumerate() {
            let item = Item::new(
                Kind::Material,
                &material.name,
                material.path.as_str(),
                index,
            );
            self.items.push(item);
        }
        for (index, prefab) in project.prefabs.iter().enumerate() {
            let item = Item::new(Kind::Prefab, &prefab.name, prefab.path.as_str(), index);
            self.items.push(item);
        }
        for (index, doc) in project.interfaces.iter().enumerate() {
            let item = Item::new(Kind::Interface, &doc.name, doc.path.as_str(), index);
            self.items.push(item);
        }
        for (index, doc) in project.cues.iter().enumerate() {
            let item = Item::new(Kind::Cue, &doc.name, doc.path.as_str(), index);
            self.items.push(item);
        }
        for (index, doc) in project.effects.iter().enumerate() {
            let item = Item::new(Kind::Effect, &doc.name, doc.path.as_str(), index);
            self.items.push(item);
        }
        for (index, doc) in project.sheets.iter().enumerate() {
            let item = Item::new(Kind::SpriteSheet, &doc.name, doc.path.as_str(), index);
            self.items.push(item);
        }
        for file in &project.assets {
            let name = file.rsplit('/').next().unwrap_or(file);
            self.items
                .push(Item::new(Kind::of_file(file), name, file, 0));
        }
        for item in &mut self.items {
            // the scan read them already, materials and prefabs lie beside the assets
            let meta = match project.meta.get(&item.path) {
                Some(meta) => Some(*meta),
                None => crate::scan::meta_of(&project.root.join(&item.path)),
            };
            if let Some((size, modified)) = meta {
                item.size = size;
                item.modified = modified;
            }
        }
        self.name_items();
        self.counts = [0; Kind::ALL.len()];
        let mut folders: BTreeMap<&str, usize> = BTreeMap::new();
        for item in &self.items {
            self.counts[item.kind as usize] += 1;
            let mut folder = item.folder();
            while !folder.is_empty() {
                *folders.entry(folder).or_insert(0) += 1;
                folder = folder_of(folder);
            }
        }
        let paths: Vec<&str> = folders.keys().copied().collect();
        self.folders = folders
            .iter()
            .map(|(path, count)| Folder {
                path: (*path).to_owned(),
                name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                depth: path.matches('/').count(),
                count: *count,
                parent: paths.iter().any(|other| inside(other, path)),
            })
            .collect();
        // what is gone cannot stay picked
        let known: HashSet<&str> = self.items.iter().map(|item| item.path.as_str()).collect();
        self.picked.retain(|path| known.contains(path.as_str()));
        for held in [&mut self.anchor, &mut self.cursor] {
            if held
                .as_ref()
                .is_some_and(|path| !known.contains(path.as_str()))
            {
                *held = None;
            }
        }
        if let Some(folder) = &self.filter.folder
            && !self.folders.iter().any(|known| &known.path == folder)
        {
            self.filter.folder = None;
        }
    }

    /// Lists where each item is, after `items` changed.
    fn name_items(&mut self) {
        self.by_path = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.path.clone(), index as u32))
            .collect();
    }

    fn count_uses(&mut self, project: &Project) {
        self.counted = Some(Instant::now());
        let uses: HashMap<String, u32> = project.usage_with(&mut self.usage);
        let mut changed = false;
        for item in &mut self.items {
            let count = uses.get(&item.path).copied().unwrap_or(0);
            changed |= count != item.uses;
            item.uses = count;
        }
        if changed {
            self.revision += 1;
        }
    }

    fn search(&mut self) {
        let filter = &self.filter;
        let words: Vec<Vec<char>> = filter
            .query
            .split_whitespace()
            .map(|word| word.to_lowercase().chars().collect())
            .collect();
        let mut found: Vec<(u32, f32)> = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            if filter.kind.is_some_and(|kind| kind != item.kind)
                || (filter.unused && item.uses > 0)
                || filter
                    .folder
                    .as_ref()
                    .is_some_and(|folder| item.folder() != folder && !inside(&item.path, folder))
            {
                continue;
            }
            let mut total = 0.0;
            let mut fits = true;
            for word in &words {
                // a hit in the name is worth more than one in the folders above
                let score = match self.matcher.score(word, &item.lower_name) {
                    Some(score) => Some(score + 2.0),
                    None => self.matcher.score(word, &item.lower_path),
                };
                match score {
                    Some(score) => total += score,
                    None => {
                        fits = false;
                        break;
                    }
                }
            }
            if fits {
                found.push((index as u32, total));
            }
        }
        let items = &self.items;
        let by = |index: u32| &items[index as usize];
        let order = |a: &Item, b: &Item| match filter.sort {
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Kind => a.kind.cmp(&b.kind),
            Sort::Folder => a.folder().cmp(b.folder()),
            Sort::Size => a.size.cmp(&b.size),
            Sort::Modified => a.modified.cmp(&b.modified),
            Sort::Uses => a.uses.cmp(&b.uses),
        };
        found.sort_by(|(a, score_a), (b, score_b)| {
            let (a, b) = (by(*a), by(*b));
            // while searching the best hit leads, whatever the order is
            let rank = if words.is_empty() {
                std::cmp::Ordering::Equal
            } else {
                score_b.total_cmp(score_a)
            };
            let chosen = if filter.descending {
                order(b, a)
            } else {
                order(a, b)
            };
            let name = a.lower_name.cmp(&b.lower_name).then(a.path.cmp(&b.path));
            let name = if filter.descending && filter.sort == Sort::Name {
                name.reverse()
            } else {
                name
            };
            rank.then(chosen).then(name)
        });
        self.results = found.into_iter().map(|(index, _)| index).collect();
        self.places = self
            .results
            .iter()
            .enumerate()
            .map(|(place, index)| (*index, place))
            .collect();
    }

    pub fn item(&self, path: &str) -> Option<&Item> {
        self.by_path
            .get(path)
            .map(|index| &self.items[*index as usize])
    }

    /// Where `path` is in the results.
    pub fn position(&self, path: &str) -> Option<usize> {
        self.places.get(self.by_path.get(path)?).copied()
    }

    pub fn result(&self, position: usize) -> Option<&Item> {
        self.results
            .get(position)
            .map(|index| &self.items[*index as usize])
    }

    /// Picks like a file manager does: alone, added with `toggle`, or the
    /// whole range from the last pick with `range`.
    pub fn pick(&mut self, path: &str, toggle: bool, range: bool) {
        let anchor = self
            .anchor
            .as_deref()
            .and_then(|anchor| self.position(anchor));
        match (range, anchor, self.position(path)) {
            (true, Some(from), Some(to)) => {
                if !toggle {
                    self.picked.clear();
                }
                for position in from.min(to)..=from.max(to) {
                    if let Some(item) = self.result(position) {
                        let path = item.path.clone();
                        self.picked.insert(path);
                    }
                }
            }
            _ if toggle => {
                if !self.picked.remove(path) {
                    self.picked.insert(path.to_owned());
                }
                self.anchor = Some(path.to_owned());
            }
            _ => {
                self.picked.clear();
                self.picked.insert(path.to_owned());
                self.anchor = Some(path.to_owned());
            }
        }
        self.cursor = Some(path.to_owned());
    }

    /// Moves the cursor by `step` results and picks where it lands.
    pub fn step(&mut self, step: isize, range: bool) -> Option<String> {
        if self.results.is_empty() {
            return None;
        }
        let last = self.results.len() as isize - 1;
        let at = self
            .cursor
            .as_deref()
            .and_then(|cursor| self.position(cursor));
        let next = match at {
            Some(at) => (at as isize + step).clamp(0, last),
            None if step < 0 => last,
            None => 0,
        };
        let path = self.result(next as usize)?.path.clone();
        self.pick(&path, false, range);
        self.reveal = true;
        Some(path)
    }

    pub fn pick_all(&mut self) {
        self.picked = self
            .results
            .iter()
            .map(|index| self.items[*index as usize].path.clone())
            .collect();
    }

    /// Characters of `text` the query hits, for showing them.
    pub fn hits(&mut self, text: &str) -> Vec<usize> {
        let lower = text.to_lowercase();
        let mut hits = Vec::new();
        for word in self.filter.query.split_whitespace() {
            let word: Vec<char> = word.to_lowercase().chars().collect();
            hits.extend(self.matcher.positions(&word, &lower));
        }
        hits.sort_unstable();
        hits.dedup();
        hits
    }
}

/// A search as the user typed it: every word has to be found.
#[derive(Default)]
pub struct Fuzzy {
    words: Vec<Vec<char>>,
    matcher: Matcher,
}

impl Fuzzy {
    pub fn new(query: &str) -> Self {
        Self {
            words: query
                .split_whitespace()
                .map(|word| word.to_lowercase().chars().collect())
                .collect(),
            matcher: Matcher::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// None when a word is not found in the text.
    pub fn score(&mut self, text: &str) -> Option<f32> {
        let lower = text.to_lowercase();
        let mut sum = 0.0;
        for word in &self.words {
            sum += self.matcher.score(word, &lower)?;
        }
        Some(sum)
    }

    /// Letters of the text the words were found at, in ascending order.
    pub fn hits(&mut self, text: &str) -> Vec<usize> {
        let lower = text.to_lowercase();
        let mut hits = Vec::new();
        for word in &self.words {
            hits.extend(self.matcher.positions(word, &lower));
        }
        hits.sort_unstable();
        hits.dedup();
        hits
    }
}

/// Scores how well the letters of a word are found in a text, in order but
/// with gaps. Letters at the start of words and next to each other count more.
#[derive(Default)]
struct Matcher {
    text: Vec<char>,
    bonus: Vec<f32>,
    /// Best score with the letter matched here.
    here: Vec<f32>,
    /// Best score up to here.
    best: Vec<f32>,
}

const GAP_LEADING: f32 = -0.005;
const GAP_TRAILING: f32 = -0.005;
const GAP_INNER: f32 = -0.01;
const CONSECUTIVE: f32 = 1.0;
const NONE: f32 = f32::NEG_INFINITY;

fn bonus_after(before: char) -> f32 {
    match before {
        '/' => 0.9,
        '-' | '_' | ' ' => 0.8,
        '.' => 0.6,
        _ => 0.0,
    }
}

impl Matcher {
    /// `word` and `text` are lowercase. None when a letter is missing.
    fn score(&mut self, word: &[char], text: &str) -> Option<f32> {
        self.fill(word, text).then(|| {
            let width = self.text.len();
            self.best[(word.len() - 1) * width + width - 1]
        })
    }

    fn positions(&mut self, word: &[char], text: &str) -> Vec<usize> {
        if !self.fill(word, text) {
            return Vec::new();
        }
        let width = self.text.len();
        let mut found = vec![0; word.len()];
        let mut required = false;
        let mut column = width;
        for row in (0..word.len()).rev() {
            while column > 0 {
                column -= 1;
                let here = self.here[row * width + column];
                let best = self.best[row * width + column];
                if here != NONE && (required || here == best) {
                    // a run of letters is followed back as far as it goes
                    required = row > 0
                        && column > 0
                        && best == self.here[(row - 1) * width + column - 1] + CONSECUTIVE;
                    found[row] = column;
                    break;
                }
            }
        }
        found
    }

    fn fill(&mut self, word: &[char], text: &str) -> bool {
        self.text.clear();
        self.text.extend(text.chars().take(MATCH_LIMIT));
        if word.is_empty() || word.len() > self.text.len() {
            return false;
        }
        // most texts drop out here
        let mut letters = word.iter();
        let mut wanted = letters.next();
        for letter in &self.text {
            if Some(letter) == wanted {
                wanted = letters.next();
            }
        }
        if wanted.is_some() {
            return false;
        }
        let width = self.text.len();
        self.bonus.clear();
        let mut before = '/';
        for letter in &self.text {
            self.bonus.push(bonus_after(before));
            before = *letter;
        }
        self.here.clear();
        self.here.resize(word.len() * width, NONE);
        self.best.clear();
        self.best.resize(word.len() * width, NONE);
        for (row, letter) in word.iter().enumerate() {
            let gap = if row == word.len() - 1 {
                GAP_TRAILING
            } else {
                GAP_INNER
            };
            let mut before = NONE;
            for column in 0..width {
                let at = row * width + column;
                if self.text[column] == *letter {
                    let score = if row == 0 {
                        column as f32 * GAP_LEADING + self.bonus[column]
                    } else if column > 0 {
                        let above = (row - 1) * width + column - 1;
                        (self.best[above] + self.bonus[column]).max(self.here[above] + CONSECUTIVE)
                    } else {
                        NONE
                    };
                    self.here[at] = score;
                    before = score.max(before + gap);
                } else {
                    before += gap;
                }
                self.best[at] = before;
            }
        }
        true
    }
}

/// "1.4 MB" and the like.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// "3 days ago" and the like.
pub fn age_text(modified: SystemTime) -> String {
    let seconds = modified.elapsed().map_or(0, |age| age.as_secs());
    let (count, unit) = match seconds {
        0..60 => return "just now".to_owned(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        86_400..2_592_000 => (seconds / 86_400, "day"),
        2_592_000..31_536_000 => (seconds / 2_592_000, "month"),
        _ => (seconds / 31_536_000, "year"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser(files: &[&str]) -> Browser {
        let mut browser = Browser::default();
        for file in files {
            let name = file.rsplit('/').next().unwrap();
            browser
                .items
                .push(Item::new(Kind::of_file(file), name, file, 0));
        }
        browser.name_items();
        browser.search();
        browser
    }

    fn names(browser: &Browser) -> Vec<&str> {
        (0..browser.results.len())
            .map(|position| browser.result(position).unwrap().name.as_str())
            .collect()
    }

    fn score(word: &str, text: &str) -> Option<f32> {
        let word: Vec<char> = word.chars().collect();
        Matcher::default().score(&word, text)
    }

    #[test]
    fn letters_are_found_with_gaps_but_in_order() {
        assert!(score("gnd", "ground_color.png").is_some());
        assert!(score("pgd", "ground_color.png").is_none());
        assert!(score("", "ground").is_none());
    }

    #[test]
    fn starts_of_words_and_runs_count_more() {
        assert!(score("gc", "ground_color") > score("gc", "magic"));
        assert!(score("tree", "tree_old") > score("tree", "the_red_eel"));
    }

    #[test]
    fn hits_are_the_letters_that_matched() {
        let mut browser = Browser::default();
        browser.filter.query = "gc".to_owned();
        assert_eq!(browser.hits("Ground_Color"), [0, 7]);
        browser.filter.query = "tree".to_owned();
        assert_eq!(browser.hits("big_tree"), [4, 5, 6, 7]);
    }

    #[test]
    fn the_best_hit_leads_and_every_word_has_to_fit() {
        let mut browser = browser(&[
            "assets/models/street.glb",
            "assets/models/tree.glb",
            "assets/textures/tree/bark.png",
        ]);
        browser.filter.query = "tree".to_owned();
        browser.search();
        assert_eq!(names(&browser), ["tree.glb", "street.glb", "bark.png"]);
        browser.filter.query = "tree png".to_owned();
        browser.search();
        assert_eq!(names(&browser), ["bark.png"]);
    }

    #[test]
    fn kinds_and_folders_narrow_the_list() {
        let mut browser = browser(&[
            "assets/models/tree.glb",
            "assets/textures/bark.png",
            "assets/textures/old/moss.png",
            "assets/textures_raw/x.png",
        ]);
        browser.filter.kind = Some(Kind::Model);
        browser.search();
        assert_eq!(names(&browser), ["tree.glb"]);
        browser.filter.kind = None;
        browser.filter.folder = Some("assets/textures".to_owned());
        browser.search();
        assert_eq!(names(&browser), ["bark.png", "moss.png"]);
    }

    #[test]
    fn shift_picks_a_range_and_ctrl_adds() {
        let mut browser = browser(&[
            "assets/a.png",
            "assets/b.png",
            "assets/c.png",
            "assets/d.png",
        ]);
        browser.pick("assets/a.png", false, false);
        browser.pick("assets/c.png", false, true);
        assert_eq!(browser.picked.len(), 3);
        browser.pick("assets/d.png", true, false);
        assert_eq!(browser.picked.len(), 4);
        browser.pick("assets/b.png", false, false);
        assert_eq!(browser.picked.len(), 1);
        assert_eq!(browser.step(1, false).as_deref(), Some("assets/c.png"));
        assert_eq!(browser.step(9, false).as_deref(), Some("assets/d.png"));
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(5 * 1024 * 1024), "5.0 MB");
    }
}
