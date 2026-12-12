//! A boxed, type-erased bidirectional stream so the VNC client can swap a
//! plain TCP connection for a TLS-wrapped one (VeNCrypt) mid-handshake
//! without every function in the module needing to be generic over the
//! concrete stream type.

use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

pub type BoxedStream = Box<dyn AsyncStream>;
pub type VncReader = ReadHalf<BoxedStream>;
pub type VncWriter = WriteHalf<BoxedStream>;
