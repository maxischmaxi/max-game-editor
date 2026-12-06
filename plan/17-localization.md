# 17 – Localization

## Goal

All player-visible text can be translated: interface documents, data tables and strings
from game code look up a key in the active language; the language can be switched while
the game runs; missing translations are visible in the editor.

## Scope

- Document kind `Text` (`text/<name>.text.ron`): keys × languages in one file.
- Runtime module `text` (lookup, arguments, plural forms, language switch, fonts).
- Editor workspace tab for editing translations as a grid, missing-key report,
  CSV import/export for translators.

Not in scope: Fluent syntax, gender/case grammar beyond plural categories,
right-to-left layout, machine translation, per-language images or audio, pseudo
localisation beyond one debug switch.

## Current state

- Plan 08 reserved `#key` in interface texts; plan 16 uses `#key` labels; plan 07 has
  `String` columns. Nothing resolves them.
- `bevy_fluent` 0.16 supports Bevy 0.20, but Fluent files are a second syntax,
  one file per language, and awkward to edit in a grid.
- Bevy's default font is a small Latin subset; text rendering uses parley with
  `FontSource` fallback lists.

## Decisions

1. **Own format, one table per topic with all languages side by side.** Translators
   work in a spreadsheet anyway (CSV round trip), the editor needs a grid, and an
   incremental game has a few hundred short strings. No Fluent.
2. **Keys are written `#key` wherever a string is shown** (interface text, table
   `String` cells, `ActionDef.label`). A string not starting with `#` is literal. `##`
   escapes a literal `#`. Game code calls `texts.get("key")` without `#`.
3. **Arguments reuse plan 08's placeholder syntax** `{name:format}`; plurals use a
   small selector `{count|one:# coin|other:# coins}` with CLDR categories implemented
   for the shipped languages only (table below).
4. **Languages are BCP 47 codes** (`en`, `de`, `pt-BR`, `zh-CN`); the first language of
   the project is the source language and the fallback.
5. **Fonts**: a project lists fallback fonts per script; the runtime builds a
   `FontSource::List`. Fonts are files in the project, never system fonts.

