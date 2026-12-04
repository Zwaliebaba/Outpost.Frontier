use super::*;

/// A commodity in a ship with room: credits 1000 at 30 a package, a stock
/// of 50, a hold of 60 with 10 used, a volume of 2 (25 fit).
fn commodity() -> BuyLimitInput {
    BuyLimitInput {
        ship_arch_id: 7,
        entry: Some((50, 30)),
        credits: 1000,
        volume: Some(2.0),
        hold_size: 60.0,
        cargo_used: 10.0,
        partner_mode: 4,
        ..BuyLimitInput::default()
    }
}

#[test]
fn the_count_is_the_least_of_money_hold_and_stock() {
    // 33 affordable, 25 fit, 50 in stock.
    assert_eq!(max_buy_count(&commodity()), (25, 0));
    let poor = BuyLimitInput {
        credits: 100,
        ..commodity()
    };
    assert_eq!(max_buy_count(&poor), (3, 0));
    let scarce = BuyLimitInput {
        entry: Some((2, 30)),
        ..commodity()
    };
    assert_eq!(max_buy_count(&scarce), (2, 0));
    // No volume: the stock is the hold cap.
    let weightless = BuyLimitInput {
        volume: None,
        ..commodity()
    };
    assert_eq!(max_buy_count(&weightless), (33, 0));
}

#[test]
fn the_reasons_say_why_none_can_be_bought() {
    let no_ship = BuyLimitInput {
        ship_arch_id: 0,
        ..commodity()
    };
    assert_eq!(max_buy_count(&no_ship), (0, reason::NO_SHIP));
    let broke = BuyLimitInput {
        credits: 29,
        ..commodity()
    };
    assert_eq!(max_buy_count(&broke), (0, reason::NOT_ENOUGH_MONEY));
    let free = BuyLimitInput {
        entry: Some((50, 0)),
        ..commodity()
    };
    assert_eq!(max_buy_count(&free), (0, reason::NOT_ENOUGH_MONEY));
    let full = BuyLimitInput {
        cargo_used: 59.5,
        ..commodity()
    };
    assert_eq!(max_buy_count(&full), (0, reason::NO_HOLD_SPACE));
    // No entry or none in stock: nothing, no reason.
    let gone = BuyLimitInput {
        entry: Some((0, 30)),
        ..commodity()
    };
    assert_eq!(max_buy_count(&gone), (0, 0));
    assert_eq!(
        max_buy_count(&BuyLimitInput {
            entry: None,
            ..commodity()
        }),
        (0, 0)
    );
}

#[test]
fn equipment_filters_take_one_and_packed_goods_their_limit() {
    for mode in [0, 2, 3] {
        let one = BuyLimitInput {
            partner_mode: mode,
            ..commodity()
        };
        assert_eq!(max_buy_count(&one), (1, 0), "filter {mode}");
    }
    let hinted = BuyLimitInput {
        hint_hardpoint: true,
        ..commodity()
    };
    assert_eq!(max_buy_count(&hinted), (1, 0));
    let nanobots = |carried| BuyLimitInput {
        partner_mode: 3,
        packed_good: true,
        packed: Some(PackedLimit {
            limit: 20,
            carried,
            reason: reason::NANOBOT_LIMIT,
        }),
        ..commodity()
    };
    assert_eq!(max_buy_count(&nanobots(15)), (5, 0));
    assert_eq!(max_buy_count(&nanobots(20)), (0, reason::NANOBOT_LIMIT));
    // A packed good without a known ship archetype is not capped.
    let unknown = BuyLimitInput {
        partner_mode: 3,
        packed_good: true,
        ..commodity()
    };
    assert_eq!(max_buy_count(&unknown), (25, 0));
}

#[test]
fn the_ammo_filter_caps_by_the_ammo_limit() {
    let ammo = |carried| BuyLimitInput {
        partner_mode: 1,
        ammo: (30, carried),
        ..commodity()
    };
    assert_eq!(max_buy_count(&ammo(0)), (25, 0));
    assert_eq!(max_buy_count(&ammo(20)), (10, 0));
    assert_eq!(max_buy_count(&ammo(30)), (0, reason::AMMO_LIMIT));
}
