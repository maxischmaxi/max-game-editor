//! Texts of the game in the language of the player.
//!
//! The editor keeps every text in tables with all languages side by side.
//! A string that is shown and starts with `#` is a key: an interface text
//! `#shop.title`, a `String` cell of a table, the label of an input action.
//! Without the `#` it is shown as written, `##` shows one `#`.
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn greet(texts: Res<Texts>) {
//!     // code names the key without the `#`
//!     info!("{}", texts.get("shop.title"));
//!     let coins = texts.format("shop.coins", &[("count", TextArg::Int(3))]);
//!     info!("{coins}");
//! }
//!
//! fn german(mut texts: ResMut<Texts>) {
//!     texts.set_language("de");
//! }
//! ```
//!
//! A text takes arguments as `{name}` or `{name:format}` and picks a form by
//! a number: `{count|one:# coin|other:# coins}`, where `#` is the number.
//! Which forms a language has is known for the common ones, see [`plural`].
//!
//! Tables are not translated when they are read: a row keeps `#key` in its
//! string fields, and the key is looked up where the string is shown. An
//! interface does that by itself, code calls [`Texts::resolve`].
//!
//! A text missing in the language of the player is shown in the first
//! language of the world, a key no table has as `[key]`.

use std::borrow::Cow;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{
    AssetRef, LangDef, TemplatePart, TextDef, ValueFormat, lang_file, literal_text, parse_template,
    text_key,
};
use mge_num::{Big, Format, Notation};

use crate::ActiveWorld;
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};

/// A value put into a text.
#[derive(Debug, Clone, PartialEq)]
pub enum TextArg {
    Text(String),
    Int(i64),
    Float(f64),
    Big(Big),
}

impl From<&str> for TextArg {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for TextArg {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<i64> for TextArg {
    fn from(number: i64) -> Self {
        Self::Int(number)
    }
}

impl From<f64> for TextArg {
    fn from(number: f64) -> Self {
        Self::Float(number)
    }
}

impl From<Big> for TextArg {
    fn from(number: Big) -> Self {
        Self::Big(number)
    }
}

/// The form of a text a number asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Category {
    /// The name a text writes before the form.
    pub fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

/// The form whole numbers take in a language. A language that is not
/// known counts like English.
pub fn plural(language: &str, n: u64) -> Category {
    let primary = language.split('-').next().unwrap_or(language);
    let slavic = |n: u64| (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100));
    match (language, primary) {
        ("pt-BR", _) | (_, "fr") if n <= 1 => Category::One,
        ("pt-BR", _) | (_, "fr") => Category::Other,
        (_, "ja" | "zh" | "ko" | "tr") => Category::Other,
        (_, "ru" | "uk") if n % 10 == 1 && n % 100 != 11 => Category::One,
        (_, "pl") if n == 1 => Category::One,
        (_, "ru" | "uk" | "pl") if slavic(n) => Category::Few,
        (_, "ru" | "uk" | "pl") => Category::Many,
        _ if n == 1 => Category::One,
        _ => Category::Other,
    }
}

/// Numbers above this are too big to tell their form, they take `other`.
const COUNTABLE: f64 = 1e15;

/// The whole number a value counts, if it is one.
pub(crate) fn count_of(number: f64) -> Option<u64> {
    let number = number.abs();
    (number.fract() == 0.0 && number < COUNTABLE).then_some(number as u64)
}

/// The form written for a category, `other` when it is missing.
pub(crate) fn form_of(forms: &[(String, String)], category: Category) -> &str {
    let named = |name: &str| forms.iter().find(|(form, _)| form == name);
    named(category.name())
        .or_else(|| named("other"))
        .map_or("", |(_, text)| text.as_str())
}

/// What a language calls itself.
pub fn native_name(code: &str) -> &'static str {
    match code {
        "en" => "English",
        "de" => "Deutsch",
        "fr" => "Français",
        "es" => "Español",
        "it" => "Italiano",
        "pt" => "Português",
        "pt-BR" => "Português (Brasil)",
        "nl" => "Nederlands",
        "sv" => "Svenska",
        "pl" => "Polski",
        "ru" => "Русский",
        "uk" => "Українська",
        "tr" => "Türkçe",
        "ja" => "日本語",
        "ko" => "한국어",
        "zh" | "zh-CN" => "简体中文",
        "zh-TW" => "繁體中文",
        _ => "",
    }
}

