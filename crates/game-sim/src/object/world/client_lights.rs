//! The running lights a client keeps over the world's light equipment
//! (`FCliLightEquipFx`, `client_equip_fx.cpp`).
//!
//! The reference's wrapper listens to its item: `CEquip::Activate` calls its
//! `notify` inside the switch, and a light that goes on draws its blink from
//! the process's `rand()` there (`CliEquipLightInit`), wherever the switch
//! was made: in single player inside the server's call. So the world itself
//! draws for the objects whose wrappers a client made
//! ([`World::connect_client_lights`]) and keeps the switches for it
//! ([`World::take_light_switches`]). A dedicated server's world has none.

use neuron_core::math::Transform;

use super::World;
use crate::equip::{Equip, EquipKind, SubObjId};
use crate::object::ObjHandle;

/// What a light starts from: where it is attached
/// (`CExternalEquip::GetHardPointInfo`), and what `CliEquipLightInit` draws
/// for it from `rand()`, in order: the blink period's jitter, then the
/// phase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSeed {
    /// The light item's id.
    pub equip: SubObjId,
    /// The light's archetype.
    pub arch: u32,
    /// The instance its hardpoint was found on (`GetParentConnector`).
    pub instance: Option<u32>,
    /// The hardpoint's frame in that instance's space (`GetHardPointInfo`).
    pub local: Transform,
    /// The first draw.
    pub period_rand: i32,
    /// The second draw.
    pub phase_rand: i32,
}

impl LightSeed {
    /// `item`'s place, with nothing drawn yet; `None` when
    /// `GetHardPointInfo` fails (it is not connected).
    #[must_use]
    pub fn at_mount(item: &Equip) -> Option<Self> {
        let mount = item.mount.as_ref().filter(|m| m.connected)?;
        Some(Self {
            equip: item.id,
            arch: item.arch_id,
            instance: mount.instance.map(|i| i.index()),
            local: Transform::new(mount.orientation, mount.position),
            period_rand: 0,
            phase_rand: 0,
        })
    }
}

/// A light switched while a client has its object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSwitch {
    /// The object.
    pub object: ObjHandle,
    /// The light item.
    pub equip: SubObjId,
    /// `EquipActivating`: the new light; `None` for `EquipDeactivating`.
    pub lit: Option<LightSeed>,
}

impl World {
    /// The client made the light wrappers of `h`
    /// (`EquippedObjCreateEquipFx`): its lights' switches are the client's
    /// to hear from now on.
    pub fn connect_client_lights(&mut self, h: ObjHandle) {
        self.client_lights.insert(h);
    }

    /// The client's object over `h` went, and its wrappers with it.
    pub fn disconnect_client_lights(&mut self, h: ObjHandle) {
        self.client_lights.remove(&h);
    }

    /// `ClientObjDb_ClearExcept`: the wrappers of every object but `keep`'s
    /// go.
    pub fn keep_client_lights(&mut self, keep: Option<ObjHandle>) {
        self.client_lights.retain(|&h| Some(h) == keep);
    }

    /// The switches since the last call, oldest first.
    pub fn take_light_switches(&mut self) -> Vec<LightSwitch> {
        std::mem::take(&mut self.light_switches)
    }

    /// `FCliLightEquipFx::notify` for the item `id` of `h`, whose active
    /// flag just changed to `on`. A light that goes out leaves nothing that
    /// runs (`CliEffectListRemove` clears the wrapper), so one that goes on
    /// is always a new one (`Activate`): nothing drawn without its
    /// hardpoint, else two numbers.
    pub(crate) fn notify_client_light(&mut self, h: ObjHandle, id: SubObjId, on: bool) {
        if !self.client_lights.contains(&h) {
            return;
        }
        let Some(item) = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.by_id(id))
            .filter(|e| matches!(e.kind, EquipKind::Light(_)))
        else {
            return;
        };
        let lit = if on {
            let Some(mut seed) = LightSeed::at_mount(item) else {
                return;
            };
            seed.period_rand = self.rng.rand();
            seed.phase_rand = self.rng.rand();
            Some(seed)
        } else {
            None
        };
        self.light_switches.push(LightSwitch {
            object: h,
            equip: id,
            lit,
        });
    }
}
