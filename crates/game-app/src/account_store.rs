//! The client's multiplayer account (`CPlayerAccount` over the per-user
//! `account.toml`; decisions T16, O27), as the menu and the account page
//! use it.

use neuron_client::user_state::{self, MachineIdentity, UserPaths};

use crate::account_keys::{self, AccountKeys, generate_text_key};
use crate::intro::account_select::AccountStore;

/// The account values, where they are kept and the machine they come from.
pub struct ClientAccount {
    keys: AccountKeys,
    paths: UserPaths,
    machine: Box<dyn MachineIdentity>,
}

impl ClientAccount {
    #[must_use]
    pub fn new(keys: AccountKeys, paths: UserPaths, machine: Box<dyn MachineIdentity>) -> Self {
        Self {
            keys,
            paths,
            machine,
        }
    }
}

impl AccountStore for ClientAccount {
    fn generate_text_key(&mut self) -> Option<String> {
        Some(generate_text_key(self.machine.as_mut()))
    }

    /// A file that cannot be written is logged; the account is used for
    /// this run.
    fn set_text_key(&mut self, key: &str) -> bool {
        let Some(keys) = AccountKeys::from_text_key(key) else {
            return false;
        };
        let file = self.paths.file(account_keys::FILE_NAME);
        if let Err(e) = user_state::save(&file, &account_keys::to_toml(&keys)) {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!("*** WARNING: {}: {e}\n", account_keys::FILE_NAME),
            );
        }
        self.keys = keys;
        true
    }

    fn valid(&self) -> bool {
        self.keys.name.is_some() && self.keys.signature.is_some() && self.keys.verify()
    }

    fn server_signature(&self, server: &str) -> String {
        self.keys.server_signature(server.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_core::account::ProductIdKey;

    /// A machine whose answers are fixed.
    struct Machine;

    impl MachineIdentity for Machine {
        fn product_id(&mut self, _: ProductIdKey, _: &mut u32) -> Option<Option<Vec<u8>>> {
            Some(Some(b"12345-OEM".to_vec()))
        }
        fn uuid(&mut self) -> [u8; 16] {
            [0; 16]
        }
        fn user_name(&mut self) -> Option<Vec<u8>> {
            Some(b"trent".to_vec())
        }
        fn milliseconds(&mut self) -> u32 {
            0
        }
    }

    #[test]
    fn the_machines_key_makes_an_account_that_is_kept() {
        let dir = std::env::temp_dir().join(format!("outpost-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = UserPaths::at(dir);
        let open = || {
            let keys = user_state::load(&paths.file(account_keys::FILE_NAME))
                .unwrap()
                .and_then(|t| account_keys::from_toml(&t))
                .unwrap_or_default();
            ClientAccount::new(keys, paths.clone(), Box::new(Machine))
        };
        let mut account = open();
        assert!(!account.valid(), "no account yet");
        assert!(!account.set_text_key("0123"));
        assert!(!account.valid());
        let key = account.generate_text_key().unwrap();
        assert!(account.set_text_key(&key) && account.valid());
        // The login name differs from server to server and is the same in
        // the next run.
        let server = "00010203-04050607-08090a0b-0c0d0e0f";
        let name = account.server_signature(server);
        assert_eq!(name.len(), server.len());
        assert_ne!(name, account.server_signature(&key[..35]));
        let again = open();
        assert!(again.valid());
        assert_eq!(again.server_signature(server), name);
        std::fs::remove_dir_all(paths.root()).unwrap();
    }
}
