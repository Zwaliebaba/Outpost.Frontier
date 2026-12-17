//! D1148: the inventory's item card texts (`ShowInfoCard`'s reads) over the
//! shipped game data in `outdir/`: a commodity's card in item mode carries
//! the good's name and its trade report over the known bases, one line
//! per base the commodity table lists; a ship's card in ship mode has its
//! panes and no report.

use std::path::PathBuf;

use game_app::neuronet::inventory::card_texts_of;
use game_sim::data::config::{DataConfig, GameData};
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

fn game_data() -> GameData {
    let config = DataConfig::read(&Host::new(data_dir().join("..")), b"OutpostFrontier.ini")
        .expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    data
}

#[test]
fn a_commodity_card_lists_its_known_prices() {
    let data = game_data();
    // Every base known (visit flag 4).
    let known = |_: u32| 4u8;
    let commodity = data
        .goods
        .goods()
        .iter()
        .find_map(|g| {
            let texts = card_texts_of(&data, None, &known, g.arch_id, false);
            texts
                .trade_report
                .is_some()
                .then_some((g.arch_id, g.ids_name, texts))
        })
        .expect("a commodity among the goods");
    let (arch, ids_name, texts) = commodity;
    assert_eq!(texts.ids_name, ids_name);
    assert!(!texts.ship);
    let lines = texts.trade_report.expect("the report");
    let table = game_app::neuronet::commodity_by_base::build_rows(&data, None, arch, &known);
    assert_eq!(lines.len(), table.rows.len());
    assert!(!lines.is_empty(), "the commodity is priced at some base");
    assert!(lines.iter().all(|l| l.first() == Some(&u16::from(b'\n'))));

    // A ship's card in ship mode.
    let (&ship_arch, ship) = data.archetypes.ships.iter().next().expect("a ship");
    let texts = card_texts_of(&data, None, &known, ship_arch, true);
    assert!(texts.ship);
    assert_eq!(texts.ship_panes, [ship.ids_info2, ship.ids_info3]);
    assert!(texts.trade_report.is_none());
}