/// The language of `available` that fits a wish like `de_AT.UTF-8`: the
/// same code, or one of the same language.
pub fn best_match(wanted: &str, available: &[String]) -> Option<String> {
    let wanted = wanted.split(['.', '@']).next().unwrap_or(wanted);
    let wanted = wanted.replace('_', "-").to_lowercase();
    if wanted.is_empty() || wanted == "c" || wanted == "posix" {
        return None;
    }
    let primary = |code: &str| code.split('-').next().unwrap_or(code).to_owned();
    let same = |code: &&String| code.to_lowercase() == wanted;
    let plain = |code: &&String| code.to_lowercase() == primary(&wanted);
    let related = |code: &&String| primary(&code.to_lowercase()) == primary(&wanted);
    (available.iter().find(same))
        .or_else(|| available.iter().find(plain))
        .or_else(|| available.iter().find(related))
        .cloned()
}

/// The language the system is set to, as the environment or the browser tells it.
pub fn system_language() -> Option<String> {
    crate::platform::system_language()
}

/// Stretches a text and puts accents on it, so text that is not
/// translated and layouts that are too tight show. Placeholders stay.
pub fn pseudo(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let (mut depth, mut letters) = (0usize, 0usize);
    for symbol in text.chars() {
        match symbol {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > 0 || symbol == '}' {
            out.push(symbol);
            continue;
        }
        letters += 1;
        out.push(match symbol {
            'a' => 'á',
            'e' => 'é',
            'i' => 'í',
            'o' => 'ö',
            'u' => 'ü',
            'A' => 'Á',
            'E' => 'É',
            'I' => 'Í',
            'O' => 'Ö',
            'U' => 'Ü',
            other => other,
        });
    }
    // translations run about a third longer than English
    let padding = (letters * 3).div_ceil(10);
    if padding > 0 {
        out.push(' ');
        out.extend(std::iter::repeat_n('~', padding));
    }
    out
}

/// The texts of the active world in the language of the player.
#[derive(Resource, Debug, Clone, Default)]
pub struct Texts {
    languages: Vec<String>,
    language: String,
    /// Asked for before the world told which languages it has.
    wanted: Option<String>,
    active: HashMap<String, String>,
    source: HashMap<String, String>,
    /// Shows every text stretched and with accents, see [`pseudo`].
    pub pseudo: bool,
    /// How big numbers are written.
    pub numbers: Format,
    stale: bool,
    revision: u32,
}

impl Texts {
    /// Texts without a world, of documents as the editor writes them.
    pub fn of(languages: &[&str], language: &str, documents: &[&TextDef]) -> Self {
        let mut texts = Self::default();
        texts.set(languages, language, documents);
        texts
    }

    /// Takes other documents or another language, shown texts follow.
    pub fn set(&mut self, languages: &[&str], language: &str, documents: &[&TextDef]) {
        self.languages = languages.iter().map(|code| (*code).to_owned()).collect();
        self.language = language.to_owned();
        let source = self.source_language().to_owned();
        let (mut active, mut fallback) = (LangDef::default(), LangDef::default());
        for document in documents {
            document.collect(language, &mut active);
            document.collect(&source, &mut fallback);
        }
        self.fill(active, fallback);
    }

    /// The code of the language in use, empty before the world is there.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The languages of the world, the first one is what texts were
    /// written in.
    pub fn languages(&self) -> &[String] {
        &self.languages
    }

    fn source_language(&self) -> &str {
        self.languages.first().map_or("", String::as_str)
    }

    /// Switches the language, to the nearest one the world has. Every
    /// shown text follows, [`LanguageChanged`] tells when it did.
    pub fn set_language(&mut self, code: &str) {
        if self.languages.is_empty() {
            self.wanted = Some(code.to_owned());
            return;
        }
        match best_match(code, &self.languages) {
            Some(found) if found != self.language => {
                self.language = found;
                self.stale = true;
            }
            Some(_) => {}
            None => warn!("the world has no language \"{code}\""),
        }
    }

    /// Counts up whenever the texts or the language changed.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    fn fill(&mut self, active: LangDef, source: LangDef) {
        self.active = active.texts.into_iter().collect();
        self.source = source.texts.into_iter().collect();
        self.stale = false;
        self.revision = self.revision.wrapping_add(1);
    }

    fn written(&self, key: &str) -> Option<&str> {
        let filled = |text: &&String| !text.is_empty();
        (self.active.get(key).filter(filled))
            .or_else(|| self.source.get(key).filter(filled))
            .map(String::as_str)
    }

    /// Whether any table has the key.
    pub fn has(&self, key: &str) -> bool {
        self.written(key).is_some()
    }

    /// The text of a key as it is written, placeholders included. A key
    /// no table has reads `[key]`.
    pub fn get(&self, key: &str) -> Cow<'_, str> {
        match self.written(key) {
            Some(text) if self.pseudo => Cow::Owned(pseudo(text)),
            Some(text) => Cow::Borrowed(text),
            None => Cow::Owned(format!("[{key}]")),
        }
    }

    /// A shown string: the text of `#key`, anything else as it is.
    pub fn resolve<'a>(&'a self, shown: &'a str) -> Cow<'a, str> {
        match text_key(shown) {
            Some(key) => self.get(key),
            None => Cow::Borrowed(literal_text(shown)),
        }
    }

    /// The form a number takes in the language in use.
    pub fn category(&self, n: u64) -> Category {
        plural(&self.language, n)
    }

    /// The text of a key with its arguments filled in. An argument that
    /// is not given stays as written, so it shows.
    pub fn format(&self, key: &str, args: &[(&str, TextArg)]) -> String {
        self.fill_in(&self.get(key), args)
    }

    /// Fills the arguments into a text that is already looked up.
    pub fn fill_in(&self, text: &str, args: &[(&str, TextArg)]) -> String {
        let find = |name: &str| {
            args.iter()
                .find(|(arg, _)| *arg == name)
                .map(|(_, arg)| arg)
        };
        let mut out = String::new();
        for part in parse_template(text) {
            match &part {
                TemplatePart::Literal(text) => out.push_str(text),
                TemplatePart::Value { name, format } => match find(name) {
                    Some(arg) => self.write(arg, *format, &mut out),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                },
                TemplatePart::Plural {
                    name,
                    format,
                    forms,
                } => {
                    let arg = find(name);
                    let count = arg.and_then(|arg| match arg {
                        TextArg::Int(number) => Some(number.unsigned_abs()),
                        TextArg::Float(number) => count_of(*number),
                        TextArg::Big(number) => count_of(number.to_f64()),
                        TextArg::Text(_) => None,
                    });
                    let category = count.map_or(Category::Other, |n| self.category(n));
                    for piece in form_of(forms, category).split_inclusive('#') {
                        match (piece.strip_suffix('#'), arg) {
                            (Some(before), Some(arg)) => {
                                out.push_str(before);
                                self.write(arg, *format, &mut out);
                            }
                            _ => out.push_str(piece),
                        }
                    }
                }
            }
        }
        out
    }

    fn write(&self, arg: &TextArg, format: ValueFormat, out: &mut String) {
        let numbers = &self.numbers;
        let number = match arg {
            TextArg::Text(text) => return out.push_str(&self.resolve(text)),
            TextArg::Int(number) if format == ValueFormat::Plain => {
                return out.push_str(&number.to_string());
            }
            TextArg::Int(number) => Big::from(*number as f64),
            TextArg::Float(number) if format == ValueFormat::Plain => {
                let text = format!("{number:.2}");
                return out.push_str(text.trim_end_matches('0').trim_end_matches('.'));
            }
            TextArg::Float(number) => Big::from(*number),
            TextArg::Big(number) => *number,
        };
        match format {
            ValueFormat::Plain | ValueFormat::Short => out.push_str(&number.format(numbers)),
            ValueFormat::Scientific => out.push_str(&number.format(&Format {
                notation: Notation::Scientific,
                plain_below: 1000.0,
                ..*numbers
            })),
            ValueFormat::Decimals(decimals) => out.push_str(&number.format(&Format {
                decimals,
                trim: false,
                ..*numbers
            })),
            ValueFormat::Duration => out.push_str(&mge_num::duration(number.to_f64())),
            ValueFormat::Percent => {
                out.push_str(&(number * 100.0).format(numbers));
                out.push('%');
            }
            ValueFormat::Int => out.push_str(&number.format(&Format {
                decimals: 0,
                ..*numbers
            })),
        }
    }
}

