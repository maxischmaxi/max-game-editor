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
mod screens;
mod spawn;
mod tooltip;
mod values;
mod widgets;
mod world;

use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::ui::UiSystems;

pub use screens::{Ui, UiBlocksGame};
pub use spawn::{MgeUi, MgeUiLoader, UiFiles, UiHandles, UiNode, UiRoot, UiSlot, node_of};
pub use values::{UiInItem, UiItem, UiNumberFormat, UiValue, UiValues, UiValuesOverride};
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

/// Loads and runs interfaces. Part of [`crate::MgePlugin`].
///
/// Buttons, sliders and toggles are those of `bevy::ui_widgets`, whose
/// plugins come with Bevy's `DefaultPlugins`.
pub struct InterfacePlugin;

impl Plugin for InterfacePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<MgeUi>()
            .init_asset_loader::<MgeUiLoader>()
            .init_resource::<UiHandles>()
            .init_resource::<UiValues>()
            .init_resource::<UiNumberFormat>()
            .init_resource::<UiBlocksGame>()
            .init_resource::<UiScale>()
            .init_resource::<screens::Shown>()
            .init_resource::<bind::Rebind>()
            .init_resource::<world::Floats>()
            .add_message::<UiAction>()
            .add_observer(widgets::activate)
            .add_observer(widgets::slide)
            .add_observer(widgets::switch)
            .add_observer(screens::forget)
            .add_systems(PreUpdate, spawn::collect)
            .add_systems(Update, (widgets::repeat, screens::block).chain())
            .add_systems(
                PostUpdate,
                (
                    (
                        screens::resolve,
                        spawn::reload,
                        spawn::build,
                        bind::gate,
                        bind::lists,
                        bind::texts,
                        bind::flags,
                        bind::bars,
                        widgets::follow,
                        widgets::show,
                        widgets::restyle,
                        tooltip::tooltip,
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
