//! Messages of the game between the server and its clients.

use bevy::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::client::NetClient;
use crate::protocol::{Down, LOOSE, LooseDown, LooseUp, RELIABLE, Up, decode, encode};
use crate::server::NetServer;
use crate::{HOST, NetSet};

/// How a message travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Arrives, and in the order it was sent.
    Reliable,
    /// May be lost and is never sent again: what the next one replaces anyway.
    Loose,
}

/// Who a message of the server goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    All,
    Only(u64),
    Except(u64),
}

impl Target {
    pub fn takes(&self, client: u64) -> bool {
        match self {
            Self::All => true,
            Self::Only(only) => *only == client,
            Self::Except(except) => *except != client,
        }
    }
}

/// Write this on a client to send `M` to the server.
#[derive(Message, Debug, Clone)]
pub struct ToServer<M: Send + Sync + 'static>(pub M);

/// Read this on the server: a client sent `M`.
#[derive(Message, Debug, Clone)]
pub struct FromClient<M: Send + Sync + 'static> {
    pub client: u64,
    pub message: M,
}

/// Write this on the server to send `M` to clients.
#[derive(Message, Debug, Clone)]
pub struct ToClients<M: Send + Sync + 'static> {
    pub to: Target,
    pub message: M,
}

impl<M: Send + Sync + 'static> ToClients<M> {
    pub fn all(message: M) -> Self {
        Self {
            to: Target::All,
            message,
        }
    }

    pub fn only(client: u64, message: M) -> Self {
        Self {
            to: Target::Only(client),
            message,
        }
    }
}

/// Read this on a client: the server sent `M`.
#[derive(Message, Debug, Clone)]
pub struct FromServer<M: Send + Sync + 'static>(pub M);

/// The messages of the game in the order they were registered in, by direction.
#[derive(Resource, Default)]
pub(crate) struct Routes {
    pub up: Vec<(&'static str, fn(&mut World, u64, &[u8]))>,
    pub down: Vec<(&'static str, fn(&mut World, &[u8]))>,
}

/// Registers the messages of the game. Register the same messages in the same
/// order on both sides.
pub trait NetMessageExt {
    /// A message clients send to the server: [`ToServer`] and [`FromClient`].
    /// On a listen server the host writes [`ToServer`] as well and it arrives
    /// from the client [`HOST`].
    fn client_message<M>(&mut self, delivery: Delivery) -> &mut Self
    where
        M: Serialize + DeserializeOwned + Send + Sync + 'static;

    /// A message the server sends to clients: [`ToClients`] and [`FromServer`].
    /// The host of a listen server reads [`FromServer`] like any client.
    fn server_message<M>(&mut self, delivery: Delivery) -> &mut Self
    where
        M: Serialize + DeserializeOwned + Send + Sync + 'static;
}

impl NetMessageExt for App {
    fn client_message<M>(&mut self, delivery: Delivery) -> &mut Self
    where
        M: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        let mut routes = self.world_mut().get_resource_or_init::<Routes>();
        let kind = routes.up.len() as u16;
        routes
            .up
            .push((std::any::type_name::<M>(), |world, client, bytes| {
                if let Some(message) = decode::<M>(bytes) {
                    world.write_message(FromClient { client, message });
                }
            }));
        self.add_message::<ToServer<M>>()
            .add_message::<FromClient<M>>()
            .add_systems(PostUpdate, up::<M>(kind, delivery).in_set(NetSet::Messages))
    }

    fn server_message<M>(&mut self, delivery: Delivery) -> &mut Self
    where
        M: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        let mut routes = self.world_mut().get_resource_or_init::<Routes>();
        let kind = routes.down.len() as u16;
        routes
            .down
            .push((std::any::type_name::<M>(), |world, bytes| {
                if let Some(message) = decode::<M>(bytes) {
                    world.write_message(FromServer(message));
                }
            }));
        self.add_message::<ToClients<M>>()
            .add_message::<FromServer<M>>()
            .add_systems(
                PostUpdate,
                down::<M>(kind, delivery).in_set(NetSet::Messages),
            )
    }
}

fn up<M>(
    kind: u16,
    delivery: Delivery,
) -> impl FnMut(
    ResMut<Messages<ToServer<M>>>,
    Option<ResMut<NetClient>>,
    Option<Res<NetServer>>,
    MessageWriter<FromClient<M>>,
)
where
    M: Serialize + Send + Sync + 'static,
{
    move |mut out, mut client, server, mut local| {
        for ToServer(message) in out.drain() {
            if let Some(client) = &mut client {
                let bytes = encode(&message);
                match delivery {
                    Delivery::Reliable => {
                        client.send(RELIABLE, encode(&Up::Message { kind, bytes }))
                    }
                    Delivery::Loose => {
                        client.send(LOOSE, encode(&LooseUp::Message { kind, bytes }))
                    }
                }
            } else if server.as_ref().is_some_and(|server| server.has_host()) {
                local.write(FromClient {
                    client: HOST,
                    message,
                });
            }
        }
    }
}

fn down<M>(
    kind: u16,
    delivery: Delivery,
) -> impl FnMut(ResMut<Messages<ToClients<M>>>, Option<ResMut<NetServer>>, MessageWriter<FromServer<M>>)
where
    M: Serialize + Send + Sync + 'static,
{
    move |mut out, mut server, mut local| {
        for ToClients { to, message } in out.drain() {
            let Some(server) = &mut server else {
                continue;
            };
            let bytes = encode(&message);
            let (channel, packed) = match delivery {
                Delivery::Reliable => (RELIABLE, encode(&Down::Message { kind, bytes })),
                Delivery::Loose => (LOOSE, encode(&LooseDown::Message { kind, bytes })),
            };
            server.send_where(channel, &packed, |client| to.takes(client));
            if server.has_host() && to.takes(HOST) {
                local.write(FromServer(message));
            }
        }
    }
}