/// The language was switched or its texts changed on disk.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct LanguageChanged {
    pub code: String,
}

/// A text table as the editor writes it, with every language.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeTexts {
    pub def: TextDef,
}

#[derive(TypePath, Default)]
pub struct MgeTextsLoader;

impl AssetLoader for MgeTextsLoader {
    type Asset = MgeTexts;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeTexts, MgeLoadError> {
        Ok(MgeTexts {
            def: read_document(reader).await?,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["text.ron"]
    }
}

/// The texts of one language, as an exported game ships them.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeLang {
    pub def: LangDef,
}

#[derive(TypePath, Default)]
pub struct MgeLangLoader;

impl AssetLoader for MgeLangLoader {
    type Asset = MgeLang;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeLang, MgeLoadError> {
        Ok(MgeLang {
            def: read_document(reader).await?,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["lang"]
    }
}

/// What the texts are read from.
#[derive(Resource, Debug, Default)]
struct TextFiles {
    world: Option<AssetId<MgeWorld>>,
    root: Option<bevy::asset::AssetPath<'static>>,
    /// An exported world ships one file per language.
    exported: bool,
    tables: Vec<Handle<MgeTexts>>,
    languages: HashMap<String, Handle<MgeLang>>,
}

/// Loads the texts of the world. Part of [`crate::MgePlugin`].
pub struct TextPlugin;

impl Plugin for TextPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<MgeTexts>()
            .init_asset::<MgeLang>()
            .init_asset_loader::<MgeTextsLoader>()
            .init_asset_loader::<MgeLangLoader>()
            .init_resource::<Texts>()
            .init_resource::<TextFiles>()
            .add_message::<LanguageChanged>()
            .add_systems(PreUpdate, (collect, refresh).chain());
    }
}

/// Reads the languages of the world and loads its text tables, again
/// whenever the world changes.
fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut files: ResMut<TextFiles>,
    mut texts: ResMut<Texts>,
    server: Res<AssetServer>,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if files.world == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    files.world = Some(id);
    let path = active.0.path().unwrap_or(&world.root);
    let root = world_root(path);
    files.exported = path
        .path()
        .extension()
        .is_some_and(|extension| extension == "bin");

