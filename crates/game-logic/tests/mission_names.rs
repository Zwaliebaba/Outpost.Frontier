//! Every name the fourteen story missions use, looked up in the data of
//! `outdir/`: a trigger that spawns, plays or waits for something that does
//! not exist does nothing, and nobody is told.
//!
//! The files are read here line by line, not by `game_logic`'s parsers:
//! [`LINES`] says which value of which line is a name of what. Names are
//! compared as the reference compares them: ids without case, and the
//! records of a spawn, `[MsnSolar]` and `[MsnLoot]` with it (`strcmp`).
//! The cut scenes' files (`Act_AddRTC`) are followed to the scenes they
//! name.
//!
//! What the original's data itself has wrong is listed in [`KNOWN`]; every
//! entry was looked up in the file and does the same in the reference.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use game_logic::content::mission::CHAPTERS;
use game_logic::server::Cx;
use game_sim::data::costume::nickname_id as costume_id;
use neuron_core::id::create_id;

#[path = "support/graph.rs"]
mod graph;
#[path = "support/story.rs"]
mod story;

/// What a value names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Trigger,
    Objective,
    List,
    Meta,
    Dialog,
    /// A ship of the mission, or `Player`.
    Ship,
    /// A ship, solar or loot of the mission, `Player`, or an object of a
    /// system.
    Object,
    Label,
    /// A label, or what [`Kind::Object`] is.
    Marked,
    SpawnShip,
    SpawnSolar,
    SpawnLoot,
    Encounter,
    Npc,
    NpcShip,
    Base,
    /// A room; the base is the next value.
    Room,
    System,
    /// An object of a system's file.
    Universe,
    Archetype,
    Equipment,
    ShipArch,
    Loadout,
    Faction,
    Formation,
    Fuse,
    Sound,
    Voice,
    /// A voice line of any voice.
    Line,
    Head,
    Body,
    File,
    /// A text id; 0 and 1 are none.
    Text,
    Maneuver,
    Pilot,
}
use Kind::*;

