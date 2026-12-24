use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
use std::sync::{Arc, Mutex};

pub const LIMIT: usize = 128 * 1024;
pub type Feed = Arc<Mutex<Vec<u8>>>;
type H = Hmac<Sha256>;

fn mac(key: &[u8], data: &[u8]) -> H {
    let mut h = <H as Mac>::new_from_slice(key).expect("HMAC key");
    h.update(data);
    h
}
fn key(master: &[u8; 32]) -> [u8; 32] {
    mac(master, b"karaoke-media-v1")
        .finalize()
        .into_bytes()
        .into()
}
pub fn response(path: &str, master: &[u8; 32], feed: &Feed) -> Option<Vec<u8>> {
    let (challenge, tag) = path.strip_prefix("/media/")?.split_once('/')?;
    if challenge.len() != 32 || tag.len() != 64 {
        return None;
    }
    let challenge = hex::decode(challenge).ok()?;
    let tag = hex::decode(tag).ok()?;
    let key = key(master);
    mac(&key, &challenge).verify_slice(&tag).ok()?;
    let data = feed.lock().ok()?.clone();
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let c = Aes256Gcm::new_from_slice(&key).ok()?;
    let encrypted = c
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &data,
                aad: &challenge,
            },
        )
        .ok()?;
    let mut out = nonce.to_vec();
    out.extend(encrypted);
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_media() {
        let secret = [3; 32];
        let challenge = [4; 16];
        let key = key(&secret);
        let tag = mac(&key, &challenge).finalize().into_bytes();
        let path = format!("/media/{}/{}", hex::encode(challenge), hex::encode(tag));
        let feed = Arc::new(Mutex::new(b"{\"title\":\"song\"}".to_vec()));
        let out = response(&path, &secret, &feed).unwrap();
        let c = Aes256Gcm::new_from_slice(&key).unwrap();
        assert_eq!(
            c.decrypt(
                Nonce::from_slice(&out[..12]),
                Payload {
                    msg: &out[12..],
                    aad: &challenge
                }
            )
            .unwrap(),
            *feed.lock().unwrap()
        );
        assert!(response(&path, &[2; 32], &feed).is_none());
        assert!(response("/media/invalid", &secret, &feed).is_none());
        assert!(c
            .decrypt(
                Nonce::from_slice(&out[..12]),
                Payload {
                    msg: &out[12..],
                    aad: &[5; 16]
                }
            )
            .is_err());
    }
}
