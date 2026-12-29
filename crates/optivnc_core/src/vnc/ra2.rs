//! RSA-AES ("RA2") security types: RealVNC's own encryption, also spoken by
//! TigerVNC. RealVNC Server, the default on Raspberry Pi OS, offers nothing
//! else unless it is reconfigured.
//!
//! Both sides send an RSA public key and a random number encrypted with the
//! other's key. The two numbers give one AES key per direction, used in EAX
//! mode with a message counter as nonce. A hash over both public keys, sent
//! encrypted, proves that each side holds its private key and saw the same
//! keys; then the client sends the user name and password.
//!
//! The server's key has no certificate, so it is trusted on first use and
//! pinned like a VeNCrypt certificate (see `vencrypt`): a changed key is
//! refused before anything secret is sent.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use aes::{Aes128, Aes256};
use eax::aead::{AeadInOut, KeyInit};
use eax::{Eax, Nonce, Tag};
use rand::RngExt;
use rsa::traits::PublicKeyParts;
use rsa::{BoxedUint, Pkcs1v15Encrypt, PrivateKey, PublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

use super::protocol::{
    SECURITY_RA2, SECURITY_RA2_256, SECURITY_RA2NE, SECURITY_RA2NE_256, SECURITY_RA2R,
    SECURITY_RA2R_256,
};
use super::stream::{BoxedStream, VncReader, VncWriter};
use super::vencrypt;
use crate::error::{Result, VncError};

const MIN_KEY_BITS: u32 = 1024;
const MAX_KEY_BITS: u32 = 8192;
const MAX_MESSAGE: usize = 8192;
/// How long to wait for the server's proof before sending ours.
const PROOF_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
const TAG_LEN: usize = 16;

/// The credentials the server asks for after the key exchange.
const SUBTYPE_NONE: u8 = 0;
const SUBTYPE_USER_PASSWORD: u8 = 1;
const SUBTYPE_PASSWORD: u8 = 2;

/// What the RA2 security types differ in.
#[derive(Clone, Copy)]
struct Variant {
    /// SHA-256 and AES-256 instead of SHA-1 and AES-128.
    strong: bool,
    /// The session stays encrypted after the login.
    whole_session: bool,
    /// Both sides agree on new keys after the login.
    two_step: bool,
}

impl Variant {
    fn of(security_type: u8) -> Option<Self> {
        let (strong, whole_session, two_step) = match security_type {
            SECURITY_RA2 => (false, true, false),
            SECURITY_RA2NE => (false, false, false),
            SECURITY_RA2R => (false, true, true),
            SECURITY_RA2_256 => (true, true, false),
            SECURITY_RA2NE_256 => (true, false, false),
            SECURITY_RA2R_256 => (true, true, true),
            _ => return None,
        };
        Some(Self {
            strong,
            whole_session,
            two_step,
        })
    }

    fn random_len(self) -> usize {
        if self.strong { 32 } else { 16 }
    }

    fn hash(self, parts: &[&[u8]]) -> Vec<u8> {
        if self.strong {
            let mut h = Sha256::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        } else {
            use sha1::Digest as _;
            let mut h = Sha1::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
    }

    /// The key for messages *to* the side that chose `receiver`.
    fn session_key(self, receiver: &[u8], sender: &[u8]) -> Vec<u8> {
        let mut key = self.hash(&[receiver, sender]);
        key.truncate(self.random_len());
        key
    }
}

/// True for types that keep the whole session encrypted.
pub fn encrypts_session(security_type: u8) -> bool {
    Variant::of(security_type).is_some_and(|v| v.whole_session)
}

fn protocol(message: impl Into<String>) -> VncError {
    VncError::Protocol(message.into())
}

/// A public key as sent: bit length, modulus, exponent (both padded to the
/// length of the modulus). The hashes cover exactly these bytes.
fn encode_key(key: &PublicKey) -> Vec<u8> {
    let size = key.size();
    let mut out = key.n().bit_width().to_be_bytes().to_vec();
    for part in [key.n_bytes(), key.e_bytes()] {
        out.resize(out.len() + size - part.len(), 0);
        out.extend_from_slice(&part);
    }
    out
}

/// Read a public key; returns it with the bytes it was sent as.
async fn read_key(stream: &mut BoxedStream) -> Result<(PublicKey, Vec<u8>)> {
    let bits = stream.read_u32().await?;
    if !(MIN_KEY_BITS..=MAX_KEY_BITS).contains(&bits) {
        return Err(protocol(format!("server key has {bits} bits")));
    }
    let size = bits.div_ceil(8) as usize;
    let mut raw = bits.to_be_bytes().to_vec();
    raw.resize(4 + 2 * size, 0);
    stream.read_exact(&mut raw[4..]).await?;
    let (n, e) = raw[4..].split_at(size);
    let key = PublicKey::new_with_size_limits(
        BoxedUint::from_be_slice_vartime(n),
        BoxedUint::from_be_slice_vartime(e),
        MIN_KEY_BITS as usize..=MAX_KEY_BITS as usize,
    )
    .map_err(|e| protocol(format!("server key is invalid: {e}")))?;
    Ok((key, raw))
}

async fn write_random(stream: &mut BoxedStream, key: &PublicKey, random: &[u8]) -> Result<()> {
    let sealed = key
        .encrypt(&mut rand::rng(), Pkcs1v15Encrypt, random)
        .map_err(|e| protocol(format!("cannot encrypt for the server key: {e}")))?;
    stream.write_u16(sealed.len() as u16).await?;
    stream.write_all(&sealed).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_random(
    stream: &mut BoxedStream,
    key: &PrivateKey,
    variant: Variant,
) -> Result<Vec<u8>> {
    let len = stream.read_u16().await? as usize;
    if len != key.size() {
        return Err(protocol("key exchange message has the wrong length"));
    }
    let mut sealed = vec![0u8; len];
    stream.read_exact(&mut sealed).await?;
    let random = key
        .decrypt_blinded(&mut rand::rng(), Pkcs1v15Encrypt, &sealed)
        .map_err(|_| protocol("key exchange message cannot be decrypted"))?;
    if random.len() != variant.random_len() {
        return Err(protocol("key exchange message has the wrong content"));
    }
    Ok(random)
}

/// Run the key exchange for `security_type` (already chosen on the wire) and
/// send the credentials. The server's SecurityResult comes next, on the
/// returned halves.
pub async fn negotiate(
    reader: VncReader,
    writer: VncWriter,
    host: &str,
    port: u16,
    security_type: u8,
    username: Option<&str>,
    password: &str,
) -> Result<(VncReader, VncWriter)> {
    let variant = Variant::of(security_type).ok_or(VncError::UnsupportedSecurity(security_type))?;
    let mut stream: BoxedStream = reader.unsplit(writer);

    let (server_key, server_raw) = read_key(&mut stream).await?;
    let pin = vencrypt::KeyPin::check(host, port, &server_raw)?;

    // Our key is only for this connection. It must be as long as the
    // server's; generating it takes a while, so not on the async threads.
    let bits = server_key.n().bit_width() as usize;
    let client_key = tokio::task::spawn_blocking(move || PrivateKey::new(&mut rand::rng(), bits))
        .await
        .map_err(|e| protocol(format!("key generation stopped: {e}")))?
        .map_err(|e| protocol(format!("cannot generate a key: {e}")))?;
    let client_raw = encode_key(client_key.as_ref());
    stream.write_all(&client_raw).await?;

    let mut client_random = vec![0u8; variant.random_len()];
    rand::rng().fill(&mut client_random[..]);
    write_random(&mut stream, &server_key, &client_random).await?;
    let server_random = read_random(&mut stream, &client_key, variant).await?;

    let mut sealed = Ra2Stream::new(
        stream,
        &variant.session_key(&client_random, &server_random),
        &variant.session_key(&server_random, &client_random),
    );
    // The server's proof first: wayvnc up to 0.9 misreads ours when it comes
    // in together with the random number before it. A server that waits for
    // ours instead gets it after a moment.
    let expected = variant.hash(&[&server_raw, &client_raw]);
    let mut proof = vec![0u8; expected.len()];
    let mut have = 0;
    tokio::time::timeout(PROOF_WAIT, async {
        while have < proof.len() {
            match sealed.read(&mut proof[have..]).await? {
                0 => break,
                n => have += n,
            }
        }
        io::Result::Ok(())
    })
    .await
    .unwrap_or(Ok(()))?;
    sealed
        .write_all(&variant.hash(&[&client_raw, &server_raw]))
        .await?;
    sealed.flush().await?;
    sealed.read_exact(&mut proof[have..]).await?;
    if proof != expected {
        return Err(protocol("the server's proof of its key does not match"));
    }
    // Only now has the server shown that the key is its own.
    pin.remember()?;

    let user = match sealed.read_u8().await? {
        // RealVNC with its password protection turned off.
        SUBTYPE_NONE => None,
        SUBTYPE_USER_PASSWORD => match username {
            Some(name) if !name.is_empty() => Some(name),
            _ => return Err(VncError::AuthFailed("a user name is required".into())),
        },
        SUBTYPE_PASSWORD => Some(""),
        other => return Err(protocol(format!("unknown RA2 login {other}"))),
    };
    if let Some(user) = user {
        let mut login = Vec::with_capacity(2 + user.len() + password.len());
        for (what, text) in [("user name", user), ("password", password)] {
            let len = u8::try_from(text.len())
                .map_err(|_| VncError::AuthFailed(format!("the {what} is too long")))?;
            login.push(len);
            login.extend_from_slice(text.as_bytes());
        }
        sealed.write_all(&login).await?;
        sealed.flush().await?;
    }
    if variant.two_step {
        sealed.change_keys(variant).await?;
    }

    let stream: BoxedStream = if variant.whole_session {
        Box::new(sealed)
    } else {
        // Reads never go past the current message, so nothing is lost here.
        sealed.inner
    };
    Ok(tokio::io::split(stream))
}

enum Cipher {
    Aes128(Box<Eax<Aes128>>),
    Aes256(Box<Eax<Aes256>>),
}

/// One direction: its cipher and the number of the next message.
struct Direction {
    cipher: Cipher,
    counter: u128,
}

impl Direction {
    /// `key` is 16 or 32 bytes long.
    fn new(key: &[u8]) -> Self {
        let cipher = if key.len() == 32 {
            Cipher::Aes256(Box::new(Eax::new_from_slice(key).expect("32-byte key")))
        } else {
            Cipher::Aes128(Box::new(Eax::new_from_slice(key).expect("16-byte key")))
        };
        Self { cipher, counter: 0 }
    }

    fn next_nonce(&mut self) -> [u8; 16] {
        let nonce = self.counter.to_le_bytes();
        self.counter += 1;
        nonce
    }

    /// Append `plain` to `out` as one message: length, ciphertext, tag.
    fn seal(&mut self, plain: &[u8], out: &mut Vec<u8>) {
        let nonce = self.next_nonce();
        let length = (plain.len() as u16).to_be_bytes();
        out.extend_from_slice(&length);
        let start = out.len();
        out.extend_from_slice(plain);
        let body = (&mut out[start..]).into();
        let tag: [u8; TAG_LEN] = match &self.cipher {
            Cipher::Aes128(c) => c
                .encrypt_inout_detached(&Nonce::from(nonce), &length, body)
                .map(Into::into),
            Cipher::Aes256(c) => c
                .encrypt_inout_detached(&Nonce::from(nonce), &length, body)
                .map(Into::into),
        }
        .expect("a message is far below the cipher's limit");
        out.extend_from_slice(&tag);
    }

    /// Decrypt `message` (ciphertext and tag) in place, leaving the plaintext.
    fn open(&mut self, message: &mut Vec<u8>) -> io::Result<()> {
        let nonce = self.next_nonce();
        let tag: [u8; TAG_LEN] = message
            .split_off(message.len() - TAG_LEN)
            .try_into()
            .expect("split at the tag");
        let tag = Tag::from(tag);
        let length = (message.len() as u16).to_be_bytes();
        let body = message.as_mut_slice().into();
        match &self.cipher {
            Cipher::Aes128(c) => c.decrypt_inout_detached(&Nonce::from(nonce), &length, body, &tag),
            Cipher::Aes256(c) => c.decrypt_inout_detached(&Nonce::from(nonce), &length, body, &tag),
        }
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "an encrypted message was altered or is out of order",
            )
        })
    }
}

