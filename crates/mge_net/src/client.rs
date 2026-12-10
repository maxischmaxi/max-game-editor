//! The side that shows what the server decides.

use std::collections::VecDeque;
#[cfg(feature = "udp")]
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;
#[cfg(feature = "udp")]
use std::time::SystemTime;

use bevy::prelude::*;
use mge_runtime::{MapByName, PrefabByName};
use renet::{Bytes, RenetClient};
#[cfg(feature = "udp")]
use renet_netcode::{ClientAuthentication, NetcodeClientTransport};

use crate::ids::{NetEntities, NetId, NetSpawn};
use crate::messages::Routes;
use crate::protocol::{
    Down, LOOSE, LooseDown, LooseUp, RELIABLE, STATE, State, Up, VERSION, decode, encode,
};
use crate::replicate::{Held, Kinds, take};
use crate::{NetConfig, NetTick, protocol_of};
#[cfg(feature = "udp")]
use crate::{NetError, protocol::connection};

/// Makes this app a client. Insert it to connect, remove it to leave.
#[derive(Resource)]
pub struct NetClient {
    renet: RenetClient,
    #[cfg(feature = "udp")]
    udp: Option<NetcodeClientTransport>,
    id: u64,
    greeted: bool,
    lag: Lag,
}

/// A slow line played on a fast one: everything waits half the ping on its
/// way out and half on its way in.
#[derive(Default)]
struct Lag {
    half: Duration,
    now: Duration,
    out: VecDeque<(Duration, u8, Vec<u8>)>,
    back: VecDeque<(Duration, u8, Bytes)>,
}

/// How far the client is with the server.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub enum NetStatus {
    /// There is no [`NetClient`].
    #[default]
    Idle,
    Connecting,
    /// The server let the client in, the state arrives.
    Connected {
        client: u64,
    },
    /// The server runs another game or another version of it.
    Refused(String),
    Disconnected(String),
}

impl NetStatus {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }
}

impl NetClient {
    /// Connects to a server on a udp port.
    #[cfg(feature = "udp")]
    pub fn connect(server: SocketAddr) -> Result<Self, NetError> {
        let any: SocketAddr = match server {
            SocketAddr::V4(_) => ([0, 0, 0, 0], 0).into(),
            SocketAddr::V6(_) => ([0u16; 8], 0).into(),
        };
        let socket = UdpSocket::bind(any)?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        // nobody hands out ids, so the client picks one that is its own by chance
        let id = (now.as_nanos() as u64) ^ (u64::from(std::process::id()) << 40) | 1;
        let authentication = ClientAuthentication::Unsecure {
            protocol_id: VERSION,
            client_id: id,
            server_addr: server,
            user_data: None,
        };
        let udp = NetcodeClientTransport::new(now, authentication, socket)
            .map_err(|error| NetError::Transport(error.to_string()))?;
        Ok(Self {
            renet: RenetClient::new(connection()),
            udp: Some(udp),
            id,
            greeted: false,
            lag: Lag::default(),
        })
    }

    pub(crate) fn local(id: u64, renet: RenetClient) -> Self {
        Self {
            renet,
            #[cfg(feature = "udp")]
            udp: None,
            id,
            greeted: false,
            lag: Lag::default(),
        }
    }

    /// Makes the line as slow as one with this ping, to see what a game does
    /// on it. Zero is the line as it is.
    pub fn simulate_ping(&mut self, ping: Duration) {
        self.lag.half = ping / 2;
    }

    /// The number the server knows this client by.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Seconds a packet takes to the server and back.
    pub fn rtt(&self) -> f64 {
        self.renet.rtt()
    }

    pub fn disconnect(&mut self) {
        self.renet.disconnect();
        #[cfg(feature = "udp")]
        if let Some(udp) = &mut self.udp {
            udp.disconnect();
        }
    }

    pub(crate) fn renet(&mut self) -> &mut RenetClient {
        &mut self.renet
    }

