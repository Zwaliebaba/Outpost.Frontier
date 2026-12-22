//! The multiplayer client's updates of its own ship
//! (`ClientObjDb_UpdateRemotePhysics`, `client_objdb.cpp`): each ship
//! registered with a remote-physics block runs the dead reckoning the
//! others know it by, and where the ship has left it the server is told
//! (`IServer::SPObjUpdate`).

use game_sim::object::{ObjHandle, World};
use game_sim::protocol::common::UpdateObject;
use game_sim::protocol::{ToServer, quantise_orientation};
use neuron_core::math::matrix_to_quaternion;
use neuron_core::physics::RemotePhysicsSimulation;

use crate::objects::ClientObjects;

/// `FRemotePhysBlock`.
#[derive(Clone, Debug)]
struct Block {
    ship: ObjHandle,
    /// The seconds since the ship was registered.
    elapsed: f64,
    simulation: RemotePhysicsSimulation,
}

/// `G_RemotePhysBlocks`.
#[derive(Clone, Debug, Default)]
pub struct OwnUpdates {
    blocks: Vec<Block>,
}

impl OwnUpdates {
    /// `ClientObjDb_UpdateRemotePhysics(dt)`: the updates to send. A block
    /// is made in the first frame after its ship was registered (the
    /// reference makes it there, at rest), and goes with the ship. Nothing
    /// in single player.
    pub fn update(&mut self, objects: &ClientObjects, world: &World, dt: f32) -> Vec<ToServer> {
        if world.config().single_player {
            return Vec::new();
        }
        let ships: Vec<ObjHandle> = objects
            .iter()
            .filter(|(_, o)| o.remote_physics)
            .filter_map(|(_, o)| o.handle)
            .collect();
        self.blocks.retain(|b| ships.contains(&b.ship));
        for ship in ships {
            if !self.blocks.iter().any(|b| b.ship == ship) {
                self.blocks.push(Block {
                    ship,
                    elapsed: 0.0,
                    simulation: RemotePhysicsSimulation::default(),
                });
            }
        }
        let mut out = Vec::new();
        for block in &mut self.blocks {
            let Some(ship) = world.get(block.ship) else {
                continue;
            };
            block.elapsed += f64::from(dt);
            block.simulation.doit(f64::from(dt));
            let position = ship.engine.position;
            let orientation = matrix_to_quaternion(&ship.engine.orientation);
            if !block
                .simulation
                .check_for_sync(position, position, orientation)
            {
                continue;
            }
            let behavior = ship.equipped.as_ref().map_or(-1, |e| e.behavior_index);
            let q = orientation;
            #[allow(clippy::cast_possible_truncation)]
            let update_time = block.elapsed as f32;
            out.push(ToServer::Common(
                UpdateObject {
                    flags: behavior.to_le_bytes()[0],
                    object_id: ship.simple.id,
                    position: position.to_words(),
                    orientation: quantise_orientation([q.w, q.x, q.y, q.z]),
                    extra: 0,
                    update_time,
                }
                .into(),
            ));
            block
                .simulation
                .remote_update(position, orientation, block.elapsed);
        }
        out
    }
}
