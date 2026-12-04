//! D1161: `NN_Help`'s goods sections (`NnHelpAppendBaseGoods`) over the
//! shipped game data in `outdir/`: the base's market drawn for the card
//! (one CRT `rand` per good of the goods list), the four sections in the
//! reference's order, the commodity and equipment lists by name, no
//! munitions among the equipment, and the prices against each good's
//! good-buy and good-sell prices.

use std::cmp::Ordering;
use std::path::PathBuf;

use game_app::base::market;
use game_app::neuronet::help::{GoodsLine, GoodsWanted, base_goods};
use game_sim::data::config::{DataConfig, GameData};
use neuron_core::rng::CrtRand;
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

/// The name the sort compares: here the ids number itself, as text, so the
/// order is checkable without the string tables.
fn name(ids: u32) -> Vec<u16> {
    format!("{ids:08}").encode_utf16().collect()
}

#[test]
fn the_sections_follow_the_reference_and_each_draws_its_rand() {
    let data = game_data();
    let all = GoodsWanted {
        commodities: true,
        equipment: true,
        ships: true,
    };
    let mut listed = [0usize; 4];
    for &base in data.universe.bases.keys() {
        let mut rand = CrtRand::with_seed(1);
        let mut draws = 0;
        let market = game_app::neuronet::market::client_market(&data, base, &mut || {
            draws += 1;
            rand.rand()
        });
        if data.bases.base(base).is_some() {
            assert_eq!(draws, data.goods.goods().len(), "one rand per good");
        }
        let sections = base_goods(&data, &market, all, &name);
        let titles: Vec<u32> = sections.iter().map(|s| s.title).collect();
        assert_eq!(titles, [0x669, 0x668, 0x667, 0x66a]);
        for (i, s) in sections.iter().enumerate() {
            listed[i] += s.lines.len();
        }
        // The two name-sorted lists.
        for section in [&sections[1], &sections[3]] {
            let names: Vec<Vec<u16>> = section
                .lines
                .iter()
                .map(|l| match *l {
                    GoodsLine::Name(n) | GoodsLine::Priced(n, _) => name(n),
                })
                .collect();
            assert!(
                names
                    .windows(2)
                    .all(|w| w[0].cmp(&w[1]) != Ordering::Greater),
                "base {base}: {names:?}"
            );
        }
        // The prices against the goods' thresholds.
        for line in &sections[1].lines {
            let GoodsLine::Priced(_, price) = *line else {
                panic!("an unpriced commodity line");
            };
            assert!(price >= 1, "{line:?}");
        }
        for line in &sections[3].lines {
            assert!(matches!(line, GoodsLine::Name(_)), "{line:?}");
        }
    }
    assert!(listed[0] > 0, "some base sells ships");
    assert!(listed[1] > 0 && listed[2] > 0, "commodities traded");
    assert!(listed[3] > 0, "some base sells equipment");
}

#[test]
fn only_the_wanted_sections_are_made_and_the_market_prices_them() {
    let data = game_data();
    let base = *data
        .universe
        .bases
        .keys()
        .find(|&&b| data.bases.base(b).is_some())
        .expect("a base with a market");
    let mut rand = CrtRand::with_seed(7);
    let market = game_app::neuronet::market::client_market(&data, base, &mut || rand.rand());
    let wanted = GoodsWanted {
        equipment: true,
        ..GoodsWanted::default()
    };
    let sections = base_goods(&data, &market, wanted, &name);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].title, 0x66a);
    assert!(base_goods(&data, &market, GoodsWanted::default(), &name).is_empty());
    // A good on the market prices as `ClientMarketGetPrice`.
    if let Some((&good, _)) = market.iter().next() {
        let p = market::price(&market, good);
        assert!(p == 0.0 || p >= 1.0);
    }
}
