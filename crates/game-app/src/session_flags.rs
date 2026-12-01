//! The client's game session flags (`game_options.cpp`'s `GSessionFlags`
//! with `SetGameSessionFlags`, `TestGameSessionFlags` and
//! `AssignGameSessionFlags`): one word the server keeps for the player as
//! its interface state and hands back when a character loads
//! (`SendCommonSetInterfaceState`, [`crate::receiver`]'s
//! `PlayerState::session_flags`).
//!
//! The bits: 1 the target panel open, 2 the status panel open, 4 the status
//! panel's weapon list shown, 8 the first-person camera. The word starts at
//! [`START`] (the value in the reference's image).
//!
//! The panels make their calls through the interface's services
//! (`UiServices::set_game_session_flags`, kept in order by
//! [`crate::client_services::ClientServices`]); the client applies them
//! here after the interface's update and the oracle's lines, each answering
//! the packet for the server (`IServer::SetInterfaceState`, ch1 0x1c).

use game_sim::protocol::common::SetInterfaceState;

/// The word's first value (`GSessionFlags = 3`).
pub const START: u32 = 3;

/// `SetGameSessionFlags(mask, set)`: the bits of `mask` set or cleared in
/// `word`; answers the server's copy, the new word's four bytes (the
/// reference's 0x80-byte local of which only the first dword is written,
/// sent with size 4).
pub fn set_game_session_flags(word: &mut u32, mask: u32, set: bool) -> SetInterfaceState {
    if set {
        *word |= mask;
    } else {
        *word &= !mask;
    }
    SetInterfaceState {
        data: word.to_le_bytes().to_vec(),
    }
}

/// The panels' calls (`ClientServiceState::session_writes`) applied to
/// the client's `word` in their order: each answers the server's copy of
/// the word as that call left it.
pub fn apply_writes(word: &mut u32, writes: &[(u32, bool)]) -> Vec<SetInterfaceState> {
    writes
        .iter()
        .map(|&(mask, set)| set_game_session_flags(word, mask, set))
        .collect()
}

/// `TestGameSessionFlags(mask)`: any bit of `mask` set in `word`.
#[must_use]
pub fn test_game_session_flags(word: u32, mask: u32) -> bool {
    word & mask != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_or_a_clear_answers_the_whole_new_word() {
        let mut word = START;
        let p = set_game_session_flags(&mut word, 1, false);
        assert_eq!(word, 2);
        assert_eq!(p.data, vec![2, 0, 0, 0]);
        let p = set_game_session_flags(&mut word, 0x104, true);
        assert_eq!(word, 0x106);
        assert_eq!(p.data, vec![6, 1, 0, 0]);
        // A clear of a clear bit still answers the word.
        let p = set_game_session_flags(&mut word, 8, false);
        assert_eq!((word, p.data), (0x106, vec![6, 1, 0, 0]));
    }

    #[test]
    fn the_panels_calls_send_one_word_each_in_order() {
        // The target panel opens, then the status panel opens and hides
        // its weapon list: three packets, each with the whole word.
        let mut word = 0;
        let packets = apply_writes(&mut word, &[(1, true), (2, true), (4, false)]);
        let words: Vec<u32> = packets
            .iter()
            .map(|p| u32::from_le_bytes(p.data[..4].try_into().unwrap()))
            .collect();
        assert_eq!(words, vec![1, 3, 3]);
        assert!(packets.iter().all(|p| p.data.len() == 4));
        assert_eq!(word, 3);
        assert!(apply_writes(&mut word, &[]).is_empty());
    }

    #[test]
    fn the_test_asks_any_bit_of_the_mask() {
        assert!(test_game_session_flags(START, 1));
        assert!(test_game_session_flags(START, 2));
        assert!(!test_game_session_flags(START, 4));
        assert!(test_game_session_flags(START, 0xc | 1));
    }
}
