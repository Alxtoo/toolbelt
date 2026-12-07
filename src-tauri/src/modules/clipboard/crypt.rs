//! CB-5: clipboard history encrypted at rest.
//! A random 256-bit key per database, wrapped with DPAPI (current user) in `clip_keys`; each content field is
//! AES-256-GCM under a key derived from it, and a keyed HMAC of the content (`mac`) lets duplicates be found without
//! plaintext. One DPAPI call at startup instead of one per row keeps search (in memory, over every row) fast.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection};
use std::collections::HashMap;
use zeroize::Zeroize;

/// DPAPI's optional entropy: another program calling CryptUnprotectData on the blob must know it too.
const ENTROPY: &[u8] = b"Toolbelt clipboard key v1";
const HEADER: usize = 4 + NONCE_LEN;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS clip_keys(
            id INTEGER PRIMARY KEY,
            blob BLOB NOT NULL,          -- DPAPI-protected (current user) 32-byte key
            created_at INTEGER NOT NULL  -- unix ms
         );",
    )
}

struct Key {
    aead: LessSafeKey,
    mac: hmac::Key,
}

/// The keys this Windows account can unwrap; new data uses `current`. Keys that don't unwrap (another account or PC)
/// stay in the table untouched, so moving the database back makes their rows readable again.
pub struct Keys {
    keys: HashMap<u32, Key>,
    current: Option<u32>,
}

impl Keys {
    pub fn none() -> Keys {
        Keys { keys: HashMap::new(), current: None }
    }

    fn from_master(master: &[u8]) -> Key {
        let k = hmac::Key::new(hmac::HMAC_SHA256, master);
        let mut enc = hmac::sign(&k, b"toolbelt clip enc v1").as_ref().to_vec();
        let mut mac = hmac::sign(&k, b"toolbelt clip mac v1").as_ref().to_vec();
        let key = Key { aead: LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &enc).expect("32-byte key")), mac: hmac::Key::new(hmac::HMAC_SHA256, &mac) };
        enc.zeroize();
        mac.zeroize();
        key
    }

    /// Unwraps every stored key; creates one when none unwraps. Errors only if no key is usable.
    pub fn load(conn: &Connection, wrap: &dyn Fn(&[u8]) -> Result<Vec<u8>, String>, unwrap: &dyn Fn(&[u8]) -> Result<Vec<u8>, String>) -> Result<Keys, String> {
        migrate(conn).map_err(|e| e.to_string())?;
        let rows: Vec<(u32, Vec<u8>)> = {
            let mut st = conn.prepare("SELECT id, blob FROM clip_keys ORDER BY id").map_err(|e| e.to_string())?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?;
            r.collect::<Result<_, _>>().map_err(|e| e.to_string())?
        };
        let mut keys = Keys::none();
        let mut failed = 0;
        for (id, blob) in rows {
            match unwrap(&blob) {
                Ok(mut m) if m.len() == 32 => {
                    keys.keys.insert(id, Keys::from_master(&m));
                    keys.current = Some(id);
                    m.zeroize();
                }
                Ok(mut m) => {
                    m.zeroize();
                    failed += 1;
                }
                Err(_) => failed += 1,
            }
        }
        if failed > 0 {
            crate::logln!("clipboard: {failed} encryption key(s) can't be unlocked by this Windows account; their items show as unreadable");
        }
        if keys.current.is_none() {
            let mut m = [0u8; 32];
            SystemRandom::new().fill(&mut m).map_err(|_| "no random numbers".to_string())?;
            let blob = wrap(&m)?;
            conn.execute("INSERT INTO clip_keys(blob, created_at) VALUES (?1, ?2)", params![blob, super::now_ms()]).map_err(|e| e.to_string())?;
            let id = conn.last_insert_rowid() as u32;
            keys.keys.insert(id, Keys::from_master(&m));
            keys.current = Some(id);
            m.zeroize();
        }
        Ok(keys)
    }

    pub fn ready(&self) -> bool {
        self.current.is_some()
    }

    fn cur(&self) -> Result<(u32, &Key), String> {
        let id = self.current.ok_or("Clipboard history encryption isn't available (see the log)")?;
        Ok((id, &self.keys[&id]))
    }

    /// `[key id: u32 LE][nonce: 12][ciphertext + tag]`; `field` is bound as associated data, so a value can't be
    /// moved to another column.
    pub fn seal(&self, field: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let (id, k) = self.cur()?;
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).map_err(|_| "no random numbers".to_string())?;
        let mut out = Vec::with_capacity(HEADER + plain.len() + 16);
        out.extend(id.to_le_bytes());
        out.extend(nonce);
        let mut body = plain.to_vec();
        k.aead.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(field.as_bytes()), &mut body).map_err(|_| "encryption failed".to_string())?;
        out.extend(body);
        Ok(out)
    }

    /// None if the key isn't available here or the data was changed (GCM authentication).
    pub fn open(&self, field: &str, blob: &[u8]) -> Option<Vec<u8>> {
        if blob.len() < HEADER + 16 {
            return None;
        }
        let id = u32::from_le_bytes(blob[..4].try_into().ok()?);
        let k = self.keys.get(&id)?;
        let nonce = Nonce::assume_unique_for_key(blob[4..HEADER].try_into().ok()?);
        let mut body = blob[HEADER..].to_vec();
        let n = k.aead.open_in_place(nonce, Aad::from(field.as_bytes()), &mut body).ok()?.len();
        body.truncate(n);
        Some(body)
    }

    /// Keyed hash of a whole capture (length-prefixed fields), for duplicate checks without plaintext.
    pub fn mac(&self, parts: &[Option<&[u8]>]) -> Result<Vec<u8>, String> {
        let (_, k) = self.cur()?;
        let mut ctx = hmac::Context::with_key(&k.mac);
        for p in parts {
            match p {
                None => ctx.update(&[0]),
                Some(b) => {
                    ctx.update(&[1]);
                    ctx.update(&(b.len() as u64).to_le_bytes());
                    ctx.update(b);
                }
            }
        }
        Ok(ctx.sign().as_ref().to_vec())
    }
}