    pub(crate) fn send(&mut self, channel: u8, bytes: Vec<u8>) {
        if self.lag.half.is_zero() && self.lag.out.is_empty() {
            self.renet.send_message(channel, bytes);
            return;
        }
        let due = self.lag.now + self.lag.half;
        self.lag.out.push_back((due, channel, bytes));
    }

    /// Lets time pass on the slow line.
    fn wait(&mut self, delta: Duration) {
        let lag = &mut self.lag;
        lag.now += delta;
        while lag.out.front().is_some_and(|(due, ..)| *due <= lag.now) {
            let (_, channel, bytes) = lag.out.pop_front().unwrap();
            self.renet.send_message(channel, bytes);
        }
        if lag.half.is_zero() && lag.back.is_empty() {
            return;
        }
        let due = lag.now + lag.half;
        for channel in [RELIABLE, STATE, LOOSE] {
            while let Some(bytes) = self.renet.receive_message(channel) {
                lag.back.push_back((due, channel, bytes));
            }
        }
    }

    /// The next message of a channel that got here.
    fn heard(&mut self, channel: u8) -> Option<Bytes> {
        let lag = &mut self.lag;
        if lag.half.is_zero() && lag.back.is_empty() {
            return self.renet.receive_message(channel);
        }
        let now = lag.now;
        let next = (lag.back.iter()).position(|(due, of, _)| *of == channel && *due <= now)?;
        lag.back.remove(next).map(|(.., bytes)| bytes)
    }
}

/// Reads what the server sent.
pub(crate) fn receive(world: &mut World) {
    world.resource_scope(|world, mut client: Mut<NetClient>| {
        let client = &mut *client;
        let delta = world.resource::<Time<Real>>().delta();
        client.renet.update(delta);
        #[cfg(feature = "udp")]
        if let Some(udp) = &mut client.udp
            && let Err(error) = udp.update(delta, &mut client.renet)
        {
            set(world, NetStatus::Disconnected(error.to_string()));
            return;
        }
        if client.renet.is_disconnected() {
            let refused = matches!(world.resource::<NetStatus>(), NetStatus::Refused(_));
            if !refused {
                let reason = client.renet.disconnect_reason();
                let reason = reason.map(|reason| reason.to_string()).unwrap_or_default();
                set(world, NetStatus::Disconnected(reason));
            }
            return;
        }
        if !client.renet.is_connected() {
            set(world, NetStatus::Connecting);
            return;
        }
        client.wait(delta);
        if !client.greeted {
            client.greeted = true;
            let hello = Up::Hello {
                version: VERSION,
                protocol: protocol_of(world),
            };
            client.renet.send_message(RELIABLE, encode(&hello));
            set(world, NetStatus::Connecting);
        }
        while let Some(bytes) = client.heard(RELIABLE) {
            match decode::<Down>(&bytes) {
                Some(Down::Welcome {
                    client: id,
                    tick,
                    step: _,
                    maps,
                }) => {
                    client.id = id;
                    world.resource_mut::<NetTick>().0 = tick;
                    set(world, NetStatus::Connected { client: id });
                    if world.resource::<NetConfig>().follow_maps {
                        open(world, maps);
                    }
                }
                Some(Down::Refused(reason)) => {
                    set(world, NetStatus::Refused(reason));
                    client.renet.disconnect();
                }
                Some(Down::Spawn { id, prefab }) => spawn(world, id, prefab),
                Some(Down::Despawn(id)) => despawn(world, id),
                Some(Down::Remove { id, kind }) => {
                    world.resource_mut::<Held>().ticks.remove(&(id, kind));
                    let entity = world.resource::<NetEntities>().get(id);
                    let kinds = world.resource::<Kinds>();
                    let remove = kinds.0.get(usize::from(kind)).map(|kind| kind.remove);
                    if let (Some(entity), Some(remove)) = (entity, remove) {
                        remove(world, entity);
                    }
                }
                Some(Down::State(state)) => take(world, state),
                Some(Down::Message { kind, bytes }) => message(world, kind, &bytes),
                None => {}
            }
        }
        let mut heard = false;
        while let Some(bytes) = client.heard(STATE) {
            let Some(state) = decode::<State>(&bytes) else {
                continue;
            };
            heard = true;
            note(&mut world.resource_mut::<Held>(), &state);
            let mut tick = world.resource_mut::<NetTick>();
            tick.0 = tick.0.max(state.tick);
            take(world, state);
        }
        if heard {
            // lost acks only make the server send more than it had to
            let whole = world.resource::<Held>().whole;
            client.send(LOOSE, encode(&LooseUp::Ack(whole)));
        }
        while let Some(bytes) = client.heard(LOOSE) {
            if let Some(LooseDown::Message { kind, bytes }) = decode(&bytes) {
                message(world, kind, &bytes);
            }
        }
    });
}