    let texts = texts.bypass_change_detection();
    texts.languages = world.def.languages.clone();
    let wish = texts.wanted.take().or_else(|| {
        // a language that is in use stays over a reload of the world
        Some(texts.language.clone()).filter(|code| !code.is_empty())
    });
    texts.language = (wish.and_then(|code| best_match(&code, &texts.languages)))
        .or_else(|| best_match(&system_language()?, &texts.languages))
        .unwrap_or_else(|| texts.source_language().to_owned());
    texts.stale = true;

    let old = std::mem::take(&mut files.tables);
    files.languages.clear();
    for document in &world.def.documents {
        // an exported world has a file per language instead
        if files.exported || document.path.document_kind() != Some("text") {
            continue;
        }
        let path = resolve(&root, &document.path);
        // a handle that is kept does not reload its table
        let kept = old.iter().find(|handle| handle.path() == Some(&path));
        files
            .tables
            .push(kept.cloned().unwrap_or_else(|| server.load(path)));
    }
    files.root = Some(root);
}

/// Rebuilds [`Texts`] when a file arrived or the language was switched.
fn refresh(
    mut files: ResMut<TextFiles>,
    mut texts: ResMut<Texts>,
    tables: Res<Assets<MgeTexts>>,
    languages: Res<Assets<MgeLang>>,
    mut table_events: MessageReader<AssetEvent<MgeTexts>>,
    mut language_events: MessageReader<AssetEvent<MgeLang>>,
    mut changed: MessageWriter<LanguageChanged>,
    server: Res<AssetServer>,
) {
    let arrived = |loaded: bool, modified: bool| loaded || modified;
    let mut stale = texts.stale;
    for event in table_events.read() {
        stale |= arrived(
            matches!(event, AssetEvent::LoadedWithDependencies { .. }),
            matches!(event, AssetEvent::Modified { .. }),
        );
    }
    for event in language_events.read() {
        stale |= arrived(
            matches!(event, AssetEvent::LoadedWithDependencies { .. }),
            matches!(event, AssetEvent::Modified { .. }),
        );
    }
    let Some(root) = files.root.clone() else {
        return;
    };
    let wanted = [texts.language.clone(), texts.source_language().to_owned()];
    if files.exported {
        for code in &wanted {
            if !files.languages.contains_key(code) {
                let file = resolve(&root, &AssetRef::new(lang_file(code)));
                files.languages.insert(code.clone(), server.load(file));
                stale = true;
            }
        }
    }
    if !stale {
        return;
    }
    let (mut active, mut source) = (LangDef::default(), LangDef::default());
    if files.exported {
        // wait for the files, one that is missing counts as empty
        let pending = wanted.iter().any(|code| {
            let handle = &files.languages[code];
            !languages.contains(handle) && !server.load_state(handle).is_failed()
        });
        if pending {
            texts.bypass_change_detection().stale = true;
            return;
        }
        let read = |code: &String| {
            let found = languages.get(&files.languages[code]);
            found
                .map(|language| language.def.clone())
                .unwrap_or_default()
        };
        (active, source) = (read(&wanted[0]), read(&wanted[1]));
    } else {
        for table in files.tables.iter().filter_map(|handle| tables.get(handle)) {
            table.def.collect(&wanted[0], &mut active);
            table.def.collect(&wanted[1], &mut source);
        }
    }
    texts.fill(active, source);
    changed.write(LanguageChanged {
        code: texts.language.clone(),
    });
}

