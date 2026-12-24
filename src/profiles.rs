use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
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
fn store() -> &'static Mutex<BTreeMap<String, Value>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, Value>>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(
            path()
                .and_then(|p| std::fs::read(p).ok())
                .filter(|b| b.len() <= 1024 * 1024)
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default(),
        )
    })
}
pub fn get(key: &str) -> (Option<String>, f32) {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    let v = s.get(key).unwrap_or(&Value::Null);
    (
        v["alias"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        v["sensitivity"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .unwrap_or(0.2) as f32,
    )
}
pub fn update(key: &str, alias: Option<&str>, gain: Option<f32>) -> Result<(), String> {
    // Serialize writers, but do not block audio-thread profile reads on filesystem I/O.
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().map_err(|_| "Configuración no disponible")?;
    let mut s = store()
        .lock()
        .map_err(|_| "Configuración no disponible")?
        .clone();
    let old = s.get(key).cloned().unwrap_or_else(|| json!({}));
    let mut next = old.clone();
    if let Some(a) = alias {
        next["alias"] = json!(a);
    }
    if let Some(g) = gain {
        next["sensitivity"] = json!(g);
    }
    if next == old {
        return Ok(());
    }
    if !s.contains_key(key) && s.len() >= 256 {
        return Err("Demasiados perfiles".into());
    }
    s.insert(key.into(), next);
    let write = (|| {
        let p = path().ok_or("Configuración local no disponible")?;
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&s).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    })();
    write?;
    *store().lock().map_err(|_| "Configuración no disponible")? = s;
    Ok(())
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
