use bevy_math::Vec2;
use mge_format::*;

fn node(id: u32, parent: Option<u32>, widget: UiWidgetDef) -> UiNodeDef {
    UiNodeDef {
        id,
        parent,
        name: format!("node {id}"),
        widget,
        ..Default::default()
    }
}

fn text(text: &str) -> UiWidgetDef {
    UiWidgetDef::Text {
        text: text.to_owned(),
    }
}

fn hud() -> UiDef {
    let mut root = node(1, None, UiWidgetDef::Panel);
    root.layout = UiLayoutDef {
        direction: UiDirection::Row,
        gap: 8.0,
        padding: UiEdges::all(12.0),
        width: UiSize::Percent(100.0),
        height: UiSize::Fill(1.0),
        anchor: Some(UiAnchorDef {
            to: UiCorner::TopRight,
            offset: Vec2::new(16.0, 16.0),
        }),
        scroll: UiScroll::Vertical,
        ..Default::default()
    };
    root.look = UiLookDef {
        style: "panel".to_owned(),
        border: Some(UiBorder {
            width: 2.0,
            color: Rgba::BLACK,
        }),
        hovered: Some(Box::new(UiStateLook {
            scale: Some(1.05),
            ..Default::default()
        })),
        ..Default::default()
    };
    let mut gold = node(2, Some(1), text("{gold:short} gold"));
    gold.visible_if = "has_gold".to_owned();
    gold.tooltip = "{rate:0.1}/s".to_owned();
    let buy = UiWidgetDef::Button {
        action: "buy".to_owned(),
        argument: "{id}".to_owned(),
        repeat: 0.1,
        shortcut: "buy".to_owned(),
    };
    let fill = UiFill::Image {
        image: AssetRef::new("ui/bar.png"),
        tint: Rgba::WHITE,
        slice: 4.0,
    };
    UiDef {
        theme: Some(AssetRef::new("ui/theme.ui.ron")),
        styles: vec![UiStyleDef {
            name: "panel".to_owned(),
            look: UiLookDef {
                background: Some(UiFill::Color(Rgba::rgb(0.1, 0.1, 0.1))),
                radius: Some(6.0),
                text: Some(UiTextLook {
                    font: Some(AssetRef::new("fonts/main.ttf")),
                    ..Default::default()
                }),
                ..Default::default()
            },
        }],
        nodes: vec![
            root,
            gold,
            node(
                3,
                Some(1),
                UiWidgetDef::List {
                    items: "generators".to_owned(),
                },
            ),
            node(4, Some(3), buy),
            node(
                5,
                Some(1),
                UiWidgetDef::Bar {
                    value: "progress".to_owned(),
                    fill,
                    direction: UiDirection::Row,
                },
            ),
            node(
                6,
                Some(1),
                UiWidgetDef::Instance {
                    ui: AssetRef::new("ui/clock.ui.ron"),
                },
            ),
        ],
        ..Default::default()
    }
}

#[test]
fn interfaces_round_trip() {
    let def = hud();
    let ron = def.to_ron().unwrap();
    assert_eq!(UiDef::from_ron(&ron).unwrap(), def);
    let bytes = def.to_bytes().unwrap();
    assert_eq!(UiDef::from_bytes(&bytes).unwrap(), def);
    assert!(def.problems("ui/hud.ui.ron", None).is_empty());
}

#[test]
fn an_interface_names_its_files() {
    let refs: Vec<String> = hud().refs().into_iter().map(|file| file.0).collect();
    assert_eq!(
        refs,
        [
            "ui/theme.ui.ron",
            "fonts/main.ttf",
            "ui/bar.png",
            "ui/clock.ui.ron"
        ]
    );
}

#[test]
fn templates_split_into_parts() {
    let value = |name: &str, format| TemplatePart::Value {
        name: name.to_owned(),
        format,
    };
    let literal = |text: &str| TemplatePart::Literal(text.to_owned());
    assert_eq!(
        parse_template("{gold:short} gold, {rate:0.1}/s"),
        [
            value("gold", ValueFormat::Short),
            literal(" gold, "),
            value("rate", ValueFormat::Decimals(1)),
            literal("/s"),
        ]
    );
    assert_eq!(
        parse_template("{ name }"),
        [value("name", ValueFormat::Plain)]
    );
    assert_eq!(
        parse_template("{t:duration}"),
        [value("t", ValueFormat::Duration)]
    );
    assert_eq!(
        parse_template("{c:percent}"),
        [value("c", ValueFormat::Percent)]
    );
    assert_eq!(parse_template("{n:int}"), [value("n", ValueFormat::Int)]);
    assert_eq!(
        parse_template("{n:sci}"),
        [value("n", ValueFormat::Scientific)]
    );
    assert_eq!(
        parse_template("{n:0.00}"),
        [value("n", ValueFormat::Decimals(2))]
    );
    assert_eq!(parse_template("plain"), [literal("plain")]);
    assert!(parse_template("").is_empty());
    assert!(!has_placeholders(&parse_template("plain")));
    assert!(has_placeholders(&parse_template("a {b}")));
}

