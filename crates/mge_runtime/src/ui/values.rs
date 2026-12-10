//! The values the game shows and the text made from them.

use bevy::ecs::system::SystemParam;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{TemplatePart, ValueFormat};
use mge_num::{Big, Format, Notation};

use crate::text::{Category, Texts, count_of, form_of, plural};

/// One value an interface shows.
#[derive(Debug, Clone, PartialEq)]
pub enum UiValue {
    Bool(bool),
    Number(f64),
    Big(Big),
    Text(String),
    Color(Color),
    Image(Handle<Image>),
}

macro_rules! number {
    ($($from:ty),*) => {$(
        impl From<$from> for UiValue {
            fn from(value: $from) -> Self {
                UiValue::Number(value as f64)
            }
        }
    )*};
}

number!(f32, f64, i32, u32, u64, usize);

impl From<bool> for UiValue {
    fn from(value: bool) -> Self {
        UiValue::Bool(value)
    }
}

impl From<Big> for UiValue {
    fn from(value: Big) -> Self {
        UiValue::Big(value)
    }
}

impl From<&str> for UiValue {
    fn from(value: &str) -> Self {
        UiValue::Text(value.to_owned())
    }
}

impl From<String> for UiValue {
    fn from(value: String) -> Self {
        UiValue::Text(value)
    }
}

impl From<Color> for UiValue {
    fn from(value: Color) -> Self {
        UiValue::Color(value)
    }
}

impl From<Handle<Image>> for UiValue {
    fn from(value: Handle<Image>) -> Self {
        UiValue::Image(value)
    }
}

/// One entry of a list, its values are found before the global ones.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiItem {
    /// Stays the same while the entry lives, its nodes are kept by it.
    pub id: String,
    pub values: HashMap<String, UiValue>,
}

impl UiItem {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            values: HashMap::default(),
        }
    }

    pub fn with(mut self, name: &str, value: impl Into<UiValue>) -> Self {
        self.values.insert(name.to_owned(), value.into());
        self
    }
}

#[derive(Debug, Default)]
struct Items {
    items: Vec<UiItem>,
    /// Position of every item by its id.
    places: HashMap<String, usize>,
}

/// Everything interfaces show. The game writes, bound nodes follow.
///
/// Writing a value that is already there costs a comparison and nothing
/// else, so a system may set all of its values every frame.
#[derive(Resource, Debug, Default)]
pub struct UiValues {
    values: HashMap<String, UiValue>,
    lists: HashMap<String, Items>,
    /// Counts the writes that changed something.
    revision: u64,
}

/// The list entry a node was made for.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct UiInItem {
    pub list: String,
    pub id: String,
}

