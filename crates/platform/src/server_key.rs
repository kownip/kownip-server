//! The key with which the server proves that it is the server an app signed in
//! to (Ed25519). An address inside a house is another machine in another house,
//! so an app asks for a proof before it sends its session to an address.
//!
//! The signed text begins with [`PURPOSE`], so a signature is of no use for
//! anything else, and nothing else is signed with this key.

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair as _};

use crate::db::{Db, Error};
use crate::secrets::Secret;
use crate::server_values;

/// Where the key's seed is in `server_values`, and what it is sealed for.
pub const SERVER_KEY: &str = "server_key";

/// What a signed text begins with.
pub const PURPOSE: &[u8] = b"kownip-server-proof-v1\0";

/// The length of an app's challenge.
pub const CHALLENGE_LEN: usize = 32;

/// The server's key pair.
pub struct ServerKey(Ed25519KeyPair);

impl std::fmt::Debug for ServerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerKey([redacted])")
    }
}

impl ServerKey {
    /// The key stored in `db`, made on the first call.
    pub async fn load(db: &Db) -> Result<ServerKey, Error> {
        let ends = "the apps ask people to sign in to this server again";
        let seed = server_values::secret(db, SERVER_KEY, ends).await?;
        ServerKey::from_seed(&seed)
            .ok_or_else(|| Error::Column(format!("server_values.{SERVER_KEY}: not a key")))
    }

    /// The key of `seed`, 32 bytes as hex; `None` for anything else.
    pub fn from_seed(seed: &Secret) -> Option<ServerKey> {
        let seed = hex::decode(seed.reveal()).ok()?;
        Ed25519KeyPair::from_seed_unchecked(&seed)
            .ok()
            .map(ServerKey)
    }

    /// The public key: 64 lower-case hex characters.
    pub fn public(&self) -> String {
        hex::encode(self.0.public_key().as_ref())
    }

    /// The signature that this server, `id`, got `challenge` from an app that
    /// reaches it at `address`: 128 lower-case hex characters.
    pub fn prove(&self, challenge: &[u8; CHALLENGE_LEN], address: &str, id: &str) -> String {
        hex::encode(self.0.sign(&signed_text(challenge, address, id)))
    }
}

/// `PURPOSE`, the challenge (32 bytes), the address as the app sent it, the
/// server id (32 characters). Only the address has no fixed length, so two
/// different proofs never have the same text.
fn signed_text(challenge: &[u8; CHALLENGE_LEN], address: &str, id: &str) -> Vec<u8> {
    [PURPOSE, challenge, address.as_bytes(), id.as_bytes()].concat()
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{UnparsedPublicKey, ED25519};

    use super::*;
    use crate::db::dbtest;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const ADDRESS: &str = "http://192.168.1.10:23976";

    fn challenge() -> [u8; CHALLENGE_LEN] {
        std::array::from_fn(|i| 0xa0 + i as u8)
    }

    fn test_key() -> ServerKey {
        let seed: [u8; 32] = std::array::from_fn(|i| i as u8);
        ServerKey::from_seed(&Secret::new(hex::encode(seed))).expect("key")
    }

    /// The vector both apps test with (`api/openapi.yaml`, proveServer).
    #[test]
    fn the_vector_of_the_spec() {
        let key = test_key();
        assert_eq!(
            key.public(),
            "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8"
        );
        let text = signed_text(&challenge(), ADDRESS, ID);
        assert_eq!(hex::encode(&text), "6b6f776e69702d7365727665722d70726f6f662d763100a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf687474703a2f2f3139322e3136382e312e31303a32333937363031323334353637383961626364656630313233343536373839616263646566");
        assert_eq!(key.prove(&challenge(), ADDRESS, ID), "d42e77a2467be4d4edf87cf01bf2ad92ccd77ac4044cd6ca257c2e70bae99c2e96e0e5bbb4e61a3da0dc74076d068d90e6f8e32a54ee44a1276b918210288c02");
    }

    #[test]
    fn a_proof_is_for_one_challenge_address_and_server() {
        let key = test_key();
        let public = hex::decode(key.public()).expect("hex");
        let proof = hex::decode(key.prove(&challenge(), ADDRESS, ID)).expect("hex");
        let holds = |challenge: &[u8; 32], address: &str, id: &str| {
            UnparsedPublicKey::new(&ED25519, &public)
                .verify(&signed_text(challenge, address, id), &proof)
                .is_ok()
        };
        assert!(holds(&challenge(), ADDRESS, ID));
        assert!(!holds(&[0; 32], ADDRESS, ID));
        assert!(!holds(&challenge(), "http://192.168.1.11:23976", ID));
        assert!(!holds(
            &challenge(),
            ADDRESS,
            "0123456789abcdef0123456789abcde0"
        ));
    }

    #[tokio::test]
    async fn the_key_is_made_once_and_stored_sealed() {
        let test_db = dbtest::open_test_db().await;
        let db = test_db.db();
        let first = ServerKey::load(db).await.expect("first");
        assert_eq!(first.public().len(), 64);
        let again = ServerKey::load(db).await.expect("again");
        assert_eq!(again.public(), first.public());
        let stored = server_values::get_or_insert(db, SERVER_KEY, String::new)
            .await
            .expect("stored");
        assert!(crate::sealed::is_sealed(&stored));
        assert_eq!(format!("{first:?}"), "ServerKey([redacted])");

        // Another secret.key: the old seed is lost, so there is a new key.
        db.set_sealing_key(crate::sealed::SealingKey::generate());
        let new = ServerKey::load(db).await.expect("new");
        assert_ne!(new.public(), first.public());
        let kept = ServerKey::load(db).await.expect("kept");
        assert_eq!(kept.public(), new.public());
    }
}
