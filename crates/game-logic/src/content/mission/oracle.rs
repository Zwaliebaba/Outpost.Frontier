//! The `+oracle` client's `destroy <label>` command on the server side
//! (oracle instrumentation, PT10, decision O73): Content.dll's export
//! `OracleDestroyMissionLabel` (`CppSource/Content/oracle_destroy_label.cpp`).
//!
//! An oracle run cannot fight Mission 1A's pirates, so its script destroys
//! them: every live object a story mission keeps under the label goes
//! through the server's normal destroy path, as `Act_Destroy <object>,
//! EXPLODE` destroys one (`pub::SpaceObj::Destroy(id, DESTROY_TYPE1)`,
//! killer 0), so the label's `Cnd_Destroyed` and what follows fire as in a
//! game.

use neuron_core::id::create_id;
use neuron_server::controller::ControllerId;

use crate::api;
use crate::content::Instance;
use crate::server::{ControllerKind, Cx};

/// `DESTROY_TYPE1`, `Act_Destroy`'s `EXPLODE`.
const EXPLODE: i32 = 1;

/// Whether Content.dll's oracle registry holds a mission of `kind`: the
/// instances `CreateInstance` made under a `Mission_` name.
const fn registered(kind: ControllerKind) -> bool {
    matches!(
        kind,
        ControllerKind::Mission01a | ControllerKind::Mission01b | ControllerKind::Mission(_)
    )
}

/// The story missions' controller ids, in id order (the registry's
/// `std::map` order).
fn missions(cx: &Cx<'_>) -> Vec<ControllerId> {
    cx.logic
        .content
        .instances
        .iter()
        .filter_map(|(&id, instance)| match instance {
            Instance::Mission(s) if registered(s.kind) => Some(id),
            _ => None,
        })
        .collect()
}

/// `OracleDestroyMissionLabel(label)`: for each story mission in
/// controller-id order, a copy of the objects under `CreateID(label)` (its
/// `FormationMembers`, which the destroy handlers change as they run), each
/// destroyed with `DESTROY_TYPE1`. The number of destroys that succeeded,
/// or -1 when no story mission is live.
pub fn destroy_label(cx: &mut Cx<'_>, label: &[u8]) -> i32 {
    let ids = missions(cx);
    if ids.is_empty() {
        return -1;
    }
    let key = create_id(label);
    let mut count = 0_i32;
    for id in ids {
        // A destroy may end a mission: the ones gone since are skipped.
        let members = match cx.logic.content.instances.get(&id) {
            Some(Instance::Mission(s)) => s
                .object
                .formation_members
                .get(&key)
                .cloned()
                .unwrap_or_default(),
            _ => continue,
        };
        for object in members {
            if api::space_obj::destroy(cx, object, EXPLODE).is_ok() {
                count += 1;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use game_sim::data::config::GameData;
    use game_sim::object::World;
    use game_sim::object::world::WorldConfig;

    use super::*;
    use crate::server::{Logic, RecordingSink};

    #[test]
    fn only_the_story_missions_are_registered() {
        assert!(registered(ControllerKind::Mission01a));
        assert!(registered(ControllerKind::Mission01b));
        assert!(registered(ControllerKind::Mission(13)));
        assert!(!registered(ControllerKind::GenericMission));
        assert!(!registered(ControllerKind::DestroyMission));
    }

    #[test]
    fn without_a_story_mission_the_answer_is_minus_one() {
        let mut world = World::new(Arc::new(GameData::new()), WorldConfig::default());
        let mut logic = Logic::new(Box::new(RecordingSink::default()), 1, true);
        let mut cx = Cx {
            world: &mut world,
            logic: &mut logic,
        };
        assert_eq!(destroy_label(&mut cx, b"pirates"), -1);
    }
}