#[test]
fn braces_can_be_escaped() {
    let literal = |text: &str| TemplatePart::Literal(text.to_owned());
    assert_eq!(parse_template("{{gold}}"), [literal("{gold}")]);
    assert_eq!(parse_template("open { end"), [literal("open { end")]);
}

#[test]
fn a_list_needs_one_child() {
    let mut def = hud();
    def.nodes.push(node(7, Some(3), UiWidgetDef::Panel));
    assert_eq!(
        def.problems("", None),
        [UiProblem::ListChildren { node: 2, found: 2 }]
    );
    def.nodes.retain(|node| node.parent != Some(3));
    assert_eq!(
        def.problems("", None),
        [UiProblem::ListChildren { node: 2, found: 0 }]
    );
}

#[test]
fn an_instance_must_not_include_itself() {
    let def = hud();
    assert_eq!(
        def.problems("ui/clock.ui.ron", None),
        [UiProblem::SelfInstance { node: 5 }]
    );
}

#[test]
fn broken_trees_are_problems() {
    let mut def = UiDef {
        nodes: vec![
            node(1, Some(2), UiWidgetDef::Panel),
            node(2, Some(1), UiWidgetDef::Panel),
            node(3, Some(9), UiWidgetDef::Panel),
            node(3, None, UiWidgetDef::Panel),
        ],
        ..Default::default()
    };
    def.nodes[2].look.style = "gone".to_owned();
    let problems = def.problems("", None);
    assert!(problems.contains(&UiProblem::Cycle { node: 0 }));
    assert!(problems.contains(&UiProblem::Cycle { node: 1 }));
    assert!(problems.contains(&UiProblem::MissingParent { node: 2 }));
    assert!(problems.contains(&UiProblem::UnknownStyle { node: 2 }));
    assert!(problems.contains(&UiProblem::DuplicateId { node: 3 }));
}