## Data format: `crates/mge_format/src/text.rs` (new), `DocumentKind::Text = 16`

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextDef {
    pub entries: Vec<TextEntry>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextEntry {
    /// Unique across all text documents of the world: letters, digits, `_`, `.`.
    pub key: String,
    /// Note for translators ("button, max 12 characters").
    pub note: String,
    /// Language code → text.
    pub texts: BTreeMap<String, String>,
}
```

`WorldDef` additions (`#[serde(default)]`, bump `FORMAT_VERSION`, conventions §3):

```rust
/// Language codes, the first is the source language.
pub languages: Vec<String>,          // default ["en"]
/// Font files tried in order after the interface's own font.
pub fallback_fonts: Vec<AssetRef>,
```

Text documents are listed in `world.documents` (plan 07). Export writes **one binary
file per language** (`text/<code>.lang`, `LangDef { texts: BTreeMap<String, String> }`,
all documents merged) so a game only loads the active language; `References` reports
`fallback_fonts`.

Key rules: validated by `pub fn valid_key(&str) -> bool`; duplicates across documents
are an editor error (status line + report), the runtime takes the first.

## Runtime: `crates/mge_runtime/src/text.rs` (new, always compiled)

```rust
/// The active language and its texts.
#[derive(Resource)]
pub struct Texts { .. }
impl Texts {
    pub fn language(&self) -> &str;
    pub fn languages(&self) -> &[String];
    /// Loads another language; `LanguageChanged` follows when it is ready.
    pub fn set_language(&mut self, code: &str);
    /// The text of a key, the key itself in brackets when missing: "[shop.title]".
    pub fn get(&self, key: &str) -> &str;
    /// With arguments.
    pub fn format(&self, key: &str, args: &[(&str, TextArg)]) -> String;
    /// Resolves a display string: "#key" → lookup, anything else unchanged.
    pub fn resolve<'a>(&'a self, shown: &'a str) -> Cow<'a, str>;
    /// Replaces vowels with accented ones and pads by 30 %, to find layout problems.
    pub pseudo: bool,
}

pub enum TextArg { Text(String), Int(i64), Float(f64), Big(mge_num::Big) }

#[derive(Message, Debug, Clone)] pub struct LanguageChanged { pub code: String }

/// English name of a language in its own language: "Deutsch", "日本語".
pub fn native_name(code: &str) -> &'static str;
/// Picks the best project language for a system locale ("de_AT.UTF-8" → "de").
pub fn best_match(wanted: &str, available: &[String]) -> Option<String>;
```

- Start language: saved setting (the game stores it, e.g. in plan 10's settings
  section) → Steam (`Steam::language`, plan 15) → system locale (env `LC_ALL`,
  `LC_MESSAGES`, `LANG` on Linux; on Windows `GetUserDefaultLocaleName` is not worth a
  dependency: fall back to the source language unless Steam answers) → source language.
  Provide `pub fn system_language() -> Option<String>`.
- In development (RON project, not exported) the runtime reads the `.text.ron`
  documents directly and extracts one language; exported: loads `text/<code>.lang`.
  Both through one asset loader pair producing `MgeLang`. Hot reload updates `Texts`
  and sends `LanguageChanged`.
- Lookup: active language → source language → `[key]`. Empty string counts as missing.
- **Plurals**: `plural(code, n) -> Category` with `Zero, One, Two, Few, Many, Other`:
  `en, de, es, it, pt, tr(other only), nl, sv` → one if n == 1; `fr, pt-BR` → one if
  n ∈ {0, 1}; `ja, zh, ko` → other; `ru, uk` → one (n%10==1 && n%100!=11), few
  (n%10 in 2..=4 && n%100 not in 12..=14), many otherwise; `pl` → one (n==1), few
  (n%10 in 2..=4 && n%100 not in 12..=14), many otherwise. Unknown codes → English rule.
  Selector syntax in a text: `{count|one:# coin|other:# coins}`; `#` inside is the
  formatted number; a missing category falls back to `other`. Big numbers above 1e15
  always use `other`.
- Formatting numbers: `TextArg::Big` goes through `UiNumberFormat` (plan 08) when the
  `ui` feature is on, else `mge_num::Format::default()`; decimal separator stays `.`
  for all languages (incremental players expect consistent notation; documented
  simplification).
- **Interface integration** (plan 08): text widgets call `Texts::resolve` before
  placeholder substitution; the same `UiValues` fill `{name}` in translated texts.
  On `LanguageChanged` all text nodes are re-evaluated (mark all bound texts dirty).
  Tooltips, list item strings and `UiValue::Text` values beginning with `#` are
  resolved the same way.
- **Tables** (plan 07): `Tables::row::<T>()` returns raw strings; add
  `Texts::resolve` at the point of display, not in the table (keeps tables language
  independent). Document this rule in both modules.
- **Fonts**: at startup and on world reload build
  `FontSource::List([own font, fallback_fonts…])` once and store it in a resource
  `UiFonts`; plan 08's text spawning uses it for every `TextFont`. Check
  `bevy_text-0.20.1/src/` for how a `FontSource::List` of handles is constructed.
  Recommend Noto Sans + Noto Sans CJK subsets in the docs; warn that CJK fonts are
  10–20 MB each.

## Editor

### Plumbing (conventions §5)

`TEXT_EXTENSION = ".text.ron"`, `TextDoc` with undo, browser kind `Text` (icon
`theme::icon::TRANSLATE`), "New Text Table", save unit, export as described.
World settings (where `collision_layers` are edited – find that panel in
`crates/mge_editor/src/ui/`): a "Languages" section: ordered list of codes
(`theme::list_row`, drag to reorder, first is labelled "source"), add via a `choice`
of common codes + free text, remove asks for confirmation ("translations stay in the
files"); "Fallback fonts" list of `pick` rows.

### Editing: tab `DataTexts` in the Data workspace (plan 07)

The Data workspace's left list (`DataTables`) gains a second section "Texts" listing
text documents. Selecting one shows a grid in the `DataGrid` tab using the same grid
code as tables (plan 07's own grid on `theme::rows`):

```
| key            | note        | en (source)   | de           | ja      |
| shop.title     | header      | Shop          | Laden        | ⚠       |
| shop.buy       | button ≤12  | Buy {count}   | {count} kaufen | ⚠     |
```

- Columns: key (monospace), note, one per world language. Cells are single-line
  `theme::text_field`s; Enter moves down, Tab right; a multi-line text opens in a popup
  editor on double click (`\n` shown as `↵` in the cell).
- Missing translation: cell background `theme::WARN` at low alpha and a `WARNING` icon;
  placeholder mismatch between source and translation (different set of `{names}`):
  `theme::ERROR` tint with a tooltip listing the difference. Pure function
  `pub fn placeholders(text: &str) -> BTreeSet<String>` (reuse plan 08's
  `parse_template`).
- Toolbar: search field (filters key and all texts), `icon_toggle` "missing only",
  language `choice` "preview language" (sets `Texts::set_language` for the UI workspace
  preview and stage), `icon_toggle` "pseudo", buttons "Import CSV…" / "Export CSV…"
  (`rfd` dialogs as used elsewhere in the editor), weak readout "412 keys, de 96 %".
- Add row: plus button → new key `new_key` in rename mode; key edits rename **uses**
  too: after a rename, offer (confirm dialog) to replace `#old` with `#new` in all
  interface and table documents (`visit_strings` helper in `mge_format::refs` –
  add it; it must visit `UiWidgetDef::Text`, tooltips, table `String` cells).
- Delete row: when the key is used anywhere, the confirm dialog lists the first five
  uses.

### Using keys elsewhere

- Every text field in the UI inspector (plan 09) and `String` cells in tables get the
  shared widget `theme::text_key_field(ui, &mut String, texts: &KeyIndex)`: a normal
  text field; when the content starts with `#`, a popup below lists matching keys with
  their source text (fuzzy contains), an unknown key gets an `ERROR` underline and a
  context menu item "Create key in <first text document>". Next to the field a weak
  preview of the resolved source text.
- `KeyIndex`: a per-project cache `BTreeMap<String, (doc index, source text)>` rebuilt
  when a text document's revision changes.
- Menu "Game > Check Texts": a report window listing unknown keys used in documents,
  unused keys, missing translations per language, placeholder mismatches. Pure function
  `pub fn check_texts(project) -> TextReport` so it is testable and can also run before
  a build (plan 14 preflight: Warn "37 missing translations in ja").

### CSV

Format: UTF-8, comma separated, RFC 4180 quoting, header `key,note,<code>,<code>…`.
Own reader/writer (~80 lines, quoted fields with `""` and embedded newlines); no
dependency. Import matches by key: updates texts of known keys, adds unknown keys
(reported in the status line: "updated 120, added 4, unchanged 288"), never deletes;
unknown language columns are added to the world after a confirm.

## Steps

1. Format, `valid_key`, world fields, version bump + tests.
2. Runtime `Texts` (lookup, fallback, resolve), loaders for both forms, language
   switch + message.
3. Arguments and plural selector + rules table.
4. Interface integration, fonts list. 5. Export of `.lang` files.
6. Editor plumbing, languages section in world settings.
7. Grid tab with missing/mismatch marking. 8. `text_key_field`, `KeyIndex`, use in
   plan 09/07 fields. 9. Rename/delete with uses. 10. CSV. 11. Check report +
   preflight. 12. Game: language `choice` in the settings interface, German as second
   language.

## Tests

- format: `texts_round_trip`, `keys_are_validated`, `the_world_keeps_its_languages`.
- runtime: `a_missing_text_falls_back_to_the_source`, `a_missing_key_shows_in_brackets`,
  `literals_pass_through`, `a_doubled_hash_is_a_literal_hash`, `arguments_are_filled`,
  `english_plurals`, `russian_plurals` (1, 2, 5, 11, 21, 22, 25, 111), `polish_plurals`,
  `french_treats_zero_as_one`, `a_missing_category_uses_other`,
  `locales_match_languages` ("de_AT.UTF-8" → de, "pt_BR" → pt-BR, "zh_TW" → zh-TW if
  present else zh-CN else none), `pseudo_keeps_placeholders`,
  headless: `switching_the_language_updates_shown_text` (feature `ui`).
- editor: `placeholder_sets_are_compared`, `csv_round_trips_quotes_and_newlines`,
  `an_import_never_deletes`, `renaming_a_key_updates_its_uses`,
  `the_report_finds_unknown_and_unused_keys`, id tests for the grid.

## Done when

- Switching the language in the running game changes every visible text at once,
  including numbers with plurals and key hints.
- The editor shows which translations are missing and refuses nothing: an incomplete
  language still builds (with a warning).
- A CSV exported, edited in a spreadsheet and imported updates only texts.

## Pitfalls

- Do not resolve keys at spawn time only: language switches and hot reload need the
  original `#key` kept on the node.
- Text width changes per language (German +30 %): interface layouts must use flexible
  widths; the "pseudo" switch exists to catch this early.
- A CJK fallback font missing from the export shows boxes: `fallback_fonts` must be in
  `References`, with a test.
- Translated strings come from files: never pass them to `format!` as a format string
  and treat placeholders as data (unknown `{name}` stays visible, no panic).
- Keys in table rows are data that designers type: the check report is the only guard,
  so run it in the build preflight.