/// `(section, key, the values that are names)`; a section `*` is any, and
/// the slot 99 is every value from the pair before it on.
const REST: usize = 99;
type Slots = &'static [(usize, Kind)];
#[rustfmt::skip]
const LINES: &[(&str, &str, Slots)] = &[
    ("mission", "mission_title", &[(0, Text)]),
    ("mission", "mission_offer", &[(0, Text)]),
    ("mission", "npc_ship_file", &[(0, File)]),
    ("npc", "npc_ship_arch", &[(0, NpcShip)]),
    ("npc", "affiliation", &[(0, Faction)]),
    ("npc", "voice", &[(0, Voice)]),
    ("npc", "individual_name", &[(0, Text)]),
    ("npc", "space_costume", &[(0, Head), (1, Body)]),
    ("msnship", "npc", &[(0, Npc)]),
    ("msnship", "init_objectives", &[(0, List)]),
    ("msnship", "init_metabehavior", &[(0, Meta)]),
    ("msnship", "cargo", &[(0, Equipment)]),
    ("msnship", "system", &[(0, System)]),
    ("msnship", "arrival_obj", &[(0, Object)]),
    ("msnship", "rel_pos", &[(1, Object)]),
    ("msnformation", "system", &[(0, System)]),
    ("msnformation", "formation", &[(0, Formation)]),
    ("msnformation", "ship", &[(0, SpawnShip)]),
    ("msnformation", "arrival_obj", &[(0, Object)]),
    ("msnformation", "rel_pos", &[(1, Object)]),
    ("msnsolar", "faction", &[(0, Faction)]),
    ("msnsolar", "string_id", &[(0, Text)]),
    ("msnsolar", "pilot", &[(0, Pilot)]),
    ("msnsolar", "archetype", &[(0, Archetype)]),
    ("msnsolar", "loadout", &[(0, Loadout)]),
    ("msnsolar", "system", &[(0, System)]),
    ("msnsolar", "base", &[(0, Base)]),
    ("msnsolar", "voice", &[(0, Voice)]),
    ("msnsolar", "costume", &[(0, Head), (1, Body)]),
    ("msnloot", "archetype", &[(0, Equipment)]),
    ("msnloot", "string_id", &[(0, Text)]),
    ("msnloot", "rel_pos_obj", &[(0, Object)]),
    ("msnrandenc", "system", &[(0, System)]),
    ("msnrandenc", "attacker_rep_name", &[(0, Faction)]),
    ("msnrandenc", "formation", &[(0, Formation)]),
    ("dialog", "system", &[(0, System)]),
    ("dialog", "line", &[(0, Object), (1, Object), (2, Line)]),
    ("trigger", "system", &[(0, System)]),
    ("trigger", "act_acttrig", &[(0, Trigger)]),
    ("trigger", "act_deacttrig", &[(0, Trigger)]),
    ("trigger", "act_save", &[(0, Trigger)]),
    ("trigger", "act_addambient", &[(0, File), (1, Room), (2, Base)]),
    ("trigger", "act_addrtc", &[(0, File)]),
    ("trigger", "act_removeambient", &[(0, File)]),
    ("trigger", "act_removertc", &[(0, File)]),
    ("trigger", "act_adjhealth", &[(0, Label)]),
    ("trigger", "act_callscenescript", &[(0, File)]),
    ("trigger", "act_cloak", &[(0, Label)]),
    ("trigger", "act_destroy", &[(0, Object)]),
    ("trigger", "act_disableenc", &[(0, Encounter)]),
    ("trigger", "act_enableenc", &[(0, Encounter)]),
    ("trigger", "act_disablefriendlyfire", &[(0, Object), (REST, Object)]),
    ("trigger", "act_disabletradelane", &[(0, Universe)]),
    ("trigger", "act_dockrequest", &[(0, Universe)]),
    ("trigger", "act_enablemaneuver", &[(0, Maneuver)]),
    ("trigger", "act_ethercomm", &[(0, Voice), (1, Text), (2, Object), (3, Line), (5, Head), (6, Body)]),
    ("trigger", "act_forceland", &[(0, Base)]),
    ("trigger", "act_givemb", &[(0, Ship), (1, Meta)]),
    ("trigger", "act_giveobjlist", &[(0, Ship), (1, List)]),
    ("trigger", "act_invulnerable", &[(0, Marked)]),
    ("trigger", "act_jumper", &[(0, Label)]),
    ("trigger", "act_lightfuse", &[(0, Object), (1, Fuse)]),
    ("trigger", "act_lockdock", &[(0, Object), (1, Universe)]),
    ("trigger", "act_markobj", &[(0, Marked)]),
    ("trigger", "act_nagdistleaving", &[(1, Object)]),
    ("trigger", "act_nagdisttowards", &[(2, Object)]),
    ("trigger", "act_naggreet", &[(1, Object)]),
    ("trigger", "act_nnids", &[(0, Text)]),
    ("trigger", "act_nnpath", &[(0, Text), (1, Text)]),
    ("trigger", "act_playercandock", &[(1, Universe), (REST, Universe)]),
    ("trigger", "act_playercantradelane", &[(1, Universe), (REST, Universe)]),
    ("trigger", "act_playerform", &[(0, Formation), (1, Ship)]),
    ("trigger", "act_playmusic", &[(0, Sound), (1, Sound), (2, Sound), (3, Sound)]),
    ("trigger", "act_playsoundeffect", &[(0, Sound)]),
    ("trigger", "act_popupdialog", &[(0, Text), (1, Text)]),
    ("trigger", "act_relocateship", &[(0, Ship)]),
    ("trigger", "act_relocateform", &[(0, Ship)]),
    ("trigger", "act_removecargo", &[(0, SpawnLoot)]),
    ("trigger", "act_sendcomm", &[(0, Object), (1, Object), (2, Line), (4, Voice), (5, Text), (6, Head), (7, Body)]),
    ("trigger", "act_setlifetime", &[(0, Marked)]),
    ("trigger", "act_setnnhidden", &[(0, Objective)]),
    ("trigger", "act_setnnobj", &[(0, Objective)]),
    ("trigger", "act_setnnstate", &[(0, Objective)]),
    ("trigger", "act_setoffer", &[(0, Text)]),
    ("trigger", "act_settitle", &[(0, Text)]),
    ("trigger", "act_setorient", &[(0, Object)]),
    ("trigger", "act_setpriority", &[(0, Label)]),
    ("trigger", "act_setrep", &[(0, Object), (1, Faction)]),
    ("trigger", "act_setshipandloadout", &[(0, ShipArch), (1, Loadout)]),
    ("trigger", "act_setvibe", &[(0, Object), (1, Object)]),
    ("trigger", "act_setvibelbl", &[(0, Label), (1, Label)]),
    ("trigger", "act_setvibelbltoship", &[(0, Label), (1, Object)]),
    ("trigger", "act_setvibeshiptolbl", &[(0, Object), (1, Label)]),
    ("trigger", "act_setvibeofferbasehack", &[(0, Universe)]),
    ("trigger", "act_spawnformation", &[(0, SpawnShip)]),
    ("trigger", "act_spawnship", &[(0, SpawnShip), (1, List)]),
    ("trigger", "act_spawnshiprel", &[(0, SpawnShip), (1, List), (2, Object)]),
    ("trigger", "act_spawnsolar", &[(0, SpawnSolar)]),
    ("trigger", "act_spawnloot", &[(0, SpawnLoot)]),
    ("trigger", "act_startdialog", &[(0, Dialog)]),
    ("trigger", "cnd_baseenter", &[(0, Base)]),
    ("trigger", "cnd_baseexit", &[(0, Base)]),
    ("trigger", "cnd_cargoscanned", &[(0, Ship), (1, Ship)]),
    ("trigger", "cnd_charselect", &[(1, Room), (2, Base)]),
    ("trigger", "cnd_commcomplete", &[(0, Line), (1, Ship)]),
    ("trigger", "cnd_destroyed", &[(0, Label), (3, Ship)]),
    ("trigger", "cnd_distcircle", &[(0, Ship), (1, Universe)]),
    ("trigger", "cnd_distship", &[(1, Object), (2, Object)]),
    ("trigger", "cnd_distvec", &[(1, Object)]),
    ("trigger", "cnd_distveclbl", &[(2, Label)]),
    ("trigger", "cnd_enclaunched", &[(0, Encounter)]),
    ("trigger", "cnd_healthdec", &[(0, Object), (2, Object)]),
    ("trigger", "cnd_intradelane", &[(1, Ship)]),
    ("trigger", "cnd_inzone", &[(1, Ship)]),
    ("trigger", "cnd_jumpincomplete", &[(0, System)]),
    ("trigger", "cnd_launchcomplete", &[(0, Ship), (1, Universe)]),
    ("trigger", "cnd_locenter", &[(0, Room), (1, Base)]),
    ("trigger", "cnd_locexit", &[(0, Room), (1, Base)]),
    ("trigger", "cnd_lootacquired", &[(0, Label), (1, Ship)]),
    ("trigger", "cnd_npcsystementer", &[(0, System), (1, Ship), (REST, Ship)]),
    ("trigger", "cnd_playermaneuver", &[(0, Maneuver), (1, Object)]),
    ("trigger", "cnd_projhit", &[(0, Object), (2, Object)]),
    ("trigger", "cnd_projhitshiptolbl", &[(0, Label), (2, Object)]),
    ("trigger", "cnd_rtcdone", &[(0, File)]),
    ("trigger", "cnd_spaceenter", &[(0, System)]),
    ("trigger", "cnd_spaceexit", &[(0, System)]),
    ("trigger", "cnd_systementer", &[(0, System), (1, System)]),
    ("trigger", "cnd_systemexit", &[(0, System), (1, System)]),
    ("trigger", "cnd_tetherbroke", &[(0, Object), (1, Object)]),
    ("trigger", "cnd_tlentered", &[(0, Ship), (1, Universe), (2, Universe)]),
    ("trigger", "cnd_tlexited", &[(0, Ship), (1, Universe), (2, Universe)]),
    ("trigger", "cnd_watchtrigger", &[(0, Trigger)]),
    ("trigger", "cnd_watchvibe", &[(0, Object), (1, Object)]),
    ("objlist", "system", &[(0, System)]),
    ("objlist", "gotoship", &[(1, Object)]),
    ("objlist", "follow", &[(0, Object)]),
    ("objlist", "makenewformation", &[(0, Formation), (1, Ship), (REST, Ship)]),
    ("objlist", "followplayer", &[(0, Formation), (1, Ship), (REST, Ship)]),
    ("objlist", "dock", &[(0, Object)]),
    ("metabehavior", "system", &[(0, System)]),
];