/// The encrypted channel: a stream of length-prefixed EAX messages.
struct Ra2Stream {
    inner: BoxedStream,
    incoming: Direction,
    outgoing: Direction,
    /// The message being received, first its length and then its body.
    message: Vec<u8>,
    received: usize,
    in_body: bool,
    /// Decrypted bytes, read up to `plain_pos`.
    plain: Vec<u8>,
    plain_pos: usize,
    /// Encrypted bytes, written up to `sent`.
    sealed: Vec<u8>,
    sent: usize,
}

impl Ra2Stream {
    fn new(inner: BoxedStream, incoming: &[u8], outgoing: &[u8]) -> Self {
        Self {
            inner,
            incoming: Direction::new(incoming),
            outgoing: Direction::new(outgoing),
            message: vec![0; 2],
            received: 0,
            in_body: false,
            plain: Vec::new(),
            plain_pos: 0,
            sealed: Vec::new(),
            sent: 0,
        }
    }

    /// The second step of the two-step types: exchange new random numbers
    /// under the current keys and derive new ones from them.
    async fn change_keys(&mut self, variant: Variant) -> Result<()> {
        let mut ours = vec![0u8; variant.random_len()];
        rand::rng().fill(&mut ours[..]);
        self.write_all(&ours).await?;
        self.flush().await?;
        let mut theirs = vec![0u8; ours.len()];
        self.read_exact(&mut theirs).await?;
        if self.plain_pos < self.plain.len() {
            return Err(protocol("unexpected data while changing keys"));
        }
        self.incoming = Direction::new(&variant.session_key(&ours, &theirs));
        self.outgoing = Direction::new(&variant.session_key(&theirs, &ours));
        Ok(())
    }

    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.sent < self.sealed.len() {
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, &self.sealed[self.sent..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.sent += n;
        }
        self.sealed.clear();
        self.sent = 0;
        Poll::Ready(Ok(()))
    }
}

