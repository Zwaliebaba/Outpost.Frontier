//! Outpost:Frontier server startup and authoritative game rules.
#![forbid(unsafe_code)]

pub mod admin;
pub mod affect_trace;
pub mod api;
pub mod bases;
pub mod cargo;
pub mod character_file;
pub mod chat;
pub mod cheats;
pub mod client;
pub mod content;
pub mod dock;
pub mod equip_fire;
pub mod events;
pub mod fuses;
pub mod group;
pub mod host;
pub mod host_clock;
pub mod login;
pub mod loot;
pub mod munitions;
pub mod objects;
pub mod player;
pub mod receive;
pub mod replication;
pub mod save_writer;
pub mod saves;
pub mod selection;
pub mod server;
pub mod session;
pub mod ship;
pub mod startup;
pub mod trade;
pub mod tradelane;
pub mod transfer;
pub mod world;

use std::io::{self, Write};

/// Start the server application.
pub fn run() -> io::Result<()> {
    writeln!(
        io::stdout().lock(),
        "Outpost:Frontier server (Neuron {})",
        neuron_server::ENGINE_VERSION
    )
}
