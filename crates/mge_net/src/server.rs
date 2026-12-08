//! The side that decides: it holds the state and hands it out.

use std::net::SocketAddr;
#[cfg(feature = "udp")]
use std::net::UdpSocket;
#[cfg(feature = "udp")]
use std::time::SystemTime;

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_runtime::{MapByName, PrefabByName};
use renet::{RenetServer, ServerEvent};
#[cfg(feature = "udp")]
use renet_netcode::{NetcodeServerTransport, ServerAuthentication, ServerConfig};

#[cfg(feature = "udp")]
use crate::NetError;
use crate::client::NetClient;
use crate::ids::{Lost, NetId, NetSpawn};
use crate::messages::Routes;
use crate::protocol::{
    Down, LOOSE, LooseUp, PART, RELIABLE, STATE, State, Up, VERSION, connection, decode, encode,
};
use crate::replicate::Sent;
use crate::{Clock, NetConfig, NetTick, protocol_of};

/// A client that is connected, and what it has.
#[derive(Debug, Default)]
struct Peer {
    /// It said hello and got the state.
    ready: bool,
    /// The newest tick it has whole.
    acked: u32,
}

/// Makes this app the server. Insert it to start, remove it to stop.
#[derive(Resource)]
pub struct NetServer {
    renet: RenetServer,
    #[cfg(feature = "udp")]
    udp: Option<NetcodeServerTransport>,
    peers: HashMap<u64, Peer>,
    host: bool,
    next: u32,
}

/// A client joined and has the state. Written on the server.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientJoined(pub u64);

/// A client that had joined is gone. Written on the server.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct ClientLeft {
    pub client: u64,
    pub reason: String,
}

impl NetServer {
    /// A server nobody reaches from outside: for clients in the same process,
    /// see [`NetServer::local_client`], and for tests.
    pub fn local() -> Self {
        Self {
            renet: RenetServer::new(connection()),
            #[cfg(feature = "udp")]
            udp: None,
            peers: HashMap::default(),
            host: false,
            next: 0,
        }
    }

    /// A server on a udp port, `public` is the address clients reach it at.
    /// Connections are not encrypted and nobody is asked who they are.
    #[cfg(feature = "udp")]
    pub fn listen(
        bind: SocketAddr,
        public: SocketAddr,
        max_clients: usize,
    ) -> Result<Self, NetError> {
        let socket = UdpSocket::bind(bind)?;
        let config = ServerConfig {
            current_time: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default(),
            max_clients,
            protocol_id: VERSION,
            public_addresses: vec![public],
            authentication: ServerAuthentication::Unsecure,
        };
        let udp = NetcodeServerTransport::new(config, socket)?;
        Ok(Self {
            udp: Some(udp),
            ..Self::local()
        })
    }

    /// A server that plays along: the app is the client [`crate::HOST`] as well.
    pub fn with_host(mut self) -> Self {
        self.host = true;
        self
    }

    pub fn has_host(&self) -> bool {
        self.host
    }

    /// The address the server listens on, none for a local one.
    pub fn addr(&self) -> Option<SocketAddr> {
        #[cfg(feature = "udp")]
        return self
            .udp
            .as_ref()
            .and_then(|udp| udp.addresses().first().copied());
        #[cfg(not(feature = "udp"))]
        None
    }

    /// A client in the same process. Its packets move with [`crate::exchange`].
    pub fn local_client(&mut self, client: u64) -> NetClient {
        NetClient::local(client, self.renet.new_local_client(client))
    }

    /// The clients that joined.
    pub fn clients(&self) -> impl Iterator<Item = u64> + '_ {
        (self.peers.iter())
            .filter(|(_, peer)| peer.ready)
            .map(|(client, _)| *client)
    }

    pub fn kick(&mut self, client: u64) {
        self.renet.disconnect(client);
    }

    pub(crate) fn renet(&mut self) -> &mut RenetServer {
        &mut self.renet
    }

    /// Sends to the clients that joined and that the filter takes.
    pub(crate) fn send_where(&mut self, channel: u8, bytes: &[u8], takes: impl Fn(u64) -> bool) {
        for (client, peer) in &self.peers {
            if peer.ready && takes(*client) {
                self.renet.send_message(*client, channel, bytes.to_vec());
            }
        }
    }

    fn send_all(&mut self, message: &Down) {
        self.send_where(RELIABLE, &encode(message), |_| true);
    }
}