impl AsyncRead for Ra2Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.plain_pos < this.plain.len() {
                let n = out.remaining().min(this.plain.len() - this.plain_pos);
                out.put_slice(&this.plain[this.plain_pos..this.plain_pos + n]);
                this.plain_pos += n;
                return Poll::Ready(Ok(()));
            }
            while this.received < this.message.len() {
                let mut buf = ReadBuf::new(&mut this.message[this.received..]);
                ready!(Pin::new(&mut this.inner).poll_read(cx, &mut buf))?;
                let n = buf.filled().len();
                if n == 0 {
                    // Only a close between two messages is a clean one.
                    return Poll::Ready(if this.received == 0 && !this.in_body {
                        Ok(())
                    } else {
                        Err(io::ErrorKind::UnexpectedEof.into())
                    });
                }
                this.received += n;
            }
            this.received = 0;
            if this.in_body {
                let mut message = std::mem::replace(&mut this.message, vec![0; 2]);
                this.in_body = false;
                this.incoming.open(&mut message)?;
                this.plain = message;
                this.plain_pos = 0;
            } else {
                let length = u16::from_be_bytes([this.message[0], this.message[1]]);
                this.message = vec![0; length as usize + TAG_LEN];
                this.in_body = true;
            }
        }
    }
}

impl AsyncWrite for Ra2Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        if data.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let n = data.len().min(MAX_MESSAGE);
        this.outgoing.seal(&data[..n], &mut this.sealed);
        // Send at once if possible. What does not fit goes out with the next
        // write or flush; the bytes are taken either way.
        if let Poll::Ready(Err(e)) = this.poll_drain(cx) {
            return Poll::Ready(Err(e));
        }
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The other end of [`negotiate`]: returns the credentials it was sent.
    async fn serve(
        mut stream: BoxedStream,
        key: PrivateKey,
        security_type: u8,
        subtype: u8,
    ) -> Result<(Vec<u8>, BoxedStream)> {
        let variant = Variant::of(security_type).unwrap();
        let server_raw = encode_key(key.as_ref());
        stream.write_all(&server_raw).await?;
        let (client_key, client_raw) = read_key(&mut stream).await?;
        let client_random = read_random(&mut stream, &key, variant).await?;
        let server_random = vec![7u8; variant.random_len()];
        write_random(&mut stream, &client_key, &server_random).await?;
        let mut sealed = Ra2Stream::new(
            stream,
            &variant.session_key(&server_random, &client_random),
            &variant.session_key(&client_random, &server_random),
        );
        sealed
            .write_all(&variant.hash(&[&server_raw, &client_raw]))
            .await?;
        let mut proof = vec![0; variant.hash(&[]).len()];
        sealed.read_exact(&mut proof).await?;
        assert_eq!(proof, variant.hash(&[&client_raw, &server_raw]));
        sealed.write_u8(subtype).await?;
        sealed.flush().await?;
        let mut login = Vec::new();
        let texts = if subtype == SUBTYPE_NONE { 0 } else { 2 };
        for _ in 0..texts {
            let len = sealed.read_u8().await?;
            let mut text = vec![0; len as usize];
            sealed.read_exact(&mut text).await?;
            login.push(String::from_utf8(text).unwrap());
        }
        if variant.two_step {
            sealed.change_keys(variant).await?;
        }
        let stream: BoxedStream = if variant.whole_session {
            Box::new(sealed)
        } else {
            sealed.inner
        };
        Ok((login.join(":").into_bytes(), stream))
    }

    fn key() -> PrivateKey {
        PrivateKey::new(&mut rand::rng(), 1024).unwrap()
    }

    async fn exchange(
        host: &str,
        key: &PrivateKey,
        security_type: u8,
        user: Option<&str>,
    ) -> (
        Result<(VncReader, VncWriter)>,
        Result<(Vec<u8>, BoxedStream)>,
    ) {
        exchange_as(host, key, security_type, SUBTYPE_USER_PASSWORD, user).await
    }

    async fn exchange_as(
        host: &str,
        key: &PrivateKey,
        security_type: u8,
        subtype: u8,
        user: Option<&str>,
    ) -> (
        Result<(VncReader, VncWriter)>,
        Result<(Vec<u8>, BoxedStream)>,
    ) {
        let (a, b) = tokio::io::duplex(1 << 16);
        let (r, w) = tokio::io::split(Box::new(a) as BoxedStream);
        tokio::join!(
            negotiate(r, w, host, 5900, security_type, user, "pass"),
            serve(Box::new(b), key.clone(), security_type, subtype)
        )
    }

    #[tokio::test]
    async fn every_variant_logs_in_and_carries_data() {
        let _g = vencrypt::test_store();
        for security_type in [5, 6, 13, 129, 130, 133] {
            let host = format!("ra2-{security_type}.example");
            let (client, server) = exchange(&host, &key(), security_type, Some("pi")).await;
            let (mut r, mut w) = client.unwrap();
            let (login, mut server) = server.unwrap();
            assert_eq!(login, b"pi:pass");
            // Longer than one message, both ways at once.
            let sent: Vec<u8> = (0..50_000u32).map(|i| i as u8).collect();
            let (mut back, mut echo) = (vec![0; sent.len()], vec![0; sent.len()]);
            let echoing = async {
                server.read_exact(&mut echo).await.unwrap();
                server.write_all(&echo).await.unwrap();
                server.flush().await.unwrap();
            };
            let sending = async {
                w.write_all(&sent).await.unwrap();
                w.flush().await.unwrap();
            };
            tokio::join!(echoing, sending, async {
                r.read_exact(&mut back).await.unwrap();
            });
            assert_eq!(back, sent);
        }
    }

    /// RealVNC with `Authentication=None` still encrypts, and asks for nothing.
    #[tokio::test]
    async fn a_server_without_a_password_is_sent_none() {
        let _g = vencrypt::test_store();
        for security_type in [5, 6, 13, 129, 130, 133] {
            let host = format!("ra2-none-{security_type}.example");
            let (client, server) =
                exchange_as(&host, &key(), security_type, SUBTYPE_NONE, None).await;
            let (mut r, _w) = client.unwrap();
            let (login, mut server) = server.unwrap();
            assert!(login.is_empty());
            // The server's result is the next thing read, with nothing sent before.
            server.write_all(b"done").await.unwrap();
            server.flush().await.unwrap();
            let mut result = [0; 4];
            r.read_exact(&mut result).await.unwrap();
            assert_eq!(&result, b"done");
        }
    }

    #[tokio::test]
    async fn a_changed_server_key_is_refused_before_the_login() {
        let _g = vencrypt::test_store();
        let first = key();
        let (client, _) = exchange("ra2-pin.example", &first, 5, Some("pi")).await;
        client.unwrap();
        let (client, _) = exchange("ra2-pin.example", &first, 5, Some("pi")).await;
        client.unwrap();
        let (client, server) = exchange("ra2-pin.example", &key(), 5, Some("pi")).await;
        assert!(matches!(client, Err(VncError::CertificateChanged { .. })));
        assert!(server.is_err());
    }

    #[tokio::test]
    async fn a_missing_user_name_is_reported() {
        let _g = vencrypt::test_store();
        let (client, _) = exchange("ra2-user.example", &key(), 5, None).await;
        assert!(matches!(client, Err(VncError::AuthFailed(m)) if m.contains("user name")));
    }

    #[tokio::test]
    async fn an_altered_message_is_refused() {
        let mut sealed = Vec::new();
        Direction::new(&[1; 16]).seal(b"hello", &mut sealed);
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            let (mut a, b) = tokio::io::duplex(100_000);
            a.write_all(&bad).await.unwrap();
            drop(a);
            let mut stream = Ra2Stream::new(Box::new(b), &[1; 16], &[2; 16]);
            let mut out = [0; 5];
            assert!(stream.read_exact(&mut out).await.is_err(), "byte {i}");
        }
    }

    /// Log in to a real server with one given type, whatever else it offers:
    /// `OPTIVNC_RA2_SERVER=type:host:port:user:password`. Prints the server's
    /// SecurityResult; with a wrong password, that it can be read at all shows
    /// that both sides use the same keys.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a running RA2 server"]
    async fn real_server() {
        let spec = std::env::var("OPTIVNC_RA2_SERVER").unwrap();
        let part: Vec<&str> = spec.splitn(5, ':').collect();
        let (security_type, port) = (part[0].parse().unwrap(), part[2].parse().unwrap());
        let tcp = tokio::net::TcpStream::connect((part[1], port))
            .await
            .unwrap();
        let (mut r, mut w) = tokio::io::split(Box::new(tcp) as BoxedStream);
        r.read_exact(&mut [0; 12]).await.unwrap();
        w.write_all(b"RFB 003.008\n").await.unwrap();
        let mut types = vec![0; r.read_u8().await.unwrap() as usize];
        r.read_exact(&mut types).await.unwrap();
        assert!(types.contains(&security_type), "offered: {types:?}");
        w.write_u8(security_type).await.unwrap();
        let login = negotiate(r, w, part[1], port, security_type, Some(part[3]), part[4]);
        let wait = std::time::Duration::from_secs(20);
        let (mut r, _w) = tokio::time::timeout(wait, login).await.unwrap().unwrap();
        let result = tokio::time::timeout(wait, r.read_u32())
            .await
            .unwrap()
            .unwrap();
        println!("SecurityResult {result}");
        if result != 0 {
            let mut reason = vec![0; r.read_u32().await.unwrap().min(1000) as usize];
            r.read_exact(&mut reason).await.unwrap();
            println!("reason: {}", String::from_utf8_lossy(&reason));
        }
        assert!(result < 3);
    }
}
