use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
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
    let mut fields = path.strip_prefix("/media/")?.split('/');
    let challenge = fields.next()?;
    let second = fields.next()?;
    let (known, tag) = match fields.next() {
        Some(tag) => (Some(second), tag),
        None => (None, second),
    };
    if fields.next().is_some()
        || challenge.len() != 32
        || tag.len() != 64
        || known.is_some_and(|v| v.len() != 64)
    {
        return None;
    }
    let challenge = hex::decode(challenge).ok()?;
    let tag = hex::decode(tag).ok()?;
    let key = key(master);
    let known = known.map(hex::decode).transpose().ok()?;
    let mut proof = mac(&key, &challenge);
    if let Some(digest) = &known {
        proof.update(digest);
    }
    proof.verify_slice(&tag).ok()?;
    let data = {
        let feed = feed.lock().ok()?;
        if known
            .as_ref()
            .is_some_and(|d| d.as_slice() == Sha256::digest(&*feed).as_slice())
        {
            Vec::new()
        } else {
            feed.clone()
        }
    };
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
    fn conditional_media_authenticates_digest_and_skips_unchanged() {
        let secret = [3; 32];
        let challenge = [4; 16];
        let key = key(&secret);
        let feed = Arc::new(Mutex::new(b"{\"title\":\"song\"}".to_vec()));
        let digest = Sha256::digest(&*feed.lock().unwrap());
        let mut proof = mac(&key, &challenge);
        proof.update(&digest);
        let tag = proof.finalize().into_bytes();
        let path = format!(
            "/media/{}/{}/{}",
            hex::encode(challenge),
            hex::encode(digest),
            hex::encode(tag)
        );
        let out = response(&path, &secret, &feed).unwrap();
        assert_eq!(out.len(), 28);
        let c = Aes256Gcm::new_from_slice(&key).unwrap();
        assert!(c
            .decrypt(
                Nonce::from_slice(&out[..12]),
                Payload {
                    msg: &out[12..],
                    aad: &challenge
                }
            )
            .unwrap()
            .is_empty());
        *feed.lock().unwrap() = b"{}".to_vec();
        assert_eq!(response(&path, &secret, &feed).unwrap().len(), 30);
        let invalid = path.replace(&hex::encode(digest), &"00".repeat(32));
        assert!(response(&invalid, &secret, &feed).is_none());
    }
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