/// Values that name nothing on purpose.
const NONE: [&str; 11] = [
    "",
    "none",
    "any",
    "all",
    "everyone",
    "anyone",
    "no_ol",
    "no_params",
    "no_head",
    "inverse",
    "position",
];

type Sections = Vec<(String, Vec<(String, Vec<String>)>)>;

fn sections(text: &str) -> Sections {
    let mut out: Sections = Vec::new();
    for raw in text.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if let Some(head) = line.strip_prefix('[') {
            out.push((head.trim_end_matches(']').to_ascii_lowercase(), Vec::new()));
        } else if let (Some((key, value)), Some(last)) = (line.split_once('='), out.last_mut()) {
            last.1.push((
                key.trim().to_ascii_lowercase(),
                value.split(',').map(|v| v.trim().to_owned()).collect(),
            ));
        }
    }
    out
}

/// The data's files on this host, by their [`key`].
fn files(root: &Path, dir: &Path, out: &mut BTreeMap<String, std::path::PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(root, &path, out);
        } else if let Ok(rest) = path.strip_prefix(root) {
            out.insert(key(&rest.to_string_lossy()), path);
        }
    }
}

/// A path of the data in lower case and with `/`, whatever the host separates
/// with.
fn key(path: &str) -> String {
    let parts: Vec<_> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    parts.join("/").to_ascii_lowercase()
}