#[cfg(test)]
mod tests {
    use mge_format::TextEntry;

    use super::*;

    fn entry(key: &str, texts: &[(&str, &str)]) -> TextEntry {
        TextEntry {
            key: key.to_owned(),
            note: String::new(),
            texts: (texts.iter())
                .map(|(code, text)| ((*code).to_owned(), (*text).to_owned()))
                .collect(),
        }
    }

    fn table() -> TextDef {
        TextDef {
            entries: vec![
                entry("shop.title", &[("en", "Shop"), ("de", "Laden")]),
                entry("shop.buy", &[("en", "Buy {name}"), ("de", "")]),
                entry(
                    "shop.coins",
                    &[
                        ("en", "{count|one:# coin|other:# coins}"),
                        ("de", "{count|one:# Münze|other:# Münzen}"),
                        ("ru", "{count|one:# монета|few:# монеты|many:# монет}"),
                        ("fr", "{count|one:# pièce|other:# pièces}"),
                    ],
                ),
            ],
        }
    }

    fn texts(language: &str) -> Texts {
        Texts::of(&["en", "de", "ru", "fr", "pl"], language, &[&table()])
    }

    fn coins(texts: &Texts, count: i64) -> String {
        texts.format("shop.coins", &[("count", TextArg::Int(count))])
    }

    #[test]
    fn a_missing_text_falls_back_to_the_source() {
        let texts = texts("de");
        assert_eq!(texts.get("shop.title"), "Laden");
        // empty counts as missing
        assert_eq!(texts.get("shop.buy"), "Buy {name}");
    }

    #[test]
    fn a_missing_key_shows_in_brackets() {
        let texts = texts("de");
        assert_eq!(texts.get("shop.sell"), "[shop.sell]");
        assert_eq!(texts.resolve("#shop.sell"), "[shop.sell]");
        assert!(!texts.has("shop.sell"));
    }

    #[test]
    fn literals_pass_through() {
        let texts = texts("de");
        assert_eq!(texts.resolve("Shop"), "Shop");
        assert_eq!(texts.resolve("#shop.title"), "Laden");
        // not a key: shown as written
        assert_eq!(texts.resolve("#1 of {count}"), "#1 of {count}");
    }

    #[test]
    fn a_doubled_hash_is_a_literal_hash() {
        assert_eq!(texts("de").resolve("##shop.title"), "#shop.title");
    }

    #[test]
    fn arguments_are_filled() {
        let texts = texts("en");
        let bought = texts.format("shop.buy", &[("name", "Mine".into())]);
        assert_eq!(bought, "Buy Mine");
        // an argument can be a key itself
        let bought = texts.format("shop.buy", &[("name", "#shop.title".into())]);
        assert_eq!(bought, "Buy Shop");
        // what is not given stays visible
        assert_eq!(texts.format("shop.buy", &[]), "Buy {name}");
        let big = texts.fill_in("{money:short}", &[("money", Big::new(1.5, 6).into())]);
        assert_eq!(big, "1.5 M");
        assert_eq!(texts.fill_in("{part}", &[("part", 0.5.into())]), "0.5");
    }

    #[test]
    fn english_plurals() {
        let texts = texts("en");
        assert_eq!(coins(&texts, 0), "0 coins");
        assert_eq!(coins(&texts, 1), "1 coin");
        assert_eq!(coins(&texts, 2), "2 coins");
        assert_eq!(coins(&self::texts("de"), 1), "1 Münze");
    }

