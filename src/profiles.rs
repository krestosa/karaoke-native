use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Read,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

#[derive(Clone)]
pub struct Identity {
    pub key: String,
    pub name: String,
}
pub fn phone(data: &[u8]) -> Option<Identity> {
    let v: Value = serde_json::from_slice(data).ok()?;
    let id = v["id"].as_str()?;
    let name = v["name"].as_str()?.trim();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || name.is_empty()
        || name.len() > 160
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(Identity {
        key: format!("android:{}", id.to_ascii_lowercase()),
        name: name.into(),
    })
}
// A signed profile is identified by possession of its private key, not a claimed UUID.
pub(crate) fn proof_message(
    key: &[u8; 32],
    hello: &[u8; 8],
    challenge: &[u8; 8],
    id: &str,
    name: &str,
) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut message = b"Karaoke/device/v1\0".to_vec();
    message.extend(Sha256::digest(key));
    message.extend(hello);
    message.extend(challenge);
    message.extend(id.as_bytes());
    message.extend(name.as_bytes());
    message
}
pub fn authenticated_phone(
    data: &[u8],
    key: &[u8; 32],
    hello: &[u8; 8],
    challenge: &[u8; 8],
) -> Option<Identity> {
    use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
    use sha2::{Digest, Sha256};
    let legacy = phone(data)?;
    let value: Value = serde_json::from_slice(data).ok()?;
    if value.get("pk").is_none() && value.get("sig").is_none() {
        return Some(legacy);
    }
    let public = value["pk"].as_str()?;
    let sig = value["sig"].as_str()?;
    if public.len() != 130 || !(16..=144).contains(&sig.len()) {
        return None;
    }
    let public = hex::decode(public).ok()?;
    if public.first() != Some(&4) {
        return None;
    }
    let verify = VerifyingKey::from_sec1_bytes(&public).ok()?;
    let sig = Signature::from_der(&hex::decode(sig).ok()?).ok()?;
    let message = proof_message(
        key,
        hello,
        challenge,
        value["id"].as_str()?,
        value["name"].as_str()?,
    );
    verify.verify(&message, &sig).ok()?;
    Some(Identity {
        key: format!("android-key:{}", hex::encode(Sha256::digest(&public))),
        name: legacy.name,
    })
}
fn path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Karaoke")
            .join("devices.json"),
    )
}
const PROFILE_LIMIT: u64 = 1024 * 1024;
#[cfg(test)]
fn decode_profiles(bytes: &[u8]) -> BTreeMap<String, Value> {
    parse_profiles(bytes).unwrap_or_default()
}
fn parse_profiles(bytes: &[u8]) -> Result<BTreeMap<String, Value>, String> {
    if bytes.len() as u64 > PROFILE_LIMIT {
        return Err("Configuración demasiado grande; se conservó el archivo original".into());
    }
    let mut profiles = serde_json::from_slice::<BTreeMap<String, Value>>(bytes)
        .map_err(|_| "Configuración dañada; se conservó el archivo original")?;
    profiles.retain(|key, value| !key.is_empty() && key.len() <= 1024 && value.is_object());
    Ok(profiles)
}
fn read_profiles(p: &std::path::Path) -> Result<BTreeMap<String, Value>, String> {
    let file = match std::fs::File::open(p) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("No se pudo leer la configuración: {e}")),
    };
    let mut bytes = Vec::new();
    file.take(PROFILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    parse_profiles(&bytes)
}
fn load_profiles() -> BTreeMap<String, Value> {
    path()
        .and_then(|p| read_profiles(&p).ok())
        .unwrap_or_default()
}
struct ProfileStore {
    saved: BTreeMap<String, Value>,
    pending: BTreeMap<String, (Option<f32>, Option<f32>)>,
}
fn store() -> &'static Mutex<ProfileStore> {
    static STORE: OnceLock<Mutex<ProfileStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(ProfileStore {
            saved: load_profiles(),
            pending: BTreeMap::new(),
        })
    })
}
pub fn get(key: &str) -> (Option<String>, f32) {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    let v = s.saved.get(key).unwrap_or(&Value::Null);
    (
        v["alias"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        s.pending.get(key).and_then(|p| p.0).unwrap_or_else(|| {
            v["sensitivity"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .unwrap_or(0.2) as f32
        }),
    )
}
pub fn volume(key: &str) -> f32 {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.pending.get(key).and_then(|p| p.1).unwrap_or_else(|| {
        s.saved
            .get(key)
            .and_then(|v| v["volume"].as_f64())
            .filter(|n| (0.0..=1.0).contains(n))
            .unwrap_or(1.) as f32
    })
}
pub fn stage_gain(key: &str, gain: f32) -> Result<(), String> {
    stage(key, Some(gain), None)
}
pub fn stage_volume(key: &str, volume: f32) -> Result<(), String> {
    stage(key, None, Some(volume))
}
fn stage(key: &str, gain: Option<f32>, volume: Option<f32>) -> Result<(), String> {
    let mut s = store().lock().map_err(|_| "Configuración no disponible")?;
    if !s.pending.contains_key(key) && s.pending.len() >= 256 {
        return Err("Demasiados perfiles".into());
    }
    let p = s.pending.entry(key.into()).or_default();
    if gain.is_some() {
        p.0 = gain;
    }
    if volume.is_some() {
        p.1 = volume;
    }
    Ok(())
}
pub fn flush() -> Result<(), String> {
    update_many(&[])
}
pub fn update(key: &str, alias: Option<&str>, gain: Option<f32>) -> Result<(), String> {
    update_many(&[(key, alias, gain, None)])
}
pub fn update_selection(input: &str, output: &str) -> Result<(), String> {
    update_many(&[
        ("selection:input", Some(input), None, None),
        ("selection:output", Some(output), None, None),
    ])
}
type Change<'a> = (&'a str, Option<&'a str>, Option<f32>, Option<f32>);
fn update_many(changes: &[Change<'_>]) -> Result<(), String> {
    // Serialize writers, but do not block audio-thread profile reads on filesystem I/O.
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().map_err(|_| "Configuración no disponible")?;
    let pending = store()
        .lock()
        .map_err(|_| "Configuración no disponible")?
        .pending
        .clone();
    if changes.is_empty() && pending.is_empty() {
        return Ok(());
    }
    let p = path().ok_or("Configuración local no disponible")?;
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    // A separate lock file stays stable while the JSON itself is replaced.
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(p.with_extension("lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    // Merge with the latest committed disk state, not an earlier process's snapshot.
    let mut s = read_profiles(&p)?;
    let mut changed = false;
    for (key, alias, gain, volume) in pending
        .iter()
        .map(|(k, (g, v))| (k.as_str(), None, *g, *v))
        .chain(changes.iter().copied())
    {
        let old = s.get(key).cloned().unwrap_or_else(|| json!({}));
        let mut next = old.clone();
        if let Some(a) = alias {
            next["alias"] = json!(a);
        }
        if let Some(g) = gain {
            next["sensitivity"] = json!(g);
        }
        if let Some(v) = volume {
            next["volume"] = json!(v);
        }
        if next == old {
            continue;
        }
        if !s.contains_key(key) && s.len() >= 256 {
            return Err("Demasiados perfiles".into());
        }
        s.insert(key.into(), next);
        changed = true;
    }
    if changed {
        let write = (|| {
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            let bytes = serde_json::to_vec(&s).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > PROFILE_LIMIT {
                return Err("Configuración demasiado grande".into());
            }
            std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
            let result = std::fs::rename(&tmp, &p).map_err(|e| e.to_string());
            if result.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            result
        })();
        write?;
    }
    let mut cache = store().lock().map_err(|_| "Configuración no disponible")?;
    cache.saved = s;
    // A newer gain staged while I/O was in progress must survive this flush.
    for (key, gain) in pending {
        if cache.pending.get(&key) == Some(&gain) {
            cache.pending.remove(&key);
        }
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn corrupt_profile_entries_do_not_poison_valid_profiles() {
    let map = decode_profiles(
        br#"{"bad":7,"array":[],"null":null,"ok":{"alias":"USB","sensitivity":0.5}}"#,
    );
    assert_eq!(map.len(), 1);
    assert_eq!(map["ok"]["alias"], "USB");
    assert!(decode_profiles(b"invalid").is_empty());
    assert!(decode_profiles(&vec![b' '; PROFILE_LIMIT as usize + 1]).is_empty());
}
#[cfg(test)]
#[test]
fn signed_device_proof_is_bound_to_session_and_identity() {
    use p256::ecdsa::{signature::Signer, Signature, SigningKey};
    let signing = SigningKey::from_bytes((&[7u8; 32]).into()).unwrap();
    let id = "12345678-1234-1234-1234-123456789abc";
    let name = "QA phone";
    let key = [11; 32];
    let hello = [12; 8];
    let challenge = [13; 8];
    let message = proof_message(&key, &hello, &challenge, id, name);
    let signature: Signature = signing.sign(&message);
    let public = signing.verifying_key().to_sec1_point(false);
    let mut value = json!({"id":id,"name":name,"pk":hex::encode(public.as_bytes()),"sig":hex::encode(signature.to_der().as_bytes())});
    let auth = |v: &Value, k: &[u8; 32], h: &[u8; 8], c: &[u8; 8]| {
        authenticated_phone(v.to_string().as_bytes(), k, h, c)
    };
    let verified = auth(&value, &key, &hello, &challenge).unwrap();
    assert!(verified.key.starts_with("android-key:"));
    assert_eq!(verified.name, name);
    assert!(auth(&value, &[14; 32], &hello, &challenge).is_none());
    assert!(auth(&value, &key, &[14; 8], &challenge).is_none());
    assert!(auth(&value, &key, &hello, &[14; 8]).is_none());
    value["name"] = json!("Other");
    assert!(auth(&value, &key, &hello, &challenge).is_none());
    value["name"] = json!(name);
    value["id"] = json!("12345678-1234-1234-1234-123456789abd");
    assert!(auth(&value, &key, &hello, &challenge).is_none());
    value["id"] = json!(id);
    value.as_object_mut().unwrap().remove("sig");
    assert!(auth(&value, &key, &hello, &challenge).is_none());
    value.as_object_mut().unwrap().remove("pk");
    assert!(auth(&value, &key, &hello, &challenge)
        .unwrap()
        .key
        .starts_with("android:"));
}
#[cfg(test)]
#[test]
fn java_device_proof_interoperates() {
    // Public test vector produced by tests/DeviceProofTest.java (JDK 17).
    let value = json!({"id":"12345678-1234-1234-1234-123456789abc","name":"QA phone","pk":"0477261bbe43deb2ddf99861aed106fd451645774fb3bd64a5e638493d8eeaf817e0c8a65d6f87884e80f3e076cb1e4b5719bac22792a089a561b3a46ac701208d","sig":"3046022100a772222d29b9c4edbab68706658c074ac6f724f04fabab6507cfeb69274acb88022100b42785a1c92946b1a4ea94a069bf3089255212ad6cde8d75596617d52efae030"});
    assert!(
        authenticated_phone(value.to_string().as_bytes(), &[11; 32], &[12; 8], &[13; 8])
            .unwrap()
            .key
            .starts_with("android-key:")
    );
    assert!(
        authenticated_phone(value.to_string().as_bytes(), &[11; 32], &[12; 8], &[14; 8]).is_none()
    );
}
#[cfg(test)]
#[test]
fn phone_identity_bounds() {
    assert!(
        phone(br#"{"id":"12345678-1234-1234-1234-123456789abc","name":"Samsung Galaxy"}"#)
            .is_some()
    );
    assert!(phone(br#"{"id":"bad","name":"Samsung"}"#).is_none());
    assert!(phone(br#"{"id":"12345678-1234-1234-1234-123456789abc","name":""}"#).is_none());
}
