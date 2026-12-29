//! Security type 16 ("Tight") capability negotiation — a widely-implemented
//! RFB protocol extension (TigerVNC/TightVNC/RealVNC-family servers) used to
//! negotiate an optional tunnel plus the actual authentication method,
//! wrapped around the same VNC-Auth/None mechanisms core RFB security types
//! 1/2 already use. Some of these servers offer *only* type 16 in their
//! security-type list even for plain VNC-Auth/None setups, so supporting
//! this is required for interop, not just an enhancement.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{Result, VncError};
use crate::vnc::protocol::{MAX_CAPABILITIES, SECURITY_NONE};

/// A 16-byte "capability" entry: a numeric code plus a 4-byte vendor and
/// 8-byte signature name used to identify it.
struct Capability {
    code: u32,
}

async fn read_capability(reader: &mut (impl AsyncRead + Unpin)) -> Result<Capability> {
    let code = reader.read_u32().await?;
    let mut rest = [0u8; 12]; // 4-byte vendor + 8-byte name
    reader.read_exact(&mut rest).await?;
    Ok(Capability { code })
}

/// Reject an absurd capability count before it sizes a `Vec`.
fn check_capability_count(count: u32, what: &str) -> Result<()> {
    if count > MAX_CAPABILITIES {
        return Err(VncError::Protocol(format!(
            "server offered {count} {what} capabilities (limit {MAX_CAPABILITIES})"
        )));
    }
    Ok(())
}

/// Read past the messages and encodings the server supports, which follow its
/// ServerInit after a Tight login. We use none that need announcing.
pub async fn skip_features(reader: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    let mut total = 0;
    for what in ["server message", "client message", "encoding"] {
        let count = u32::from(reader.read_u16().await?);
        check_capability_count(count, what)?;
        total += count;
    }
    reader.read_u16().await?; // padding
    for _ in 0..total {
        read_capability(reader).await?;
    }
    Ok(())
}

/// Negotiate the Tight tunnel + authentication capability lists. Returns the
/// chosen authentication type's code (matching core RFB security type
/// values: 1 = None, 2 = VNC Authentication) so the caller can continue with
/// the normal auth sub-protocol for that code.
pub async fn negotiate(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
) -> Result<u8> {
    // --- Tunnel capabilities ---
    let num_tunnels = reader.read_u32().await?;
    check_capability_count(num_tunnels, "tunnel")?;
    let mut tunnels = Vec::with_capacity(num_tunnels as usize);
    for _ in 0..num_tunnels {
        tunnels.push(read_capability(reader).await?);
    }
    if num_tunnels > 0 {
        // We only ever support "no tunnel" (code 0), which well-behaved
        // servers always offer alongside any real tunnel types.
        if !tunnels.iter().any(|c| c.code == 0) {
            return Err(VncError::UnsupportedSecurity(16));
        }
        writer.write_u32(0).await?;
    }

    // --- Authentication capabilities ---
    let num_auths = reader.read_u32().await?;
    check_capability_count(num_auths, "authentication")?;
    // No authentication capabilities offered means no authentication is
    // required (what libvncclient does too); there is nothing to choose.
    if num_auths == 0 {
        return Ok(SECURITY_NONE);
    }
    let mut auths = Vec::with_capacity(num_auths as usize);
    for _ in 0..num_auths {
        auths.push(read_capability(reader).await?);
    }
    // Prefer VNC Authentication (2) over None (1) if the server offers both.
    let chosen = auths
        .iter()
        .find(|c| c.code == 2)
        .or_else(|| auths.iter().find(|c| c.code == 1))
        .ok_or(VncError::UnsupportedSecurity(16))?;
    let code = chosen.code;
    writer.write_u32(code).await?;

    u8::try_from(code).map_err(|_| VncError::UnsupportedSecurity(16))
}