/// Reads what the clients sent.
pub(crate) fn receive(world: &mut World) {
    world.resource_scope(|world, mut server: Mut<NetServer>| {
        let server = &mut *server;
        let delta = world.resource::<Time<Real>>().delta();
        server.renet.update(delta);
        #[cfg(feature = "udp")]
        if let Some(udp) = &mut server.udp
            && let Err(error) = udp.update(delta, &mut server.renet)
        {
            warn!("the server could not read its socket: {error}");
        }
        // a socket drops its own, the clients in this process are dropped here
        for client in server.renet.disconnections_id() {
            server.renet.remove_connection(client);
        }
        while let Some(event) = server.renet.get_event() {
            match event {
                ServerEvent::ClientConnected { client_id } => {
                    server.peers.insert(client_id, Peer::default());
                }
                ServerEvent::ClientDisconnected { client_id, reason } => {
                    if server
                        .peers
                        .remove(&client_id)
                        .is_some_and(|peer| peer.ready)
                    {
                        world.write_message(ClientLeft {
                            client: client_id,
                            reason: reason.to_string(),
                        });
                    }
                }
            }
        }
        for client in server.renet.clients_id() {
            while let Some(bytes) = server.renet.receive_message(client, RELIABLE) {
                let ready = server.peers.get(&client).is_some_and(|peer| peer.ready);
                match decode::<Up>(&bytes) {
                    Some(Up::Hello { version, protocol }) if !ready => {
                        let same = version == VERSION && protocol == protocol_of(world);
                        match same {
                            true => join(world, server, client),
                            false => {
                                let reason =
                                    "the game of the client is another one than the server runs";
                                let refused = encode(&Down::Refused(reason.to_owned()));
                                server.renet.send_message(client, RELIABLE, refused);
                            }
                        }
                    }
                    Some(Up::Message { kind, bytes }) if ready => {
                        let routes = world.resource::<Routes>();
                        if let Some((_, read)) = routes.up.get(usize::from(kind)).copied() {
                            read(world, client, &bytes);
                        }
                    }
                    _ => {}
                }
            }
            while let Some(bytes) = server.renet.receive_message(client, LOOSE) {
                let Some(peer) = server.peers.get_mut(&client).filter(|peer| peer.ready) else {
                    continue;
                };
                match decode::<LooseUp>(&bytes) {
                    Some(LooseUp::Ack(tick)) => {
                        // nobody has what was not sent yet
                        let newest = world.resource::<Sent>().tick;
                        peer.acked = peer.acked.max(tick.min(newest));
                    }
                    Some(LooseUp::Message { kind, bytes }) => {
                        let routes = world.resource::<Routes>();
                        if let Some((_, read)) = routes.up.get(usize::from(kind)).copied() {
                            read(world, client, &bytes);
                        }
                    }
                    None => {}
                }
            }
        }
    });
}

/// Lets a client in: it learns the maps, what was spawned and the whole state.
fn join(world: &mut World, server: &mut NetServer, client: u64) {
    let mut maps = world.query::<&MapByName>();
    let maps: Vec<String> = maps.iter(world).map(|map| map.0.clone()).collect();
    let mut spawned = world.query::<(&NetId, &NetSpawn)>();
    let mut spawned: Vec<(u32, String)> = (spawned.iter(world))
        .filter_map(|(id, spawn)| match id {
            NetId::Spawned(id) => Some((*id, spawn.prefab.clone())),
            NetId::Placed { .. } => None,
        })
        .collect();
    spawned.sort();
    let sent = world.resource::<Sent>();
    let tick = sent.tick;
    let mut send = |message: Down| {
        server
            .renet
            .send_message(client, RELIABLE, encode(&message))
    };
    send(Down::Welcome {
        client,
        tick,
        step: world.resource::<NetConfig>().step(),
        maps,
    });
    for (id, prefab) in spawned {
        send(Down::Spawn { id, prefab });
    }
    for state in sent.since(0, usize::MAX) {
        send(Down::State(state));
    }
    server.peers.insert(
        client,
        Peer {
            ready: true,
            acked: tick,
        },
    );
    world.write_message(ClientJoined(client));
}

/// Counts the ticks of the server.
pub(crate) fn clock(
    time: Res<Time<Real>>,
    config: Res<NetConfig>,
    mut clock: ResMut<Clock>,
    mut sent: ResMut<Sent>,
    mut tick: ResMut<NetTick>,
) {
    clock.left -= time.delta_secs();
    clock.due = clock.left <= 0.0;
    if clock.due {
        // a long frame is one tick, not many
        clock.left = (clock.left + config.step()).max(0.0);
        sent.tick += 1;
        tick.0 = sent.tick;
    }
}

/// Names what the server spawned and tells the clients.
pub(crate) fn name_spawned(
    new: Query<(Entity, &NetSpawn, Has<PrefabByName>), Without<NetId>>,
    mut server: ResMut<NetServer>,
    mut commands: Commands,
) {
    for (entity, spawn, has_prefab) in &new {
        server.next += 1;
        let id = server.next;
        let mut entity = commands.entity(entity);
        entity.insert(NetId::Spawned(id));
        if !spawn.prefab.is_empty() && !has_prefab {
            entity.insert(PrefabByName(spawn.prefab.clone()));
        }
        server.send_all(&Down::Spawn {
            id,
            prefab: spawn.prefab.clone(),
        });
    }
}

/// Sends every client what changed since the tick it has.
pub(crate) fn send(mut server: ResMut<NetServer>, mut sent: ResMut<Sent>, mut lost: ResMut<Lost>) {
    let server = &mut *server;
    for id in lost.0.drain(..) {
        sent.values.retain(|(held, _), _| *held != id);
        sent.removed.retain(|(held, _)| *held != id);
        server.send_all(&Down::Despawn(id));
    }
    for (id, kind) in std::mem::take(&mut sent.removed) {
        server.send_all(&Down::Remove { id, kind });
    }
    // clients at the same tick get the same messages
    let mut made: HashMap<u32, Vec<Vec<u8>>> = HashMap::default();
    for (client, peer) in &server.peers {
        if !peer.ready || peer.acked >= sent.tick {
            continue;
        }
        let messages = made.entry(peer.acked).or_insert_with(|| {
            let states: Vec<State> = sent.since(peer.acked, PART);
            states.iter().map(encode).collect()
        });
        for message in messages.iter() {
            server.renet.send_message(*client, STATE, message.clone());
        }
    }
}

/// Puts what is to send on the wire.
pub(crate) fn flush(mut server: ResMut<NetServer>) {
    #[cfg(feature = "udp")]
    {
        let server = &mut *server;
        if let Some(udp) = &mut server.udp {
            udp.send_packets(&mut server.renet);
        }
    }
    #[cfg(not(feature = "udp"))]
    let _ = &mut server;
}
