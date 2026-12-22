//! The chat's interface (`chat_init.cpp` and the windows it makes): its
//! state ([`state`]), the message window ([`window`]), the input line
//! ([`text_input`]), the NeuroNet panel ([`control`]) and the group
//! ([`group`]) with its window ([`group_control`]).

pub mod control;
pub mod group;
pub mod group_control;
pub mod state;
pub mod text_input;
pub mod window;
