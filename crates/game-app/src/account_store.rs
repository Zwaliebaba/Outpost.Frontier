//! The client's multiplayer account (`CPlayerAccount` over the per-user
//! `account.toml`; decisions T16, O27), as the menu and the account page
//! use it.

use neuron_client::net::{LoginName, random_key};
use neuron_client::user_state::{self, UserPaths};
use neuron_core::util::md5::Md5Words;

use crate::account_keys::{self, AccountKeys, text_key_of};
use crate::intro::account_select::AccountStore;

/// The account values and where they are kept.
pub struct ClientAccount {
    keys: AccountKeys,
    paths: UserPaths,
}

impl ClientAccount {
    #[must_use]
    pub fn new(keys: AccountKeys, paths: UserPaths) -> Self {
        Self { keys, paths }
    }
}

impl AccountStore for ClientAccount {
    /// The reference makes the key of the machine's identity; the port of
    /// 16 random bytes, in the same form (D1314).
    fn generate_text_key(&mut self) -> Option<String> {
        random_key().map(|key| text_key_of(Md5Words::from_digest(key)))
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

    fn login_name(&self) -> LoginName {
        let name = self.keys.name.clone().unwrap_or_default();
        LoginName::Bound(name.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_core::net::pin::CertificateFingerprint;

    #[test]
    fn a_new_key_makes_an_account_that_is_kept() {
        let dir = std::env::temp_dir().join(format!("outpost-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = UserPaths::at(dir);
        let open = || {
            let keys = user_state::load(&paths.file(account_keys::FILE_NAME))
                .unwrap()
                .and_then(|t| account_keys::from_toml(&t))
                .unwrap_or_default();
            ClientAccount::new(keys, paths.clone())
        };
        let mut account = open();
        assert!(!account.valid(), "no account yet");
        assert!(!account.set_text_key("0123"));
        assert!(!account.valid());
        let key = account.generate_text_key().unwrap();
        assert_eq!(key.len(), account_keys::TEXT_KEY_LEN);
        assert_ne!(key, account.generate_text_key().unwrap(), "random");
        assert!(account.set_text_key(&key) && account.valid());
        // The login name differs from server to server and is the same in
        // the next run.
        let server = |b| CertificateFingerprint::from_bytes([b; 32]);
        let name = account.login_name().for_server(server(1));
        assert_eq!(name.len(), account_keys::RAW_KEY_LEN);
        assert_ne!(name, account.login_name().for_server(server(2)));
        let again = open();
        assert!(again.valid());
        assert_eq!(again.login_name().for_server(server(1)), name);
        std::fs::remove_dir_all(paths.root()).unwrap();
    }
}