// ---------- DPAPI ----------

fn blob(b: &[u8]) -> windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
    windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
}

fn take(out: windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB) -> Vec<u8> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe {
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        LocalFree(Some(HLOCAL(out.pbData as _)));
    }
    v
}

/// CryptProtectData, current-user scope, never shows UI.
pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let mut out = CRYPT_INTEGER_BLOB::default();
    let (input, entropy) = (blob(data), blob(ENTROPY));
    unsafe { CryptProtectData(&input, windows::core::w!("Toolbelt clipboard key"), Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
        .map_err(|e| format!("DPAPI protect failed: {}", e.code()))?;
    Ok(take(out))
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let mut out = CRYPT_INTEGER_BLOB::default();
    let (input, entropy) = (blob(data), blob(ENTROPY));
    unsafe { CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
        .map_err(|e| format!("DPAPI unprotect failed: {}", e.code()))?;
    Ok(take(out))
}

#[cfg(test)]
pub fn test_keys(conn: &Connection) -> Keys {
    Keys::load(conn, &protect, &unprotect).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip() {
        let p = protect(b"0123456789abcdef0123456789abcdef").unwrap();
        assert!(!p.windows(32).any(|w| w == b"0123456789abcdef0123456789abcdef"));
        assert_eq!(unprotect(&p).unwrap(), b"0123456789abcdef0123456789abcdef");
        let mut bad = p.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(unprotect(&bad).is_err());
    }

    #[test]
    fn seal_open_and_tamper() {
        let c = Connection::open_in_memory().unwrap();
        let k = test_keys(&c);
        let s = k.seal("text", "secret text é".as_bytes()).unwrap();
        assert!(!s.windows(6).any(|w| w == b"secret"));
        assert_eq!(k.open("text", &s).unwrap(), "secret text é".as_bytes());
        assert_ne!(k.seal("text", b"x").unwrap(), k.seal("text", b"x").unwrap(), "fresh nonce each time");
        assert!(k.open("html", &s).is_none(), "bound to its column");
        let mut t = s.clone();
        t[HEADER] ^= 1;
        assert!(k.open("text", &t).is_none(), "tampered");
        assert!(k.open("text", &s[..10]).is_none(), "truncated");
        assert_eq!(k.open("text", &k.seal("text", b"").unwrap()).unwrap(), b"", "empty text");
        // Same key on reload (unwrapped from the table), so old rows stay readable.
        let again = test_keys(&c);
        assert_eq!(again.open("text", &s).unwrap(), "secret text é".as_bytes());
        assert_eq!(again.mac(&[Some(b"a")]).unwrap(), k.mac(&[Some(b"a")]).unwrap());
        assert_ne!(k.mac(&[Some(b"ab"), None]).unwrap(), k.mac(&[Some(b"a"), Some(b"b")]).unwrap(), "length-prefixed");
    }

    #[test]
    fn unusable_key_is_kept_and_replaced() {
        let c = Connection::open_in_memory().unwrap();
        let first = test_keys(&c);
        let old = first.seal("text", b"from another PC").unwrap();
        // Another account/PC: the stored key doesn't unwrap. A new key is added, the old blob stays.
        let other = Keys::load(&c, &protect, &|_| Err("nope".into())).unwrap();
        assert!(other.ready());
        assert!(other.open("text", &old).is_none(), "old rows unreadable, not misread");
        let n: i64 = c.query_row("SELECT count(*) FROM clip_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "the old key is never overwritten");
        // Back on the original account both unwrap; the newest is current.
        let both = test_keys(&c);
        assert_eq!(both.open("text", &old).unwrap(), b"from another PC");
        // DPAPI unusable altogether: no key, nothing can be sealed.
        let c2 = Connection::open_in_memory().unwrap();
        assert!(Keys::load(&c2, &|_| Err("no dpapi".into()), &unprotect).is_err());
        assert!(Keys::none().seal("text", b"x").is_err());
    }
}
