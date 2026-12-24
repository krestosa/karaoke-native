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
fn path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Karaoke")
            .join("devices.json"),
    )
}
const PROFILE_LIMIT: u64 = 1024 * 1024;
fn decode_profiles(bytes: &[u8]) -> BTreeMap<String, Value> {
    if bytes.len() as u64 > PROFILE_LIMIT {
        return BTreeMap::new();
    }
    let mut profiles = serde_json::from_slice::<BTreeMap<String, Value>>(bytes).unwrap_or_default();
    profiles.retain(|key, value| !key.is_empty() && key.len() <= 1024 && value.is_object());
    profiles
}
fn load_profiles() -> BTreeMap<String, Value> {
    let Some(file) = path().and_then(|p| std::fs::File::open(p).ok()) else {
        return BTreeMap::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(PROFILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return BTreeMap::new();
    }
    decode_profiles(&bytes)
}
struct ProfileStore {
    saved: BTreeMap<String, Value>,
    pending: BTreeMap<String, f32>,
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
        s.pending.get(key).copied().unwrap_or_else(|| {
            v["sensitivity"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .unwrap_or(0.2) as f32
        }),
    )
}
pub fn stage_gain(key: &str, gain: f32) -> Result<(), String> {
    let mut s = store().lock().map_err(|_| "Configuración no disponible")?;
    if !s.pending.contains_key(key) && s.pending.len() >= 256 {
        return Err("Demasiados perfiles".into());
    }
    s.pending.insert(key.into(), gain);
    Ok(())
}
pub fn flush() -> Result<(), String> {
    update_many(&[])
}
pub fn update(key: &str, alias: Option<&str>, gain: Option<f32>) -> Result<(), String> {
    update_many(&[(key, alias, gain)])
}
pub fn update_selection(input: &str, output: &str) -> Result<(), String> {
    update_many(&[
        ("selection:input", Some(input), None),
        ("selection:output", Some(output), None),
    ])
}
fn update_many(changes: &[(&str, Option<&str>, Option<f32>)]) -> Result<(), String> {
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
    let mut s = load_profiles();
    let mut changed = false;
    for (key, alias, gain) in pending
        .iter()
        .map(|(k, g)| (k.as_str(), None, Some(*g)))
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
fn phone_identity_bounds() {
    assert!(
        phone(br#"{"id":"12345678-1234-1234-1234-123456789abc","name":"Samsung Galaxy"}"#)
            .is_some()
    );
    assert!(phone(br#"{"id":"bad","name":"Samsung"}"#).is_none());
    assert!(phone(br#"{"id":"12345678-1234-1234-1234-123456789abc","name":""}"#).is_none());
}
