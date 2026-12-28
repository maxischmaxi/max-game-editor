//! Game ui from `.ui` documents: the game sets values and reads actions,
//! the document says what is shown.
//!
//! ```ignore
//! fn hud(mut ui: Ui, mut values: ResMut<UiValues>) {
//!     ui.show("hud");
//!     values.set("money", Big::from(1500.0));
//! }
//!
//! fn buy(mut actions: MessageReader<UiAction>) {
//!     for action in actions.read() {
//!         if action.name == "buy" { /* action.item is the row */ }
//!     }
//! }
//! ```
//!
//! Sliders and toggles are controlled: they send their [`UiAction`] and
//! then show whatever the value they are bound to says. The game stores
//! the new value and writes it back to [`UiValues`].

mod bind;
mod fields;
mod fonts;
mod motion;
mod navigate;
mod screens;
mod spawn;
mod tooltip;
mod values;
mod widgets;
mod world;

use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::ui::UiSystems;

pub use fonts::UiFonts;
pub use motion::UiMotionEnabled;
pub use navigate::{
    BINDINGS, REBIND, RESET_BINDINGS, UiFocus, UiNavigation, handle_rebind_actions,
    publish_bindings,
};
pub use screens::{Ui, UiBlocksGame};
pub use spawn::{
    MgeUi, MgeUiLoader, UiFiles, UiHandles, UiNode, UiRoot, UiSlot, node_of, place_self,
};
pub use values::{UiInItem, UiItem, UiNumberFormat, UiValue, UiValues, UiValuesOverride};
pub use widgets::UiFocused;
pub use world::{UiFollow, UiWorldCamera};

/// A button was pressed, a slider moved or a toggle switched.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct UiAction {
    pub name: String,
    /// The button's argument with placeholders filled, e.g. the item id in a list.
    pub argument: String,
    /// New value of a slider (or 0/1 of a toggle).
    pub value: f32,
    /// Id of the list item the widget sits in, empty outside lists.
    pub item: String,
}

/// Something was pressed, and clicks. An [`UiAction`] also tells of every
/// letter that is written and every step of a slider, those are silent.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct Clicked;

/// Loads and runs interfaces. Part of [`crate::MgePlugin`].
///
/// Buttons, sliders and toggles are those of `bevy::ui_widgets`, whose
/// plugins come with Bevy's `DefaultPlugins`.
pub struct InterfacePlugin;

impl Plugin for InterfacePlugin {
    fn build(&self, app: &mut App) {
        // a page cannot close itself, a "Quit" button hides with `visible_if`
        let mut values = UiValues::default();
        values.set("can_quit", crate::platform::can_quit());
        app.insert_resource(values);
        app.init_asset::<MgeUi>()
            .init_asset_loader::<MgeUiLoader>()
            .init_resource::<UiHandles>()
            .init_resource::<UiNumberFormat>()
            .init_resource::<UiFonts>()
            .init_resource::<crate::text::Texts>()
            .init_resource::<UiBlocksGame>()
            .init_resource::<UiScale>()
            .init_resource::<screens::Shown>()
            .init_resource::<bind::Rebind>()
            .init_resource::<world::Floats>()
            .init_resource::<UiNavigation>()
            .init_resource::<UiFocus>()
            .init_resource::<UiMotionEnabled>()
            .add_message::<UiAction>()
            .add_message::<Clicked>()
            .add_observer(widgets::activate)
            .add_observer(widgets::slide)
            .add_observer(widgets::switch)
            .add_observer(fields::written)
            .add_observer(fields::open)
            .add_observer(screens::forget)
            .add_systems(PreUpdate, (spawn::collect, fonts::collect))
            .add_systems(
                PreUpdate,
                (
                    navigate::cover,
                    // keys are letters while a field is written into
                    (navigate::navigate, navigate::shortcuts)
                        .chain()
                        .run_if(not(fields::writing)),
                )
                    .chain()
                    .after(crate::input::update),
            )
            .add_systems(
                Update,
                (
                    widgets::repeat,
                    widgets::flash,
                    screens::block,
                    fields::submit,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    (
                        navigate::publish,
                        screens::resolve,
                        spawn::reload,
                        spawn::build,
                        bind::numbers,
                        bind::gate,
                        bind::lists,
                        bind::texts,
                        bind::flags,
                        bind::bars,
                        (bind::images, widgets::colors).chain(),
                        (
                            widgets::follow,
                            fields::fields,
                            fields::follow,
                            fields::show,
                        )
                            .chain(),
                        widgets::show,
                        widgets::glyphs,
                        widgets::sheet_frames,
                        widgets::restyle,
                        (motion::watch, motion::pose, motion::opacity).chain(),
                        tooltip::tooltip,
                        fonts::apply,
                        screens::scale,
                    )
                        .chain(),
                    (world::floats, world::follow)
                        .chain()
                        .after(TransformSystems::Propagate),
                )
                    .before(UiSystems::Prepare),
            );
        #[cfg(feature = "picking")]
        app.add_systems(Update, screens::gate_world.after(screens::block));
    }
}

#[cfg(test)]
mod tests {
    use bevy::text::{EditableText, FontCx, LayoutCx, apply_text_edits};
    use bevy::ui_widgets::{Activate, ValueChange};

    use super::*;

    /// How many actions and how many clicks there were since the last look.
    fn heard(app: &mut App) -> (usize, usize) {
        app.world_mut().flush();
        let actions = app.world_mut().resource_mut::<Messages<UiAction>>();
        let actions = actions.into_inner().drain().count();
        let clicks = app.world_mut().resource_mut::<Messages<Clicked>>();
        (actions, clicks.into_inner().drain().count())
    }

    #[test]
    fn what_is_pressed_clicks_what_is_dragged_or_written_does_not() {
        let mut app = App::new();
        app.add_message::<UiAction>()
            .add_message::<Clicked>()
            .init_resource::<UiValues>()
            .init_resource::<UiNumberFormat>()
            .init_resource::<FontCx>()
            .init_resource::<LayoutCx>()
            .init_resource::<bevy::clipboard::Clipboard>()
            .add_observer(widgets::activate)
            .add_observer(widgets::slide)
            .add_observer(widgets::switch)
            .add_observer(fields::written)
            .add_systems(Update, apply_text_edits);
        let action = || "act".to_owned();

        let button = widgets::UiButton {
            action: action(),
            argument: Vec::new(),
            repeat: 0.0,
            held: 0.0,
            shortcut: String::new(),
        };
        let of = UiNode {
            id: 1,
            interface: Entity::PLACEHOLDER,
        };
        let entity = app.world_mut().spawn((of, button)).id();
        app.world_mut().trigger(Activate { entity });
        assert_eq!(heard(&mut app), (1, 1));

        let (value, action) = (String::new(), action());
        let toggle = widgets::BoundToggle {
            value: value.clone(),
            action: action.clone(),
        };
        let source = app.world_mut().spawn(toggle).id();
        app.world_mut().trigger(ValueChange {
            source,
            value: true,
            is_final: true,
        });
        assert_eq!(heard(&mut app), (1, 1));

        let slider = widgets::BoundSlider {
            value,
            action: action.clone(),
        };
        let source = app.world_mut().spawn(slider).id();
        for step in 1..=5 {
            app.world_mut().trigger(ValueChange {
                source,
                value: step as f32 / 5.0,
                is_final: step == 5,
            });
        }
        assert_eq!(heard(&mut app), (5, 0));

        let input = fields::BoundInput {
            action,
            ..default()
        };
        app.world_mut().spawn((input, EditableText::new("a")));
        app.update();
        assert_eq!(heard(&mut app), (1, 0));
    }
}
