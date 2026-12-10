use mge_format::*;

fn shop() -> TextDef {
    let entry = |key: &str, note: &str, texts: &[(&str, &str)]| TextEntry {
        key: key.to_owned(),
        note: note.to_owned(),
        texts: (texts.iter())
            .map(|(code, text)| ((*code).to_owned(), (*text).to_owned()))
            .collect(),
    };
    TextDef {
        entries: vec![
            entry("shop.title", "heading", &[("en", "Shop"), ("de", "Laden")]),
            entry("shop.buy", "", &[("en", "Buy \"{name}\""), ("de", "")]),
        ],
    }
}

#[test]
fn texts_round_trip() {
    let texts = shop();
    assert_eq!(TextDef::from_ron(&texts.to_ron().unwrap()).unwrap(), texts);
    assert_eq!(TextDef::decode(&texts.to_bytes().unwrap()).unwrap(), texts);
    let kind = AssetRef::new("text/shop.text.ron").document_kind();
    assert_eq!(kind, Some("text"));

    // an empty text is not translated
    let mut german = LangDef::default();
    texts.collect("de", &mut german);
    assert_eq!(german.texts.len(), 1);
    assert_eq!(german.texts["shop.title"], "Laden");
    assert_eq!(
        LangDef::decode(&german.to_bytes().unwrap()).unwrap(),
        german
    );
    assert_eq!(lang_file("pt-BR"), "text/pt-BR.lang");
}

#[test]
fn keys_are_validated() {
    assert!(valid_key("shop.title"));
    assert!(valid_key("tier_2"));
    assert!(!valid_key(""));
    assert!(!valid_key("shop title"));
    assert!(!valid_key("a#b"));

    assert_eq!(text_key("#shop.title"), Some("shop.title"));
    assert_eq!(text_key("shop.title"), None);
    assert_eq!(text_key("##tag"), None);
    assert_eq!(text_key("#1 of {n}"), None, "not a key, a plain text");
    assert_eq!(literal_text("##tag"), "#tag");
    assert_eq!(literal_text("Plain"), "Plain");
}

#[test]
fn the_world_keeps_its_languages() {
    let world = WorldDef {
        languages: vec!["en".into(), "de".into()],
        fallback_fonts: vec!["assets/fonts/noto_jp.ttf".into()],
        ..Default::default()
    };
    assert_eq!(WorldDef::from_ron(&world.to_ron().unwrap()).unwrap(), world);
    assert_eq!(WorldDef::decode(&world.to_bytes().unwrap()).unwrap(), world);
    assert_eq!(world.refs(), ["assets/fonts/noto_jp.ttf".into()]);
    assert_eq!(world.source_language(), "en");

    // a world from before languages is English
    let old: WorldDef = ron::from_str("(name: \"old\")").unwrap();
    assert_eq!(old.languages, ["en"]);
    assert!(old.fallback_fonts.is_empty());
}

#[test]
fn plural_forms_are_parsed() {
    let parts = parse_template("{count|one:# coin|other:# coins} left");
    assert_eq!(
        parts,
        [
            TemplatePart::Plural {
                name: "count".into(),
                format: ValueFormat::Plain,
                forms: vec![
                    ("one".into(), "# coin".into()),
                    ("other".into(), "# coins".into())
                ],
            },
            TemplatePart::Literal(" left".into()),
        ]
    );
    assert!(has_placeholders(&parts));
    let parts = parse_template("{gold:short|other:# gold}");
    assert!(matches!(
        &parts[0],
        TemplatePart::Plural {
            format: ValueFormat::Short,
            ..
        }
    ));
}

#[test]
fn shown_strings_are_visited() {
    let mut table = TableDef {
        row_type: String::new(),
        columns: vec![
            ColumnDef {
                name: "label".into(),
                kind: ColumnKind::String,
                doc: String::new(),
            },
            ColumnDef {
                name: "cost".into(),
                kind: ColumnKind::Int,
                doc: String::new(),
            },
        ],
        rows: vec![RowDef {
            id: "mine".into(),
            cells: vec![
                PropertyValue::String("#gen.mine".into()),
                PropertyValue::Int(5),
            ],
        }],
    };
    let mut seen = Vec::new();
    table.visit_texts(&mut |text| seen.push(text.clone()));
    assert_eq!(seen, ["#gen.mine"]);
}
