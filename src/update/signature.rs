use super::{Failure, Result};
use windows::Win32::Security::Cryptography::*;

fn decode<const N: usize>(hex: &str) -> Result<[u8; N]> {
    if !hex.is_ascii() || hex.len() != 2 * N {
        return Err(Failure::Invalid);
    }
    let mut bytes = [0; N];
    for (i, out) in bytes.iter_mut().enumerate() {
        *out = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| Failure::Invalid)?;
    }
    Ok(bytes)
}

fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) }
        .ok()
        .map_err(|_| Failure::Invalid)?;
    Ok(digest)
}

pub(super) fn matches(data: &[u8], expected: &str) -> Result<()> {
    if sha256(data)? == decode::<32>(expected)? {
        Ok(())
    } else {
        Err(Failure::Invalid)
    }
}

// P-256 / SHA-256。署名対象はJSONを再構築せず、配布されたpayloadのUTF-8をそのまま使う。
pub(super) fn verify(payload: &str, sig: &str) -> Result<()> {
    let public = decode::<72>(include_str!("../../assets/update-key.hex").trim())?;
    let signature = decode::<64>(sig)?;
    let digest = sha256(payload.as_bytes())?;
    unsafe {
        let mut key = BCRYPT_KEY_HANDLE::default();
        BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut key,
            &public,
            0,
        )
        .ok()
        .map_err(|_| Failure::Invalid)?;
        let status = BCryptVerifySignature(key, None, &digest, &signature, BCRYPT_FLAGS(0));
        let _ = BCryptDestroyKey(key);
        status.ok().map_err(|_| Failure::Invalid)
    }
}