#[test]
fn styles_build_on_each_other_and_on_the_theme() {
    let style = |name: &str, look: UiLookDef| UiStyleDef {
        name: name.to_owned(),
        look,
    };
    let theme = UiDef {
        styles: vec![style(
            "base",
            UiLookDef {
                radius: Some(4.0),
                opacity: Some(0.5),
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let def = UiDef {
        styles: vec![style(
            "button",
            UiLookDef {
                style: "base".to_owned(),
                radius: Some(8.0),
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let look = UiLookDef {
        style: "button".to_owned(),
        ..Default::default()
    };
    let full = def.resolved(&look, Some(&theme));
    assert_eq!(full.radius, Some(8.0));
    assert_eq!(full.opacity, Some(0.5));
    assert_eq!(def.resolved(&look, None).opacity, None);
    assert!(def.problems("", Some(&theme)).is_empty());
    assert_eq!(
        def.problems("", None),
        [UiProblem::UnknownParentStyle { style: 0 }]
    );
}

#[test]
fn the_window_scales_the_reference() {
    let reference = Vec2::new(1920.0, 1080.0);
    let window = Vec2::new(960.0, 1080.0);
    assert_eq!(UiScaleMode::None.scale(reference, window), 1.0);
    assert_eq!(UiScaleMode::Height.scale(reference, window), 1.0);
    assert_eq!(UiScaleMode::Width.scale(reference, window), 0.5);
    assert_eq!(UiScaleMode::Fit.scale(reference, window), 0.5);
    assert_eq!(UiScaleMode::Fit.scale(reference, Vec2::ZERO), 1.0);
}

fn tree() -> UiDef {
    UiDef {
        nodes: vec![
            node(1, None, UiWidgetDef::Panel),
            node(2, Some(1), UiWidgetDef::Panel),
            node(3, Some(2), text("a")),
            node(4, Some(1), text("b")),
        ],
        ..Default::default()
    }
}

fn ids(def: &UiDef, parent: Option<u32>) -> Vec<u32> {
    def.children(parent).map(|node| node.id).collect()
}

#[test]
fn reparenting_under_a_descendant_is_refused() {
    let mut def = tree();
    assert!(!def.reparent(1, Some(3), 0));
    assert!(!def.reparent(2, Some(2), 0));
    assert_eq!(def, tree());
    assert!(def.reparent(4, Some(2), 0));
    assert_eq!(ids(&def, Some(2)), [4, 3]);
    assert!(def.reparent(3, Some(1), 5));
    assert_eq!(ids(&def, Some(1)), [2, 3]);
    assert!(def.reparent(3, Some(1), 0));
    assert_eq!(ids(&def, Some(1)), [3, 2]);
    assert!(def.problems("ui/a.ui.ron", None).is_empty());
}

#[test]
fn removing_a_node_takes_its_subtree() {
    let mut def = tree();
    let taken: Vec<u32> = def.remove(2).iter().map(|node| node.id).collect();
    assert_eq!(taken, [2, 3]);
    assert_eq!(ids(&def, Some(1)), [4]);
    assert!(def.remove(9).is_empty());
}

#[test]
fn duplicating_gives_new_ids() {
    let mut def = tree();
    let copy = def.duplicate(2).unwrap();
    assert_eq!(copy, 5);
    assert_eq!(ids(&def, Some(1)), [2, 5, 4]);
    assert_eq!(ids(&def, Some(5)), [6]);
    assert_eq!(def.node(6).unwrap().widget, text("a"));
    assert!(def.problems("ui/a.ui.ron", None).is_empty());
}

#[test]
fn bindings_list_every_placeholder() {
    let mut def = UiDef {
        nodes: vec![
            node(1, None, text("{gold:short} and {name}")),
            node(
                2,
                None,
                UiWidgetDef::Bar {
                    value: "progress".into(),
                    fill: UiFill::Color(Rgba::WHITE),
                    direction: UiDirection::Row,
                },
            ),
            node(3, None, text("{{no}} {name:int}")),
        ],
        ..Default::default()
    };
    def.nodes[0].visible_if = "!shop_open".into();
    def.nodes[1].tooltip = "{gold} of {goal}".into();
    let named = |name: &str, usage| UiBinding {
        name: name.into(),
        usage,
    };
    assert_eq!(
        def.bindings(),
        [
            named("shop_open", UiUsage::Flag),
            named("gold", UiUsage::Text(ValueFormat::Short)),
            named("name", UiUsage::Text(ValueFormat::Int)),
            named("goal", UiUsage::Text(ValueFormat::Plain)),
            named("progress", UiUsage::Number),
        ]
    );
}

#[test]
fn list_bindings_know_their_fields() {
    let mut def = UiDef {
        nodes: vec![
            node(
                1,
                None,
                UiWidgetDef::List {
                    items: "generators".into(),
                },
            ),
            node(2, Some(1), UiWidgetDef::Panel),
            node(3, Some(2), text("{index} {name} {cost:short}")),
            node(4, None, text("{gold}")),
        ],
        ..Default::default()
    };
    def.nodes[1].enabled_if = "affordable".into();
    def.nodes[0].visible_if = "open".into();
    let bindings = def.bindings();
    assert_eq!(bindings.len(), 3);
    assert_eq!(bindings[0].name, "open");
    assert_eq!(bindings[2].name, "gold");
    let UiUsage::List { fields } = &bindings[1].usage else {
        panic!("generators is no list");
    };
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, ["affordable", "name", "cost"]);
    assert_eq!(fields[2].usage, UiUsage::Text(ValueFormat::Short));
}

#[test]
fn colours_images_and_motions_are_bound() {
    let image = UiWidgetDef::Image {
        image: AssetRef::new(""),
        tint: Rgba::WHITE,
        keep_aspect: true,
        action: String::new(),
        sheet: None,
        frame: String::new(),
        value: "icon".into(),
    };
    let mut def = UiDef {
        nodes: vec![node(1, None, image), node(2, None, text("{gold}"))],
        ..Default::default()
    };
    def.nodes[0].color = "rarity".into();
    def.nodes[0].motion.on = "gold".into();
    def.nodes[0].motion.pulse_if = "affordable".into();
    def.nodes[0].tooltip_ui = Some(AssetRef::new("ui/tip.ui.ron"));
    let tip = UiDef {
        nodes: vec![node(1, None, text("{cost:short}"))],
        ..Default::default()
    };
    let bindings = def.bindings_with(&|other| {
        (other.as_str() == "ui/tip.ui.ron").then(|| tip.bindings())
    });
    let usage = |name: &str| {
        let found = bindings.iter().find(|binding| binding.name == name);
        found.map(|binding| binding.usage.clone())
    };
    assert_eq!(usage("rarity"), Some(UiUsage::Color));
    assert_eq!(usage("icon"), Some(UiUsage::Image));
    assert_eq!(usage("affordable"), Some(UiUsage::Flag));
    // watching a value does not say how it is shown
    assert_eq!(usage("gold"), Some(UiUsage::Text(ValueFormat::Plain)));
    assert_eq!(usage("cost"), Some(UiUsage::Text(ValueFormat::Short)));
    // an interface without its tooltip still roundtrips
    let read = UiDef::from_ron(&def.to_ron().unwrap()).unwrap();
    assert_eq!(read, def);
}

#[test]
fn a_tween_ends_at_rest() {
    let tween = UiTween {
        pose: UiPose {
            offset: Vec2::new(0.0, 10.0),
            scale: 2.0,
            opacity: 0.0,
            rotation: 90.0,
        },
        seconds: 0.5,
        delay: 0.25,
        ease: UiEase::Linear,
    };
    assert_eq!(tween.settle(0.0), tween.pose);
    // it waits out the delay
    assert_eq!(tween.settle(0.25), tween.pose);
    let half = tween.settle(0.5);
    assert_eq!((half.offset.y, half.scale, half.opacity), (5.0, 1.5, 0.5));
    assert_eq!(tween.settle(0.75), UiPose::default());
    assert!(tween.settled(0.75) && !tween.settled(0.7));
    // a swing is back where it started after its time
    assert_eq!(tween.swing(0.0), UiPose::default());
    assert_eq!(tween.swing(0.5), UiPose::default());
    assert_ne!(tween.swing(0.25), UiPose::default());
    for ease in UiEase::ALL {
        assert_eq!((ease.at(0.0), ease.at(1.0)), (0.0, 1.0));
    }
}