fn set(world: &mut World, status: NetStatus) {
    let mut held = world.resource_mut::<NetStatus>();
    if *held != status {
        *held = status;
    }
}

/// Notes which parts of the newest tick are there.
fn note(held: &mut Held, state: &State) {
    if state.tick < held.newest || state.parts == 0 {
        return;
    }
    if state.tick > held.newest || held.parts.len() != usize::from(state.parts) {
        held.newest = state.tick;
        held.parts = vec![false; usize::from(state.parts)];
    }
    if let Some(part) = held.parts.get_mut(usize::from(state.part)) {
        *part = true;
    }
    if held.parts.iter().all(|part| *part) {
        held.whole = held.whole.max(state.tick);
    }
}

/// Opens the maps of the server that are not open here.
fn open(world: &mut World, maps: Vec<String>) {
    let mut open = world.query::<&MapByName>();
    let open: Vec<String> = open.iter(world).map(|map| map.0.clone()).collect();
    for map in maps {
        if !open.contains(&map) {
            world.spawn(MapByName(map));
        }
    }
}

fn spawn(world: &mut World, id: u32, prefab: String) {
    let id = NetId::Spawned(id);
    if world.resource::<NetEntities>().get(id).is_some() {
        return;
    }
    let mut entity = world.spawn((id, NetSpawn::new(prefab.clone())));
    if !prefab.is_empty() {
        entity.insert(PrefabByName(prefab));
    }
}

fn despawn(world: &mut World, id: NetId) {
    let mut held = world.resource_mut::<Held>();
    held.ticks.retain(|(of, _), _| *of != id);
    held.waiting.remove(&id);
    match world.resource::<NetEntities>().get(id) {
        Some(entity) => {
            world.try_despawn(entity).ok();
        }
        // it is placed by a map that is not there yet
        None if matches!(id, NetId::Placed { .. }) => {
            world.resource_mut::<Held>().gone.insert(id);
        }
        None => {}
    }
}

fn message(world: &mut World, kind: u16, bytes: &[u8]) {
    let routes = world.resource::<Routes>();
    if let Some((_, read)) = routes.down.get(usize::from(kind)).copied() {
        read(world, bytes);
    }
}

/// Puts what is to send on the wire.
pub(crate) fn flush(mut client: ResMut<NetClient>, mut status: ResMut<NetStatus>) {
    #[cfg(feature = "udp")]
    {
        let client = &mut *client;
        // before the server answered there is nobody to send to
        if client.renet.is_connected()
            && let Some(udp) = &mut client.udp
            && let Err(error) = udp.send_packets(&mut client.renet)
            && !matches!(*status, NetStatus::Disconnected(_) | NetStatus::Refused(_))
        {
            *status = NetStatus::Disconnected(error.to_string());
        }
    }
    #[cfg(not(feature = "udp"))]
    let _ = (&mut client, &mut status);
}

/// Without a client there is nothing to be connected to.
pub(crate) fn idle(mut status: ResMut<NetStatus>) {
    if *status != NetStatus::Idle {
        *status = NetStatus::Idle;
    }
}
