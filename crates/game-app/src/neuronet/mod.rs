//! The NeuroNet windows: the ones the client makes on entering space
//! (`nn_modal.cpp`, `nn_main_button.cpp`), the NeuroNet bar
//! ([`main_button`], "NN_MainButton") and the arrival caption
//! ([`arrival_text`], "NN_ArrivalText"); the base's repair window
//! ([`repair`], "NN_Repair") and the hold bar its rows use
//! ([`cargo_bar`], "CargoBarControl").
//!
//! The reference keeps each window in a field (`G_NnMainButton`,
//! `G_NnArrivalText`) that the window's constructor sets and its destructor
//! clears. Here the caller holds the node in an `Option<NodeId>`; a node
//! that has been deleted no longer answers as the window, which is the
//! cleared field.

use neuron_client::ui::factory::Factory;

pub mod arrival_text;
pub mod cargo_bar;
pub mod main_button;
pub mod repair;

/// Registers the factory classes (`WINFACTORY<NN_MainButton>`,
/// `WINFACTORY<NN_ArrivalText>`, `WINFACTORY<NN_Repair>` and
/// `WINFACTORY<CargoBarControl>`).
pub fn register(factory: &mut Factory) {
    main_button::register(factory);
    arrival_text::register(factory);
    repair::register(factory);
    cargo_bar::register(factory);
}
