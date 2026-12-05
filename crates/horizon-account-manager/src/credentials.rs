use crate::ely::{Error, client_id};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

#[derive(Serialize, Deserialize)]
pub(super) struct Credentials {
    #[serde(with = "crate::uuid")]
    pub uuid: u128,
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
}

impl Drop for Credentials {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

pub(super) fn seal(value: &Credentials) -> Result<serde_json::Value, Error> {
    let clear = Zeroizing::new(serde_json::to_vec(value).map_err(|_| Error::Storage)?);
    let blob = dpapi(&clear, true).ok_or(Error::Storage)?;
    Ok(serde_json::json!({"version": 1, "dpapi": STANDARD.encode(&blob)}))
}

pub(super) fn open(uuid: u128, block: &serde_json::Value) -> Result<Credentials, Error> {
    open_for(uuid, client_id()?, block)
}

pub(super) fn open_for(
    uuid: u128,
    id: &str,
    block: &serde_json::Value,
) -> Result<Credentials, Error> {
    let read = || {
        if block.get("version")?.as_u64()? != 1 {
            return None;
        }
        let bytes = STANDARD.decode(block.get("dpapi")?.as_str()?).ok()?;
        let clear = dpapi(&bytes, false)?;
        let credentials: Credentials = serde_json::from_slice(&clear).ok()?;
        (credentials.uuid == uuid
            && credentials.client_id == id
            && !credentials.access_token.is_empty()
            && !credentials.refresh_token.is_empty()
            && credentials.expires_at > 0)
            .then_some(credentials)
    };
    read().ok_or(Error::SignInAgain)
}

#[cfg(not(windows))]
fn dpapi(_: &[u8], _: bool) -> Option<Zeroizing<Vec<u8>>> {
    None
}

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool) -> Option<Zeroizing<Vec<u8>>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().ok()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: DPAPI reads the input while its slice is live and allocates the output.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if output.pbData.is_null() {
        return None;
    }
    // SAFETY: the returned buffer has cbData initialized bytes and is freed once.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = (ok != 0).then(|| Zeroizing::new(bytes.to_vec()));
        bytes.zeroize();
        LocalFree(output.pbData.cast());
        result
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn windows_user_dpapi_round_trips_and_rejects_a_damaged_block() {
        let secret = b"private-test-value";
        let encrypted = dpapi(secret, true).unwrap();
        assert!(!encrypted.windows(secret.len()).any(|part| part == secret));
        assert_eq!(dpapi(&encrypted, false).unwrap().as_slice(), secret);
        assert!(dpapi(b"corrupt", false).is_none());
        let record = Credentials {
            uuid: 1,
            client_id: "public".into(),
            access_token: "private-test-value".into(),
            refresh_token: "private-refresh-value".into(),
            expires_at: 9000,
        };
        let envelope = seal(&record).unwrap();
        let json = envelope.to_string();
        assert!(!json.contains("private-test-value") && !json.contains("private-refresh-value"));
        let credentials = open_for(1, "public", &envelope).unwrap();
        assert_eq!(credentials.refresh_token, "private-refresh-value");
        assert!(matches!(
            open_for(2, "public", &envelope),
            Err(Error::SignInAgain)
        ));
        assert!(matches!(
            open_for(1, "different-id", &envelope),
            Err(Error::SignInAgain)
        ));
    }
}