#[test]
fn a_file_has_one_key_on_every_host() {
    assert_eq!(key(r"MISSIONS\M01A\m01a.ini"), "missions/m01a/m01a.ini");
    assert_eq!(key("missions/M01A/M01A.ini"), "missions/m01a/m01a.ini");
}

/// The data every mission shares.
struct World {
    files: BTreeMap<String, std::path::PathBuf>,
    texts: BTreeSet<u32>,
    sounds: BTreeSet<String>,
    /// Each voice's lines, all lower case.
    voices: BTreeMap<String, BTreeSet<String>>,
    fuses: BTreeSet<String>,
    pilots: BTreeSet<String>,
    objects: BTreeSet<u32>,
}

impl World {
    fn text(&self, path: &str) -> Option<String> {
        let bytes = fs::read(self.files.get(&key(path))?).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn new(cx: &mut Cx<'_>) -> Self {
        let data = story::outdir().join("data");
        let mut w = World {
            files: BTreeMap::new(),
            texts: BTreeSet::new(),
            sounds: BTreeSet::new(),
            voices: BTreeMap::new(),
            fuses: BTreeSet::new(),
            pilots: BTreeSet::new(),
            objects: BTreeSet::new(),
        };
        files(&data, &data, &mut w.files);
        let systems: Vec<u32> = cx.world.data().universe.systems.keys().copied().collect();
        for system in systems {
            for spawn in cx.world.system_solar_spawns(system) {
                w.objects.insert(spawn.nickname);
            }
        }
        for path in w.files.keys().cloned().collect::<Vec<_>>() {
            if let Some(name) = path.strip_prefix("text/")
                && name.ends_with(".toml")
            {
                let text = w.text(&path).unwrap_or_default();
                let module = text
                    .split("text module ")
                    .nth(1)
                    .and_then(|t| t.split([',', ' ']).next())
                    .and_then(|n| n.parse::<u32>().ok());
                let Some(module) = module else { continue };
                for line in text.lines() {
                    if let Some(id) = line
                        .split_once(" = ")
                        .and_then(|(id, _)| id.parse::<u32>().ok())
                    {
                        w.texts.insert(module << 16 | id);
                    }
                }
            } else if path.starts_with("audio/") && path.ends_with(".ini") {
                let mut voice = String::new();
                for (section, lines) in sections(&w.text(&path).unwrap_or_default()) {
                    for (key, values) in lines {
                        let value = values[0].to_ascii_lowercase();
                        match (section.as_str(), key.as_str()) {
                            ("voice", "nickname" | "extend") => {
                                w.voices.entry(value.clone()).or_default();
                                voice = value;
                            }
                            ("sound", "msg") => {
                                w.voices.entry(voice.clone()).or_default().insert(value);
                            }
                            ("sound", "nickname") => {
                                w.sounds.insert(value);
                            }
                            _ => {}
                        }
                    }
                }
            } else if path.starts_with("fx/fuse") && path.ends_with(".ini") {
                for (section, lines) in sections(&w.text(&path).unwrap_or_default()) {
                    if section == "fuse" {
                        for (_, values) in lines.iter().filter(|(k, _)| k == "name") {
                            w.fuses.insert(values[0].to_ascii_lowercase());
                        }
                    }
                }
            } else if path.starts_with("missions/pilots_") {
                for (section, lines) in sections(&w.text(&path).unwrap_or_default()) {
                    if section == "pilot" {
                        for (_, values) in lines.iter().filter(|(k, _)| k == "nickname") {
                            w.pilots.insert(values[0].to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        w
    }
}

/// A mission's own names; those of spawn records as written, the others
/// lower case.
#[derive(Default)]
struct Names {
    triggers: BTreeSet<String>,
    objectives: BTreeSet<String>,
    lists: BTreeSet<String>,
    metas: BTreeSet<String>,
    dialogs: BTreeSet<String>,
    encounters: BTreeSet<String>,
    npcs: BTreeSet<String>,
    npc_ships: BTreeSet<String>,
    groups: BTreeSet<String>,
    ships: BTreeSet<String>,
    solars: BTreeSet<String>,
    loot: BTreeSet<String>,
    labels: BTreeSet<String>,
}

impl Names {
    fn new(w: &World, file: &Sections) -> Self {
        let mut n = Names::default();
        for (section, lines) in file {
            for (key, values) in lines {
                let (value, low) = (values[0].clone(), values[0].to_ascii_lowercase());
                match (section.as_str(), key.as_str()) {
                    ("mission", "npc_ship_file") => {
                        for (s, l) in sections(&w.text(&value).unwrap_or_default()) {
                            if s == "npcshiparch" {
                                for (_, v) in l.iter().filter(|(k, _)| k == "nickname") {
                                    n.npc_ships.insert(v[0].to_ascii_lowercase());
                                }
                            }
                        }
                    }
                    ("trigger", "nickname") => drop(n.triggers.insert(low)),
                    ("nnobjective", "nickname") => drop(n.objectives.insert(low)),
                    ("objlist", "nickname") => drop(n.lists.insert(low)),
                    ("metabehavior", "nickname") => drop(n.metas.insert(low)),
                    ("dialog", "nickname") => drop(n.dialogs.insert(low)),
                    ("msnrandenc", "nickname") => drop(n.encounters.insert(low)),
                    ("npc", "nickname") => drop(n.npcs.insert(low)),
                    ("msnship", "nickname") => {
                        n.groups.insert(value);
                        n.ships.insert(low.clone());
                        n.labels.insert(low);
                    }
                    ("msnformation", "nickname") => {
                        n.groups.insert(value);
                        n.ships.insert(low);
                    }
                    ("msnsolar", "nickname") => {
                        n.solars.insert(value);
                        n.labels.insert(low);
                    }
                    ("msnloot", "nickname") => {
                        n.loot.insert(value);
                        n.labels.insert(low);
                    }
                    (_, "label") => drop(n.labels.insert(low)),
                    // The name the spawned ship takes.
                    ("trigger", "act_spawnshiprel") if values.len() > 8 => {
                        n.ships.insert(values[8].to_ascii_lowercase());
                    }
                    _ => {}
                }
            }
        }
        n
    }
}

/// Whether `value` names something, `values` its line from it on.
fn resolves(cx: &Cx<'_>, w: &World, n: &Names, kind: Kind, values: &[String]) -> bool {
    let value = values[0].as_str();
    let low = value.to_ascii_lowercase();
    let id = create_id(value.as_bytes());
    let data = cx.world.data();
    let ship = || low == "player" || n.ships.contains(&low);
    let part = |types: &[usize]| {
        let part = costume_id(value.as_bytes());
        types
            .iter()
            .any(|&t| data.costumes.find_bodypart(t, part).is_some())
    };
    match kind {
        Trigger => n.triggers.contains(&low),
        Objective => n.objectives.contains(&low),
        List => n.lists.contains(&low),
        Meta => n.metas.contains(&low),
        Dialog => n.dialogs.contains(&low),
        Ship => ship(),
        Object => {
            ship() || n.solars.contains(value) || n.loot.contains(value) || w.objects.contains(&id)
        }
        Label => n.labels.contains(&low),
        Marked => n.labels.contains(&low) || resolves(cx, w, n, Object, values),
        SpawnShip => n.groups.contains(value),
        SpawnSolar => n.solars.contains(value),
        SpawnLoot => n.loot.contains(value),
        Encounter => n.encounters.contains(&low),
        Npc => n.npcs.contains(&low),
        NpcShip => n.npc_ships.contains(&low) || cx.logic.content.tables.npc_ship(id).is_some(),
        Base => data.universe.bases.contains_key(&id),
        Room => values.get(1).is_some_and(|base| {
            let room =
                game_logic::api::gf::find_location(create_id(base.as_bytes()), value.as_bytes());
            data.bases.room(room).is_some()
        }),
        System => data.universe.systems.contains_key(&id),
        Universe => w.objects.contains(&id) || n.solars.contains(value),
        Archetype => data.archetypes.solars.contains_key(&id),
        Equipment => {
            data.archetypes.equipment.contains_key(&id)
                || data.archetypes.simples.contains_key(&id)
                || data.goods.find_by_name(value.as_bytes()).is_some()
        }
        ShipArch => data.archetypes.ships.contains_key(&id),
        Loadout => data.loadouts.get(id).is_some(),
        Faction => data.reputation.get_id(value.as_bytes()) != u32::MAX,
        Formation => cx.logic.content.tables.formation(id).is_some(),
        Fuse => w.fuses.contains(&low),
        Sound => w.sounds.contains(&low),
        Voice => w.voices.contains_key(&low),
        Line => w.voices.values().any(|lines| lines.contains(&low)),
        Head => part(&[0, 1, 2, 3]),
        Body => part(&[0, 1, 2, 3]),
        File => w.files.contains_key(&key(value)),
        Text => value
            .parse::<u32>()
            .is_ok_and(|id| id < 2 || w.texts.contains(&id)),
        Maneuver => game_sim::ai::state_graph::behavior_id(value.as_bytes()) >= 0,
        Pilot => w.pilots.contains(&low),
    }
}

/// Names the shipped data has wrong: `(mission, line, value)`. The reference
/// reads the same files, and what the port makes of every line is compared
/// with it (`data_dump_mission_scripts`). Most are switched off triggers of
/// an older script; the rest give a ship a list or a label it has not, and
/// it keeps what it had.
#[rustfmt::skip]
const KNOWN: &[(&str, &str, &str)] = &[
    ("Mission_01a", "act_deacttrig", "dst_def1_chatter"),
    ("Mission_01a", "act_deacttrig", "dst_def2_chatter"),
    ("Mission_01a", "act_deacttrig", "pmn_P1_tl_dock"),
    ("Mission_01a", "act_deacttrig", "spe_Rellan_launches_again"),
    ("Mission_01a", "act_deacttrig", "tm_tl_disabled"),
    ("Mission_01a", "act_setvibelbl", "Player"),
    ("Mission_01a", "gotoship", "he01_05"),
    ("Mission_01a", "npc", "torp_launcher_m01a"),
    ("Mission_01b", "act_deacttrig", "pjh_basebyalpha1"),
    ("Mission_01b", "makenewformation", "alpha2"),
    ("Mission_01b", "makenewformation", "alpha3"),
    ("Mission_02", "act_deacttrig", "ashcroft_pod"),
    ("Mission_02", "act_deacttrig", "king_fly_to_dyingguy"),
    ("Mission_02", "act_deacttrig", "near_ashcroft_stage2"),
    ("Mission_02", "act_deacttrig", "near_ashcroft_stage3"),
    ("Mission_02", "act_deacttrig", "start_run2"),
    ("Mission_02", "act_deacttrig", "transport1_scanned"),
    ("Mission_02", "act_deacttrig", "transport2_scanned"),
    ("Mission_03", "act_setvibelbltoship", "he02_02_dock_ring"),
    ("Mission_03", "act_setvibelbltoship", "he02_04"),
    ("Mission_03", "act_setvibelbltoship", "he02_Trade_Lane_Ring_42"),
    ("Mission_04", "act_giveobjlist", "= alert_blue_wing_backup"),
    ("Mission_04", "act_giveobjlist", "= alert_gold_wing_backup"),
    ("Mission_04", "act_giveobjlist", "= alert_red_wing_backup"),
    ("Mission_04", "act_giveobjlist", "= alert_rogue_wing_backup"),
    ("Mission_04", "act_giveobjlist", "hacker_intercept_wing"),
    ("Mission_04", "act_setvibelbl", "gold_wing_backup"),
    ("Mission_04", "act_setvibelbltoship", "gold_wing_backup"),
    ("Mission_04", "act_setvibeshiptolbl", "gold_wing_backup"),
    ("Mission_04", "makenewformation", "miner2"),
    ("Mission_05", "act_cloak", "lbl_infinite_wing"),
    ("Mission_05", "act_giveobjlist", "ol_stay_put"),
    ("Mission_06", "act_deacttrig", "d_glori_f-fail"),
    ("Mission_06", "act_deacttrig", "d_glori_f-warn"),
    ("Mission_06", "act_deacttrig", "d_quint_ve01"),
    ("Mission_06", "act_deacttrig", "dst_P1_winning4thQtrR1"),
    ("Mission_06", "act_deacttrig", "dst_P1_winning4thQtrR2"),
    ("Mission_06", "act_deacttrig", "dst_dex_winning4thQtrR1"),
    ("Mission_06", "act_deacttrig", "dst_dex_winning4thQtrR2"),
    ("Mission_06", "act_deacttrig", "dst_dexfarfromstart"),
    ("Mission_06", "act_deacttrig", "dst_playeratstartfirst"),
    ("Mission_06", "act_deacttrig", "tm_cuttodex2"),
    ("Mission_06", "act_deacttrig", "tm_staticshotatstart"),
    ("Mission_06", "act_giveobjlist", "ol_makeform"),
    ("Mission_06", "act_setnnobj", "mlog_1a"),
    ("Mission_07", "act_giveobjlist", "dock_with_fr08_01"),
    ("Mission_07", "act_giveobjlist", "stay_in_range_of_stokes"),
    ("Mission_07", "act_setvibelbltoship", "fr08_01"),
    ("Mission_07", "act_setvibelbltoship", "fr09_02"),
    ("Mission_07", "act_setvibelbltoship", "fr10_Trade_Lane_Ring_1"),
    ("Mission_07", "act_setvibelbltoship", "fr10_Trade_Lane_Ring_Construct_A_7"),
    ("Mission_07", "act_setvibelbltoship", "or03_dock_ring_1"),
    ("Mission_07", "act_setvibelbltoship", "ve04_Trade_Lane_Ring_16"),
    ("Mission_07", "act_setvibelbltoship", "ve04_Trade_Lane_Ring_8"),
    ("Mission_07", "act_setvibelbltoship", "ve04_to_fr10"),
    ("Mission_08", "makenewformation", "add_followers"),
    ("Mission_09", "act_giveobjlist", "akira_wing"),
    ("Mission_09", "act_setnnobj", "mlog_dock_with_base"),
    ("Mission_09", "act_setvibelbltoship", "or06_01"),
    ("Mission_10", "act_deacttrig", "chain_reaction_1"),
    ("Mission_10", "act_deacttrig", "chain_reaction_2"),
    ("Mission_10", "act_deacttrig", "chain_reaction_3"),
    ("Mission_10", "act_deacttrig", "chain_reaction_4"),
    ("Mission_10", "act_deacttrig", "chain_reaction_5"),
    ("Mission_10", "act_deacttrig", "chain_reaction_6"),
    ("Mission_10", "act_deacttrig", "d_jonnerpal"),
    ("Mission_10", "act_giveobjlist", "bunschuh_interceptors"),
    ("Mission_10", "act_giveobjlist", "secret_fleet_forward_assault"),
    ("Mission_10", "act_giveobjlist", "secret_fleet_rear_assault"),
    ("Mission_10", "act_invulnerable", "dm04_01_dock_ring_1"),
    ("Mission_10", "act_playercandock", "dm01"),
    ("Mission_10", "act_playercantradelane", "dm04_Trade_Lane_Ring_29"),
    ("Mission_10", "act_setlifetime", "bunschuh_interceptors"),
    ("Mission_10", "dock", "osiris"),
    ("Mission_10", "gotoship", "RF_2-3_frm0"),
    ("Mission_10", "gotoship", "bship2"),
    ("Mission_10", "gotoship", "bundattackers"),
    ("Mission_10", "gotoship", "postvc_frm"),
    ("Mission_10", "gotoship", "vc"),
    ("Mission_10", "makenewformation", "bund_2"),
    ("Mission_11", "act_cloak", "chaser3-4"),
    ("Mission_11", "act_setvibelbl", "hwing3"),
    ("Mission_11", "act_setvibelbl", "hwing4"),
    ("Mission_11", "act_setvibelbltoship", "hwing3"),
    ("Mission_11", "act_setvibelbltoship", "hwing4"),
    ("Mission_11", "act_setvibelbltoship", "lsfer"),
    ("Mission_11", "dock", "he01_05"),
    ("Mission_11", "gotoship", "he01_05"),
    ("Mission_11", "npc", "misc_fighter_m11_vox"),
    ("Mission_11", "npc", "rh_gboat"),
    ("Mission_11", "ship", "chaser3-4"),
    ("Mission_12", "act_deacttrig", "spawn_osiris_in_ep01"),
    ("Mission_12", "act_lockdock", "Player"),
    ("Mission_12", "act_setnnobj", "0"),
    ("Mission_12", "npc_ship_arch", "MSN12_Veilborn_Fighter_Difficult"),
    ("Mission_13", "act_deacttrig", "if_freighter_alive"),
    ("Mission_13", "act_deacttrig", "se_veilborn_5_more"),
    ("Mission_13", "act_giveobjlist", "dock_with_ep01"),
];

#[test]
fn every_name_of_the_missions_exists() {
    let Some((mut world, mut logic)) = story::started() else {
        println!("outdir/ is missing: no missions");
        return;
    };
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    let w = World::new(&mut cx);
    println!(
        "{} files, {} texts, {} sounds, {} voices, {} fuses, {} objects",
        w.files.len(),
        w.texts.len(),
        w.sounds.len(),
        w.voices.len(),
        w.fuses.len(),
        w.objects.len()
    );
    let known: BTreeSet<_> = KNOWN
        .iter()
        .map(|(m, l, v)| ((*m).to_owned(), (*l).to_owned(), (*v).to_owned()))
        .collect();
    let mut missing: BTreeMap<(String, String, String), (Kind, usize)> = BTreeMap::new();
    let mut checked = 0;
    let mut unread: BTreeSet<String> = BTreeSet::new();
    story::register_player(&mut cx);
    for (index, (name, chapter)) in CHAPTERS.iter().enumerate() {
        // Only what can run: the leftovers of the missions' making name
        // much that is gone.
        let script = story::make(&mut cx, index);
        let fired: BTreeSet<String> = {
            let m = graph::Mission {
                s: &script,
                dialogs: &cx.logic.content.state.mission_dialogs,
                solars: &w.objects,
            };
            let reached = m.walk();
            let names = reached.fired.iter().map(|&t| m.trigger(t));
            names.map(|n| n.to_ascii_lowercase()).collect()
        };
        let path = String::from_utf8_lossy(chapter.file).into_owned();
        let file = sections(&w.text(&path).expect("the mission file"));
        let n = Names::new(&w, &file);
        for (section, lines) in &file {
            let own = lines.iter().find(|(k, _)| k == "nickname");
            let own = own.map_or("", |(_, v)| v[0].as_str());
            if section == "trigger" && !fired.contains(&own.to_ascii_lowercase()) {
                continue;
            }
            for (key, values) in lines {
                let Some((_, _, slots)) = LINES
                    .iter()
                    .find(|(s, k, _)| *s == section.as_str() && *k == key.as_str())
                else {
                    unread.insert(format!("[{section}] {key}"));
                    continue;
                };
                let mut wanted: Vec<(usize, Kind)> = Vec::new();
                for &(slot, kind) in *slots {
                    if slot == REST {
                        let from = wanted.last().map_or(values.len(), |&(s, _)| s + 1);
                        wanted.extend((from..values.len()).map(|s| (s, kind)));
                    } else if slot < values.len() {
                        wanted.push((slot, kind));
                    }
                }
                for (slot, kind) in wanted {
                    let value = &values[slot];
                    if NONE.contains(&value.to_ascii_lowercase().as_str()) {
                        continue;
                    }
                    checked += 1;
                    if !resolves(&cx, &w, &n, kind, &values[slot..]) {
                        missing
                            .entry(((*name).to_owned(), key.clone(), value.clone()))
                            .or_insert((kind, 0))
                            .1 += 1;
                    }
                }
            }
        }
    }
    // The cut scenes the missions add, and the scenes those play.
    for (name, chapter) in &CHAPTERS {
        let path = String::from_utf8_lossy(chapter.file).into_owned();
        let mut scenes = BTreeSet::new();
        for (section, lines) in sections(&w.text(&path).expect("the mission file")) {
            let added = lines.iter().filter(|(k, _)| k == "act_addrtc");
            if section == "trigger" {
                scenes.extend(added.map(|(_, v)| v[0].clone()));
            }
        }
        for scene in scenes {
            let made = game_logic::content::rtc_scripts::load(&mut cx, scene.as_bytes());
            let made = made.unwrap_or_else(|| panic!("{name}: {scene} does not open"));
            assert!(
                cx.world.data().universe.bases.contains_key(&made.base_id),
                "{name}: {scene} is in no base"
            );
            for (section, lines) in sections(&w.text(&scene).expect("the scene")) {
                for (key, values) in lines {
                    for value in &values {
                        if value.to_ascii_lowercase().ends_with(".thn") {
                            checked += 1;
                            assert!(
                                w.files.contains_key(&self::key(value)),
                                "{name}: {scene} [{section}] {key} = {value}"
                            );
                        }
                    }
                }
            }
        }
    }
    println!("{checked} names; lines without a name: {unread:?}");
    for ((mission, line, value), (kind, count)) in &missing {
        println!("{mission} {line}: {kind:?} `{value}` ({count})");
    }
    let found: BTreeSet<_> = missing.into_keys().collect();
    assert_eq!(found, known);
}
