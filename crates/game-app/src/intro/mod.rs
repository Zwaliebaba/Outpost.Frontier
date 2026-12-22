//! The intro menu (client state 6, `IntroFocus`): its menu state machine
//! and screens, and the intro configuration it reads (`intro.ini`).

pub mod account_select;
pub mod char_create;
pub mod char_select;
pub mod char_select_single;
pub mod config;
pub mod menu;
pub mod options;
pub(crate) mod page_util;
pub mod pilot_preview;
pub mod server_filter_dialog;
pub mod server_select;
pub mod type_select;
