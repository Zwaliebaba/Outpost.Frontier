//! The NeuroNet windows: the ones the client makes on entering space
//! (`nn_modal.cpp`, `nn_main_button.cpp`), the NeuroNet bar
//! ([`main_button`], "NN_MainButton") and the arrival caption
//! ([`arrival_text`], "NN_ArrivalText"); the base's repair window
//! ([`repair`], "NN_Repair") and the hold bar its rows use
//! ([`cargo_bar`], "CargoBarControl"); the base's ship dealer
//! ([`ship_trader`], "NN_ShipTrader") and the 3D ship view it shows
//! ([`ship_view`], "ShipViewControl"); the inventory and the commodity and
//! equipment dealers ([`inventory`], "NN_Inventory" and "NN_Dealer") over
//! the base's market ([`market`]).
//!
//! The reference keeps each window in a field (`G_NnMainButton`,
//! `G_NnArrivalText`) that the window's constructor sets and its destructor
//! clears. Here the caller holds the node in an `Option<NodeId>`; a node
//! that has been deleted no longer answers as the window, which is the
//! cleared field.

use neuron_client::ui::factory::Factory;

pub mod arrival_text;
pub mod cargo_bar;
pub mod inventory;
pub mod main_button;
pub mod market;
pub mod repair;
pub mod ship_trader;
pub mod ship_view;

/// Registers the factory classes (`WINFACTORY<NN_MainButton>`,
/// `WINFACTORY<NN_ArrivalText>`, `WINFACTORY<NN_Repair>`,
/// `WINFACTORY<CargoBarControl>`, `WINFACTORY<NN_ShipTrader>`,
/// `WINFACTORY<ShipViewControl>`, `WINFACTORY<NN_Inventory>` and
/// `WINFACTORY<NN_Dealer>`).
pub fn register(factory: &mut Factory) {
    main_button::register(factory);
    arrival_text::register(factory);
    repair::register(factory);
    cargo_bar::register(factory);
    ship_trader::register(factory);
    ship_view::register(factory);
    inventory::register(factory);
}
