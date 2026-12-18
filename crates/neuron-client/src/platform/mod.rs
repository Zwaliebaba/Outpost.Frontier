//! Windows FFI (decision T14, record 0004 point 19): the only place in the
//! crate that may use unsafe code. Each module wraps the interfaces it
//! calls in safe types; every unsafe block says why it is sound.
#![allow(unsafe_code)]

pub mod audio;
pub mod d3d12;
pub mod dpapi;
pub mod dwrite;
pub mod ime;
pub mod input;
pub mod known_folder;
pub mod locale;
pub mod machine;
pub mod media;
pub mod process;
pub mod registry;
pub mod window;
