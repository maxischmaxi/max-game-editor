//! Multiplayer for games made with the editor: one server decides, clients show.
//!
//! The server and its clients spawn the same maps, so what a map placed
//! exists on every side already and goes by the id the editor gave it.
//! The server sends the components a game registers with
//! [`ReplicateExt::replicate`] whenever they change, and both sides talk in
//! the messages registered with [`NetMessageExt`].
//!
//! ```ignore
//! app.add_plugins(NetPlugin::default())
//!     .replicate::<Transform>()
//!     .client_message::<Move>(Delivery::Loose);
//! // one app
//! commands.insert_resource(NetServer::listen(bind, public, 16)?);
//! // the others
//! commands.insert_resource(NetClient::connect(server)?);
//! ```

mod client;
mod ids;
mod messages;
mod protocol;
#[cfg(feature = "avian3d")]
mod predict;
mod replicate;
mod server;
mod smooth;

use bevy::prelude::*;

pub use client::{NetClient, NetStatus};
pub use ids::{NetEntities, NetId, NetOwner, NetSpawn};
pub use messages::{Delivery, FromClient, FromServer, NetMessageExt, Target, ToClients, ToServer};
#[cfg(feature = "avian3d")]
pub use predict::{CharacterInput, CharacterSync, NetCharacter, Prediction};
pub use replicate::ReplicateExt;
pub use smooth::{Blend, NetView, Smooth};
pub use server::{ClientJoined, ClientLeft, NetServer};

pub mod prelude {
    pub use crate::{
        ClientJoined, ClientLeft, Delivery, FromClient, FromServer, HOST, NetClient, NetConfig,
        NetEntities, NetId, NetMessageExt, NetOwner, NetPlugin, NetServer, NetSet, NetSpawn,
        NetStatus, NetTick, NetView, Predicted, ReplicateExt, Target, ToClients, ToServer,
    };
    #[cfg(feature = "avian3d")]
    pub use crate::{CharacterInput, CharacterSync, NetCharacter, Prediction};
}

/// On a client: what this client moves by itself, ahead of the server. The
/// smooth values of the server are not shown on it.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Predicted;

/// The client a listen server is itself.
pub const HOST: u64 = 0;

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("the socket could not be opened: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Transport(String),
}

/// How the game talks. The same on the server and on its clients.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct NetConfig {
    /// What tells this game and this version of it from others. A server
    /// refuses a client with another one.
    pub game: String,
    /// How often a second the server sends the state.
    pub rate: f32,
    /// A client opens the maps the server has open.
    pub follow_maps: bool,
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            game: String::new(),
            rate: 20.0,
            follow_maps: true,
        }
    }
}

impl NetConfig {
    /// Seconds between two ticks.
    pub fn step(&self) -> f32 {
        1.0 / self.rate.clamp(1.0, 240.0)
    }
}

/// The tick of the server: it counts on the server and follows on a client.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetTick(pub u32);

/// When the server sends next.
#[derive(Resource, Debug, Default)]
pub(crate) struct Clock {
    left: f32,
    due: bool,
}

pub(crate) fn due(clock: Res<Clock>) -> bool {
    clock.due
}

/// Where the network runs in a frame.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetSet {
    /// In `PreUpdate`: what arrived is read, the game sees it in `Update`.
    Receive,
    /// In `PostUpdate`: the server looks at what changed.
    Collect,
    /// In `PostUpdate`: the messages of the game are packed.
    Messages,
    /// In `PostUpdate`: everything goes out.
    Send,
}

#[derive(Debug, Clone, Default)]
pub struct NetPlugin {
    pub config: NetConfig,
}

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        let server = resource_exists::<NetServer>;
        let client = resource_exists::<NetClient>;
        app.insert_resource(self.config.clone())
            // places go over the wire as the scene has them, so it stays put
            .init_resource::<mge_runtime::origin::OriginHeld>()
            .init_resource::<NetEntities>()
            .init_resource::<NetStatus>()
            .init_resource::<NetTick>()
            .init_resource::<Clock>()
            .init_resource::<ids::Lost>()
            .init_resource::<replicate::Kinds>()
            .init_resource::<replicate::Sent>()
            .init_resource::<replicate::Held>()
            .init_resource::<replicate::Arriving>()
            .init_resource::<NetView>()
            .init_resource::<messages::Routes>()
            .add_message::<ClientJoined>()
            .add_message::<ClientLeft>()
            .add_observer(ids::remember)
            .add_observer(ids::forget)
            .add_observer(ids::name_placed)
            .configure_sets(
                PostUpdate,
                (NetSet::Collect, NetSet::Messages, NetSet::Send).chain(),
            )
            .add_systems(
                PreUpdate,
                (
                    server::receive.run_if(server),
                    (client::receive, replicate::settle).chain().run_if(client),
                    client::idle.run_if(not(client)),
                )
                    .in_set(NetSet::Receive),
            )
            .add_systems(
                PreUpdate,
                smooth::advance.after(NetSet::Receive).run_if(client),
            )
            .add_systems(
                PostUpdate,
                (
                    (server::clock, server::name_spawned)
                        .chain()
                        .before(NetSet::Collect)
                        .run_if(server),
                    (
                        (server::send.run_if(due), server::flush)
                            .chain()
                            .run_if(server),
                        client::flush.run_if(client),
                        forget_lost.run_if(not(server)),
                    )
                        .in_set(NetSet::Send),
                ),
            )
            .replicate::<NetOwner>();
        #[cfg(feature = "avian3d")]
        predict::plugin(app);
    }
}

/// Only a server tells anybody what is gone.
fn forget_lost(mut lost: ResMut<ids::Lost>) {
    lost.0.clear();
}

/// What both sides must agree on: the game and what it registered, in order.
pub(crate) fn protocol_of(world: &World) -> u64 {
    let mut text = world.resource::<NetConfig>().game.clone();
    for kind in &world.resource::<replicate::Kinds>().0 {
        text.push('|');
        text.push_str(kind.name);
    }
    let routes = world.resource::<messages::Routes>();
    for (name, _) in &routes.up {
        text.push('<');
        text.push_str(name);
    }
    for (name, _) in &routes.down {
        text.push('>');
        text.push_str(name);
    }
    protocol::hash(&text)
}

/// Moves the packets between a server and a client made with
/// [`NetServer::local_client`], both ways. Call it between the frames of the
/// two apps.
pub fn exchange(server: &mut App, client: &mut App) {
    let Some(mut server) = server.world_mut().get_resource_mut::<NetServer>() else {
        return;
    };
    let Some(mut client) = client.world_mut().get_resource_mut::<NetClient>() else {
        return;
    };
    let id = client.id();
    if client.renet().is_disconnected() {
        // nothing times out between the two, so the server is told here
        if server.renet().clients_id().contains(&id) {
            server.renet().disconnect(id);
        }
        return;
    }
    if server
        .renet()
        .process_local_client(id, client.renet())
        .is_err()
    {
        // the server threw it out
        client.renet().disconnect();
    }
}