/// A value as a placeholder finds it.
pub(crate) enum Found<'a> {
    Value(&'a UiValue),
    Index(usize),
    Id(&'a str),
}

impl UiValues {
    pub fn set(&mut self, name: &str, value: impl Into<UiValue>) {
        let value = value.into();
        match self.values.get_mut(name) {
            Some(old) if *old == value => {}
            Some(old) => {
                *old = value;
                self.revision += 1;
            }
            None => {
                self.values.insert(name.to_owned(), value);
                self.revision += 1;
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&UiValue> {
        self.values.get(name)
    }

    /// False for a value that is not there.
    pub fn bool(&self, name: &str) -> bool {
        self.get(name).is_some_and(truth)
    }

    /// Items of a list in their order. An id that comes twice is shown once.
    pub fn set_list(&mut self, name: &str, items: Vec<UiItem>) {
        if let Some(old) = self.lists.get(name)
            && old.items == items
        {
            return;
        }
        let mut places = HashMap::default();
        for (place, item) in items.iter().enumerate() {
            places.entry(item.id.clone()).or_insert(place);
        }
        self.lists.insert(name.to_owned(), Items { items, places });
        self.revision += 1;
    }

    pub fn list(&self, name: &str) -> &[UiItem] {
        self.lists.get(name).map_or(&[], |list| &list.items)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn item(&self, scope: &UiInItem) -> Option<(usize, &UiItem)> {
        let list = self.lists.get(&scope.list)?;
        let place = *list.places.get(&scope.id)?;
        Some((place, &list.items[place]))
    }

    /// The value of a name, inside a list entry that one is asked first.
    pub(crate) fn find<'a>(&'a self, name: &str, scope: Option<&'a UiInItem>) -> Option<Found<'a>> {
        if let Some(scope) = scope
            && let Some((place, item)) = self.item(scope)
        {
            if let Some(value) = item.values.get(name) {
                return Some(Found::Value(value));
            }
            match name {
                "index" => return Some(Found::Index(place)),
                "id" => return Some(Found::Id(&item.id)),
                _ => {}
            }
        }
        self.values.get(name).map(Found::Value)
    }

    /// A flag as `visible_if` reads it, `!name` turns it around.
    pub(crate) fn flag(&self, name: &str, scope: Option<&UiInItem>) -> bool {
        let (name, not) = match name.strip_prefix('!') {
            Some(name) => (name, true),
            None => (name, false),
        };
        let set = match self.find(name.trim(), scope) {
            Some(Found::Value(value)) => truth(value),
            Some(Found::Index(place)) => place != 0,
            Some(Found::Id(_)) => true,
            None => false,
        };
        set != not
    }

    /// A number from zero to one for bars and sliders.
    pub(crate) fn number(&self, name: &str, scope: Option<&UiInItem>) -> Option<f64> {
        match self.find(name, scope)? {
            Found::Value(UiValue::Number(number)) => Some(*number),
            Found::Value(UiValue::Big(number)) => Some(number.to_f64()),
            Found::Value(UiValue::Bool(set)) => Some(f64::from(u8::from(*set))),
            Found::Index(place) => Some(place as f64),
            _ => None,
        }
    }
}

impl UiValue {
    /// The value as a number, None for what is not one.
    pub(crate) fn amount(&self) -> Option<Big> {
        match self {
            UiValue::Number(number) => Some(Big::from(*number)),
            UiValue::Big(number) => Some(*number),
            _ => None,
        }
    }
}

impl Found<'_> {
    /// The value to keep for telling a change later.
    pub(crate) fn kept(&self) -> UiValue {
        match self {
            Found::Value(value) => (*value).clone(),
            Found::Index(place) => UiValue::Number(*place as f64),
            Found::Id(id) => UiValue::Text((*id).to_owned()),
        }
    }
}

fn truth(value: &UiValue) -> bool {
    match value {
        UiValue::Bool(set) => *set,
        UiValue::Number(number) => *number != 0.0,
        UiValue::Big(number) => !number.is_zero(),
        UiValue::Text(text) => !text.is_empty(),
        UiValue::Color(_) | UiValue::Image(_) => true,
    }
}

/// Format used by `{value}` and `{value:short}` for big numbers.
#[derive(Resource, Debug, Clone, Default)]
pub struct UiNumberFormat(pub Format);

/// Up to two decimals, zeros at the end left away.
fn plain(number: f64, out: &mut String) {
    let text = format!("{number:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    out.push_str(if text == "-0" { "0" } else { text });
}

fn write(
    value: &UiValue,
    format: ValueFormat,
    numbers: &Format,
    texts: Option<&Texts>,
    out: &mut String,
) {
    let scientific = Format {
        notation: Notation::Scientific,
        plain_below: 1000.0,
        ..*numbers
    };
    match value {
        // a value can name a key like a written text does
        UiValue::Text(text) => match texts {
            Some(texts) => out.push_str(&texts.resolve(text)),
            None => out.push_str(text),
        },
        UiValue::Bool(set) => out.push_str(if *set { "yes" } else { "no" }),
        UiValue::Number(number) => match format {
            ValueFormat::Plain => plain(*number, out),
            ValueFormat::Short => out.push_str(&Big::from(*number).format(numbers)),
            ValueFormat::Scientific => out.push_str(&Big::from(*number).format(&scientific)),
            ValueFormat::Decimals(decimals) => {
                out.push_str(&format!("{number:.*}", usize::from(decimals)));
            }
            ValueFormat::Duration => out.push_str(&mge_num::duration(*number)),
            ValueFormat::Percent => {
                plain((number * 1000.0).round() / 10.0, out);
                out.push('%');
            }
            ValueFormat::Int => out.push_str(&format!("{:.0}", number.floor())),
        },
        UiValue::Big(number) => match format {
            ValueFormat::Plain | ValueFormat::Short => out.push_str(&number.format(numbers)),
            ValueFormat::Scientific => out.push_str(&number.format(&scientific)),
            ValueFormat::Decimals(decimals) => out.push_str(&number.format(&Format {
                decimals,
                trim: false,
                ..*numbers
            })),
            ValueFormat::Duration => out.push_str(&mge_num::duration(number.to_f64())),
            ValueFormat::Percent => {
                out.push_str(&(*number * 100.0).format(numbers));
                out.push('%');
            }
            ValueFormat::Int => out.push_str(&number.format(&Format {
                decimals: 0,
                ..*numbers
            })),
        },
        UiValue::Color(color) => out.push_str(&color.to_srgba().to_hex()),
        UiValue::Image(_) => {}
    }
}

/// Writes a template with its values into `out`. With `texts`, text values
/// that name a key are looked up and plurals follow the language.
pub(crate) fn render(
    parts: &[TemplatePart],
    values: &UiValues,
    scope: Option<&UiInItem>,
    numbers: &Format,
    texts: Option<&Texts>,
    out: &mut String,
) {
    render_with(parts, &|name| values.find(name, scope), numbers, texts, out);
}

/// [`render`] with the values coming from `find`.
pub(crate) fn render_with<'a>(
    parts: &[TemplatePart],
    find: &dyn Fn(&str) -> Option<Found<'a>>,
    numbers: &Format,
    texts: Option<&Texts>,
    out: &mut String,
) {
    out.clear();
    for part in parts {
        match part {
            TemplatePart::Literal(text) => out.push_str(text),
            TemplatePart::Value { name, format } => match find(name) {
                Some(Found::Value(value)) => write(value, *format, numbers, texts, out),
                Some(Found::Index(place)) => out.push_str(&place.to_string()),
                Some(Found::Id(id)) => out.push_str(id),
                // a typo shows while developing and is quiet in a release
                None if cfg!(debug_assertions) => {
                    out.push('?');
                    out.push_str(name);
                    out.push('?');
                }
                None => {}
            },
            TemplatePart::Plural {
                name,
                format,
                forms,
            } => {
                let found = find(name);
                let count = match &found {
                    Some(Found::Value(UiValue::Number(number))) => count_of(*number),
                    Some(Found::Value(UiValue::Big(number))) => count_of(number.to_f64()),
                    Some(Found::Index(place)) => Some(*place as u64),
                    _ => None,
                };
                let category = count.map_or(Category::Other, |n| match texts {
                    Some(texts) => texts.category(n),
                    None => plural("en", n),
                });
                for piece in form_of(forms, category).split_inclusive('#') {
                    match (piece.strip_suffix('#'), &found) {
                        (Some(before), Some(Found::Value(value))) => {
                            out.push_str(before);
                            write(value, *format, numbers, texts, out);
                        }
                        (Some(before), Some(Found::Index(place))) => {
                            out.push_str(before);
                            out.push_str(&place.to_string());
                        }
                        _ => out.push_str(piece),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::parse_template;

    use super::*;

    fn show(text: &str, values: &UiValues) -> String {
        let mut out = String::new();
        render(
            &parse_template(text),
            values,
            None,
            &Format::default(),
            None,
            &mut out,
        );
        out
    }

    #[test]
    fn numbers_are_written_by_their_format() {
        let mut values = UiValues::default();
        values.set("n", 1234.5);
        values.set("big", Big::new(1.5, 9));
        values.set("part", 0.256);
        values.set("time", 200.0);
        assert_eq!(show("{n}", &values), "1234.5");
        assert_eq!(show("{n:int}", &values), "1234");
        assert_eq!(show("{n:0.00}", &values), "1234.50");
        assert_eq!(show("{n:short}", &values), "1.23 K");
        assert_eq!(show("{big}", &values), "1.5 B");
        assert_eq!(show("{big:sci}", &values), "1.5e9");
        assert_eq!(show("{part:percent}", &values), "25.6%");
        assert_eq!(show("{time:duration}", &values), "3m 20s");
        assert_eq!(show("{{n}}", &values), "{n}");
    }

    #[test]
    fn an_item_is_asked_before_the_globals() {
        let mut values = UiValues::default();
        values.set("name", "global");
        values.set("rest", "kept");
        let items = vec![
            UiItem::new("farm").with("name", "Farm"),
            UiItem::new("mine").with("name", "Mine"),
        ];
        values.set_list("generators", items);
        let scope = UiInItem {
            list: "generators".into(),
            id: "mine".into(),
        };
        let mut out = String::new();
        let parts = parse_template("{index} {id} {name} {rest}");
        render(
            &parts,
            &values,
            Some(&scope),
            &Format::default(),
            None,
            &mut out,
        );
        assert_eq!(out, "1 mine Mine kept");
        assert!(values.flag("index", Some(&scope)));
        assert!(!values.flag("!name", Some(&scope)));
    }

    #[test]
    fn only_new_values_count_as_a_change() {
        let mut values = UiValues::default();
        values.set("gold", 5.0);
        values.set_list("list", vec![UiItem::new("a")]);
        let before = values.revision();
        values.set("gold", 5.0);
        values.set_list("list", vec![UiItem::new("a")]);
        assert_eq!(values.revision(), before);
        values.set("gold", 6.0);
        assert_eq!(values.revision(), before + 1);
    }
}

/// Values for one interface instead of the shared ones. On its [`UiRoot`],
/// an editor shows sample values this way.
///
/// [`UiRoot`]: super::UiRoot
#[derive(Component, Debug, Default)]
pub struct UiValuesOverride(pub UiValues);

/// The values each interface reads.
#[derive(SystemParam)]
pub(crate) struct Values<'w, 's> {
    shared: Res<'w, UiValues>,
    own: Query<'w, 's, &'static UiValuesOverride>,
}

impl Values<'_, '_> {
    pub fn of(&self, interface: Entity) -> &UiValues {
        self.own.get(interface).map_or(&*self.shared, |own| &own.0)
    }
}