    #[test]
    fn russian_plurals() {
        let forms = |n| plural("ru", n);
        for n in [1, 21] {
            assert_eq!(forms(n), Category::One, "{n}");
        }
        for n in [2, 22] {
            assert_eq!(forms(n), Category::Few, "{n}");
        }
        for n in [5, 11, 25, 111] {
            assert_eq!(forms(n), Category::Many, "{n}");
        }
        let texts = texts("ru");
        assert_eq!(coins(&texts, 21), "21 монета");
        assert_eq!(coins(&texts, 3), "3 монеты");
        assert_eq!(coins(&texts, 11), "11 монет");
    }

    #[test]
    fn polish_plurals() {
        assert_eq!(plural("pl", 1), Category::One);
        assert_eq!(plural("pl", 2), Category::Few);
        assert_eq!(plural("pl", 5), Category::Many);
        assert_eq!(plural("pl", 12), Category::Many);
        assert_eq!(plural("pl", 21), Category::Many, "one only for 1 itself");
        assert_eq!(plural("pl", 22), Category::Few);
    }

    #[test]
    fn french_treats_zero_as_one() {
        assert_eq!(plural("fr", 0), Category::One);
        assert_eq!(plural("pt-BR", 0), Category::One);
        assert_eq!(plural("pt", 0), Category::Other);
        assert_eq!(coins(&texts("fr"), 0), "0 pièce");
        assert_eq!(coins(&texts("fr"), 2), "2 pièces");
    }

    #[test]
    fn a_missing_category_uses_other() {
        let texts = texts("en");
        let args = [("count", TextArg::Int(1))];
        assert_eq!(texts.fill_in("{count|other:# things}", &args), "1 things");
        assert_eq!(texts.fill_in("{count|one:one thing}", &args), "one thing");
        // too big to count
        let huge = [("count", TextArg::Big(Big::new(1.0, 30)))];
        let shown = texts.fill_in("{count|one:# coin|other:# coins}", &huge);
        assert!(shown.ends_with(" coins"), "{shown}");
        // a number that is not whole
        let half = [("count", TextArg::Float(1.5))];
        assert_eq!(
            texts.fill_in("{count|one:# coin|other:# coins}", &half),
            "1.5 coins"
        );
    }

    #[test]
    fn locales_match_languages() {
        let have = |codes: &[&str]| {
            codes
                .iter()
                .map(|code| (*code).to_owned())
                .collect::<Vec<_>>()
        };
        let all = have(&["en", "de", "pt", "pt-BR", "zh-CN", "zh-TW"]);
        assert_eq!(best_match("de_AT.UTF-8", &all).as_deref(), Some("de"));
        assert_eq!(best_match("pt_BR", &all).as_deref(), Some("pt-BR"));
        assert_eq!(best_match("pt_PT", &all).as_deref(), Some("pt"));
        assert_eq!(best_match("zh_TW", &all).as_deref(), Some("zh-TW"));
        let simplified = have(&["en", "zh-CN"]);
        assert_eq!(best_match("zh_TW", &simplified).as_deref(), Some("zh-CN"));
        assert_eq!(best_match("zh_TW", &have(&["en", "de"])), None);
        assert_eq!(best_match("C", &all), None);
        assert_eq!(best_match("", &all), None);
        assert_eq!(best_match("german", &all), None);
    }

    #[test]
    fn pseudo_keeps_placeholders() {
        let shown = pseudo("Buy {name} for {count|one:# coin|other:# coins}");
        assert!(shown.starts_with("Büy {name} för {count|one:# coin|other:# coins}"));
        assert!(shown.ends_with('~'));
        assert!(shown.chars().count() > "Buy {name} for {count|one:# coin|other:# coins}".len());
        let mut texts = texts("en");
        texts.pseudo = true;
        let bought = texts.format("shop.buy", &[("name", "Mine".into())]);
        assert!(bought.starts_with("Büy Mine"), "{bought}");
    }

    #[test]
    fn switching_picks_the_nearest_language() {
        let mut texts = texts("en");
        texts.set_language("de_DE.UTF-8");
        assert_eq!(texts.language(), "de");
        texts.set_language("ja");
        assert_eq!(
            texts.language(),
            "de",
            "an unknown language changes nothing"
        );
        // before the world is there the wish is kept
        let mut early = Texts::default();
        early.set_language("de");
        assert_eq!(early.language(), "");
        assert_eq!(early.wanted.as_deref(), Some("de"));
    }
}
