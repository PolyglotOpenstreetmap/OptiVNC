//! Security type 30: the user name and password login of macOS Screen
//! Sharing, also offered by wayvnc.
//!
//! A Diffie-Hellman exchange gives a key that encrypts the login only. The
//! server is not authenticated and the session that follows is not encrypted,
//! so this type never satisfies `TlsPolicy::Require`.

use aes::Aes128;
use aes::cipher::{BlockCipherEncrypt, KeyInit};
use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::{BoxedUint, Odd, Resize};
use md5::{Digest, Md5};
use rand::RngExt;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{Result, VncError};

const FIELD_LEN: usize = 64;
/// macOS uses 128 bytes, wayvnc 256; anything far off is not a real server.
const KEY_LEN: std::ops::RangeInclusive<usize> = 64..=1024;

struct Exchange {
    params: BoxedMontyParams,
    len: usize,
}

impl Exchange {
    fn new(prime: &[u8]) -> Option<Self> {
        let prime = Option::from(Odd::new(BoxedUint::from_be_slice_vartime(prime)))
            .filter(|p: &Odd<BoxedUint>| p.as_ref() > &BoxedUint::from(3u8))?;
        Some(Self {
            len: prime.as_ref().bit_width().div_ceil(8) as usize,
            params: BoxedMontyParams::new(prime),
        })
    }

    /// `base ^ exponent mod prime`, big-endian and `width` bytes long.
    fn power(&self, base: &[u8], exponent: &[u8], width: usize) -> Vec<u8> {
        let modulus = self.params.modulus().as_nz_ref();
        let base = BoxedUint::from_be_slice_vartime(base).rem_vartime(modulus);
        let base = base.resize(self.params.bits_precision());
        let raised = BoxedMontyForm::new(base, &self.params)
            .pow(&BoxedUint::from_be_slice_vartime(exponent))
            .retrieve()
            .to_be_bytes();
        // The value fits the prime, so only zeros are cut or added.
        let digits = &raised[raised.len().saturating_sub(self.len.min(width))..];
        let mut out = vec![0; width - digits.len()];
        out.extend_from_slice(digits);
        out
    }
}

/// `text`, a zero byte, and random bytes up to the length of the field.
fn field(what: &str, text: &str) -> Result<[u8; FIELD_LEN]> {
    let text = text.as_bytes();
    if text.len() >= FIELD_LEN {
        return Err(VncError::AuthFailed(format!("the {what} is too long")));
    }
    let mut out = [0u8; FIELD_LEN];
    rand::rng().fill(&mut out[..]);
    out[..text.len()].copy_from_slice(text);
    out[text.len()] = 0;
    Ok(out)
}

/// Run the login; the server's SecurityResult comes next.
pub async fn login(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
    username: Option<&str>,
    password: &str,
) -> Result<()> {
    let username = username
        .filter(|name| !name.is_empty())
        .ok_or_else(|| VncError::AuthFailed("a user name is required".into()))?;
    let generator = reader.read_u16().await?;
    let len = reader.read_u16().await? as usize;
    if !KEY_LEN.contains(&len) {
        return Err(VncError::Protocol(format!("login key has {len} bytes")));
    }
    let mut prime = vec![0; len];
    reader.read_exact(&mut prime).await?;
    let mut theirs = vec![0; len];
    reader.read_exact(&mut theirs).await?;

    let exchange =
        Exchange::new(&prime).ok_or_else(|| VncError::Protocol("invalid login key".into()))?;
    let (sealed, ours) = {
        let mut secret = vec![0u8; len];
        rand::rng().fill(&mut secret[..]);
        let ours = exchange.power(&generator.to_be_bytes(), &secret, len);
        let shared = exchange.power(&theirs, &secret, len);
        // Zero, one and minus one (whose square is one) would make the key
        // known to everyone listening.
        let trivial = |n: &[u8]| n[..len - 1].iter().all(|b| *b == 0) && n[len - 1] < 2;
        if trivial(&shared) || trivial(&exchange.power(&shared, &[2], len)) {
            return Err(VncError::Protocol("invalid login key".into()));
        }
        let mut plain = [field("user name", username)?, field("password", password)?].concat();
        let cipher = Aes128::new(&Md5::digest(&shared));
        for block in plain.chunks_exact_mut(16) {
            cipher.encrypt_block(block.try_into().expect("16-byte block"));
        }
        (plain, ours)
    };
    writer.write_all(&sealed).await?;
    writer.write_all(&ours).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockCipherDecrypt;

    /// 2^521 - 1, a prime with an odd bit length.
    fn prime() -> Vec<u8> {
        let mut p = vec![0xff; 66];
        p[0] = 1;
        p
    }

    #[tokio::test]
    async fn the_server_can_read_the_login() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let (mut r, mut w) = tokio::io::split(&mut client);
        let exchange = Exchange::new(&prime()).unwrap();
        let secret = [0x5a; 60];
        let serve = async {
            server.write_u16(3).await.unwrap();
            server.write_u16(66).await.unwrap();
            server.write_all(&prime()).await.unwrap();
            let public = exchange.power(&[3], &secret, 66);
            server.write_all(&public).await.unwrap();
            let mut sealed = [0u8; 128];
            server.read_exact(&mut sealed).await.unwrap();
            let mut theirs = [0u8; 66];
            server.read_exact(&mut theirs).await.unwrap();
            let cipher = Aes128::new(&Md5::digest(exchange.power(&theirs, &secret, 66)));
            for block in sealed.chunks_exact_mut(16) {
                cipher.decrypt_block(block.try_into().unwrap());
            }
            sealed
        };
        let (sent, got) = tokio::join!(login(&mut r, &mut w, Some("ann"), "pässword"), serve);
        sent.unwrap();
        assert!(got[..64].starts_with(b"ann\0"));
        assert!(got[64..].starts_with("pässword\0".as_bytes()));
    }

    #[test]
    fn powers_match_known_values() {
        let small = Exchange::new(&[101]).unwrap();
        assert_eq!(small.power(&[2], &[10], 2), [0, 14]); // 1024 mod 101
        assert_eq!(small.power(&[0], &[10], 2), [0, 0]);
        assert!(Exchange::new(&[100]).is_none());
        assert!(Exchange::new(&[0]).is_none());
    }

    #[tokio::test]
    async fn a_key_anyone_can_guess_is_refused() {
        // Minus one gives one or minus one, whatever our secret is.
        let mut theirs = prime();
        *theirs.last_mut().unwrap() -= 1;
        for _ in 0..8 {
            let (mut client, mut server) = tokio::io::duplex(4096);
            let hello = [&[0, 2, 0, 66][..], &prime(), &theirs].concat();
            server.write_all(&hello).await.unwrap();
            let (mut r, mut w) = tokio::io::split(&mut client);
            let result = login(&mut r, &mut w, Some("me"), "secret").await;
            assert!(matches!(result, Err(VncError::Protocol(_))));
        }
    }
}
