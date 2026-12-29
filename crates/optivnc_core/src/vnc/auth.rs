use crate::error::Result;
use des::Des;
use des::cipher::{BlockEncrypt, KeyInit};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tracing::debug;

/// Perform the VNC DES challenge-response. Caller must have already sent the
/// security-type selection byte if required by the protocol version.
pub async fn vnc_challenge(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
    password: &str,
) -> Result<()> {
    let mut challenge = [0u8; 16];
    reader.read_exact(&mut challenge).await?;
    debug!("VNC challenge received");

    // Build 8-byte DES key: pad/truncate password, reverse bits per byte
    let mut key = [0u8; 8];
    let pwd = password.as_bytes();
    for (i, k) in key.iter_mut().enumerate() {
        let b = pwd.get(i).copied().unwrap_or(0);
        *k = reverse_bits(b);
    }

    let cipher = Des::new_from_slice(&key).expect("key is always 8 bytes");

    let mut block1 = [0u8; 8];
    let mut block2 = [0u8; 8];
    block1.copy_from_slice(&challenge[..8]);
    block2.copy_from_slice(&challenge[8..]);

    // des::cipher re-exports generic_array
    let mut ga1 = des::cipher::generic_array::GenericArray::from(block1);
    let mut ga2 = des::cipher::generic_array::GenericArray::from(block2);
    cipher.encrypt_block(&mut ga1);
    cipher.encrypt_block(&mut ga2);

    writer.write_all(ga1.as_slice()).await?;
    writer.write_all(ga2.as_slice()).await?;
    writer.flush().await?;
    Ok(())
}

fn reverse_bits(b: u8) -> u8 {
    let mut result = 0u8;
    for i in 0..8 {
        result |= ((b >> i) & 1) << (7 - i);
    }
    result
}
