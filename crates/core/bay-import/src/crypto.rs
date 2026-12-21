//! Shared CBC decryption (using `cbc`) and PBKDF2 key derivation (using `pbkdf2`).

use aes::Aes128;
use aes::cipher::block_padding::{NoPadding, Pkcs7};
use aes::cipher::{BlockCipherDecrypt, BlockModeDecrypt, KeyIvInit};
use sha1::Sha1;
use sha2::Sha256;
use zeroize::Zeroizing;

/// A `v10` value decrypted with a 16-byte key; `None` when it isn't one, the key is wrong length, or padding fails.
pub fn decrypt_cbc(value: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    cbc(value.strip_prefix(b"v10")?, key)
}

/// AES-128-CBC with an IV of sixteen spaces and PKCS#7 padding, as Chromium seals on macOS and Linux.
pub fn cbc(body: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    cbc_decrypt_pkcs7::<Aes128>(body, key, &[b' '; 16])
}

/// CBC decryption with strict PKCS#7 unpadding.
pub(crate) fn cbc_decrypt_pkcs7<C>(body: &[u8], key: &[u8], iv: &[u8]) -> Option<Vec<u8>>
where
    C: BlockCipherDecrypt,
    cbc::Decryptor<C>: KeyIvInit + BlockModeDecrypt,
{
    let mut buf = body.to_vec();
    let len = cbc::Decryptor::<C>::new_from_slices(key, iv)
        .ok()?
        .decrypt_padded::<Pkcs7>(&mut buf)
        .ok()?
        .len();
    buf.truncate(len);
    Some(buf)
}

/// CBC decryption with lenient PKCS#7 unpadding (NSS key4.db entries aren't always padded).
pub(crate) fn cbc_decrypt_lenient<C>(body: &[u8], key: &[u8], iv: &[u8]) -> Option<Vec<u8>>
where
    C: BlockCipherDecrypt,
    cbc::Decryptor<C>: KeyIvInit + BlockModeDecrypt,
{
    let mut buf = body.to_vec();
    cbc::Decryptor::<C>::new_from_slices(key, iv)
        .ok()?
        .decrypt_padded::<NoPadding>(&mut buf)
        .ok()?;
    let block = iv.len();
    if let Some(&pad) = buf.last() {
        let p = pad as usize;
        if p > 0 && p <= block && p <= buf.len() && buf[buf.len() - p..].iter().all(|&b| b == pad) {
            buf.truncate(buf.len() - p);
        }
    }
    Some(buf)
}

pub(crate) fn pbkdf2_sha1(password: &[u8], salt: &[u8], rounds: u32, len: usize) -> crate::Plain {
    let mut out = Zeroizing::new(vec![0u8; len]);
    pbkdf2::pbkdf2_hmac::<Sha1>(password, salt, rounds, &mut out);
    out
}

pub(crate) fn pbkdf2_sha256(password: &[u8], salt: &[u8], rounds: u32, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, rounds, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockModeEncrypt;

    fn encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let mut buf = vec![0u8; plain.len() + 16];
        buf[..plain.len()].copy_from_slice(plain);
        let ct = cbc::Encryptor::<Aes128>::new(key.into(), (&[b' '; 16]).into())
            .encrypt_padded::<Pkcs7>(&mut buf, plain.len())
            .unwrap();
        [b"v10".as_slice(), ct].concat()
    }

    #[test]
    fn v10_values_open_with_their_key_only() {
        let key = [7u8; 16];
        let sealed = encrypt(b"correct horse battery", &key);
        assert_eq!(
            decrypt_cbc(&sealed, &key).as_deref(),
            Some(&b"correct horse battery"[..])
        );
        assert_eq!(decrypt_cbc(&sealed[1..], &key), None);
        assert_eq!(decrypt_cbc(&sealed, &[7u8; 15]), None);
        assert_eq!(decrypt_cbc(b"v10", &key), None);
    }
}
