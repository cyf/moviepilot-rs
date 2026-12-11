//! CookieCloud's CryptoJS/OpenSSL AES-256-CBC envelope and EVP_BytesToKey.
use super::{failure, CookieCloudCredentials};
use crate::Result;
use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, KeyIvInit};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use md5::{Digest, Md5};
use serde_json::Value;

pub(super) fn decrypt(bytes: &[u8], credentials: &CookieCloudCredentials) -> Result<Value> {
    let response: Value =
        serde_json::from_slice(bytes).map_err(|_| failure("cookiecloud_response"))?;
    let encrypted = response["encrypted"]
        .as_str()
        .ok_or_else(|| failure("cookiecloud_decrypt"))?;
    let mut data = STANDARD
        .decode(encrypted)
        .map_err(|_| failure("cookiecloud_decrypt"))?;
    if data.len() < 32 || &data[..8] != b"Salted__" || (data.len() - 16) % 16 != 0 {
        return Err(failure("cookiecloud_decrypt"));
    }
    let passphrase = hex::encode(Md5::digest(
        format!("{}-{}", credentials.key, credentials.password).as_bytes(),
    ));
    let mut derived = Vec::with_capacity(48);
    let mut previous = Vec::new();
    while derived.len() < 48 {
        let mut hash = Md5::new();
        hash.update(&previous);
        hash.update(&passphrase.as_bytes()[..16]);
        hash.update(&data[8..16]);
        previous = hash.finalize().to_vec();
        derived.extend_from_slice(&previous);
    }
    let decrypted =
        cbc::Decryptor::<aes::Aes256>::new_from_slices(&derived[..32], &derived[32..48])
            .map_err(|_| failure("cookiecloud_decrypt"))?
            .decrypt_padded::<Pkcs7>(&mut data[16..])
            .map_err(|_| failure("cookiecloud_decrypt"))?;
    serde_json::from_slice(decrypted).map_err(|_| failure("cookiecloud_decrypt"))
}
