//! Wire protocol, unified key mapping, and E2EE cryptography for Desqlo.

pub mod crypto;
pub mod keys;
pub mod monitor;
pub mod wire;

pub use crypto::{
    DIR_AGENT_TO_CLIENT, DIR_CLIENT_TO_AGENT, HandshakeAck, HandshakeInit, RecvCipher, SendCipher,
    SessionCipher, SessionRole, ed25519_fingerprint, handshake_transcript, sign_challenge,
    sign_handshake, verify_challenge, verify_handshake,
};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
pub use keys::UnifiedKey;
pub use wire::{
    BINARY_ENVELOPE_MAGIC, Channel, DisplayInfo, EncryptedEnvelope, FramePacket,
    MAX_FILE_CHUNK_BYTES, ProtoError, RelayWireMsg, TileEncoding, TileMeta, VISUAL_CACHE_EXTENSION,
    decode_binary_envelope, decode_packet, encode_binary_envelope, encode_packet, packet_kind,
};
pub use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey};
