//! Verschlüsselung der Texte: X25519 und XSalsa20-Poly1305 (NaCl „box“).
//!
//! Der QR-Code enthält nur den öffentlichen Schlüssel. Damit lässt sich verschlüsseln,
//! aber nichts entschlüsseln. Der geheime Schlüssel liegt im Schlüsselbund des Desktops.
//!
//! Aufbau: Einmal-Schlüssel (32 Byte) | Nonce (24 Byte) | verschlüsselter Block.
//! Block: Länge (4 Byte, big endian) | Daten | Nullen bis zum Vielfachen von 256 Byte.
//! Die Auffüllung verbirgt, wie lang etwa ein Passwort ist.

use crate::APP_ID;
use adw::gtk::glib;
use crypto_box::{
    PublicKey, SalsaBox, SecretKey,
    aead::{Aead, AeadCore, OsRng},
};
use libsecret::{Schema, SchemaAttributeType, SchemaFlags, SearchFlags};
use std::collections::HashMap;

const KEY_SIZE: usize = 32;
const NONCE_SIZE: usize = 24;
const PADDING: usize = 256;

pub struct Vault {
    secret: SecretKey,
    /// Ob der Schlüssel im Schlüsselbund liegt und einen Neustart übersteht.
    pub persistent: bool,
}

impl Vault {
    fn generate() -> Self {
        Self {
            secret: SecretKey::generate(&mut OsRng),
            persistent: false,
        }
    }

    /// Holt den Schlüssel aus dem Schlüsselbund und legt ihn beim ersten Mal an.
    /// Klappt das nicht, gilt ein neuer Schlüssel bis zum Beenden der App.
    pub async fn load() -> Self {
        Self::from_keyring().await.unwrap_or_else(|error| {
            eprintln!("Schlüsselbund nicht verfügbar: {error}");
            Self::generate()
        })
    }

    async fn from_keyring() -> Result<Self, String> {
        let schema = Schema::new(
            APP_ID,
            SchemaFlags::NONE,
            HashMap::from([("application", SchemaAttributeType::String)]),
        );
        let attributes = || HashMap::from([("application", APP_ID)]);
        let message = |error: glib::Error| error.message().to_owned();

        let stored = libsecret::password_lookup_future(Some(&schema), attributes())
            .await
            .map_err(message)?;
        if let Some(stored) = stored {
            let bytes: [u8; KEY_SIZE] = glib::base64_decode(&stored)
                .try_into()
                .map_err(|_| "Der gespeicherte Schlüssel ist beschädigt.")?;
            return Ok(Self {
                secret: SecretKey::from_bytes(bytes),
                persistent: true,
            });
        }
        // Einen nur gesperrten Schlüssel nicht ersetzen, sonst wären alle Texte verloren.
        let locked =
            libsecret::password_search_future(Some(&schema), attributes(), SearchFlags::NONE)
                .await
                .map_err(message)?;
        if !locked.is_empty() {
            return Err("Er ist gesperrt.".into());
        }

        let mut vault = Self::generate();
        libsecret::password_store_future(
            Some(&schema),
            attributes(),
            Some(libsecret::COLLECTION_DEFAULT),
            "Send to PC: Schlüssel für Texte",
            &glib::base64_encode(&vault.secret.to_bytes()),
        )
        .await
        .map_err(message)?;
        vault.persistent = true;
        Ok(vault)
    }

    /// Öffentlicher Schlüssel für die Adresse im QR-Code (Base64url).
    pub fn public_key(&self) -> String {
        glib::base64_encode(self.secret.public_key().as_bytes())
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_")
    }

    pub fn seal(&self, data: &[u8]) -> Option<Vec<u8>> {
        let mut block = u32::try_from(data.len()).ok()?.to_be_bytes().to_vec();
        block.extend_from_slice(data);
        block.resize(block.len().next_multiple_of(PADDING), 0);

        let sender = SecretKey::generate(&mut OsRng);
        let nonce = SalsaBox::generate_nonce(&mut OsRng);
        let encrypted = SalsaBox::new(&self.secret.public_key(), &sender)
            .encrypt(&nonce, block.as_slice())
            .ok()?;
        Some([sender.public_key().as_bytes(), nonce.as_slice(), &encrypted].concat())
    }

    pub fn open(&self, message: &[u8]) -> Option<Vec<u8>> {
        let (sender, rest) = message.split_first_chunk::<KEY_SIZE>()?;
        let (nonce, encrypted) = rest.split_first_chunk::<NONCE_SIZE>()?;
        let block = SalsaBox::new(&PublicKey::from_bytes(*sender), &self.secret)
            .decrypt(nonce.into(), encrypted)
            .ok()?;
        let (length, data) = block.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
        Some(data.get(..length)?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_hides_length() {
        let vault = Vault::generate();
        for text in ["", "geheim", "ä€😀", &"x".repeat(300_000)] {
            let sealed = vault.seal(text.as_bytes()).unwrap();
            assert_eq!(vault.open(&sealed).unwrap(), text.as_bytes());
        }
        assert_eq!(
            vault.seal(b"kurz").unwrap().len(),
            vault.seal(&[b'x'; 200]).unwrap().len()
        );
        assert_ne!(vault.seal(b"a").unwrap(), vault.seal(b"a").unwrap());
    }

    #[test]
    fn rejects_foreign_or_changed_messages() {
        let vault = Vault::generate();
        let mut sealed = vault.seal(b"geheim").unwrap();
        assert!(Vault::generate().open(&sealed).is_none());
        for index in [0, 40, 60, sealed.len() - 1] {
            sealed[index] ^= 1;
            assert!(vault.open(&sealed).is_none(), "{index}");
            sealed[index] ^= 1;
        }
        for length in 0..80 {
            assert!(vault.open(&sealed[..length]).is_none());
        }
    }

    /// Erzeugt mit dem JavaScript aus `text.html` und TweetNaCl.
    #[test]
    fn opens_messages_from_the_web_page() {
        let vault = Vault {
            secret: SecretKey::from_bytes([7; KEY_SIZE]),
            persistent: false,
        };
        let message = glib::base64_decode(include_str!("testdata/message.b64").trim());
        assert_eq!(
            vault.open(&message).unwrap(),
            "Pässwort 😀 \"&=\n2".as_bytes()
        );
    }
}
