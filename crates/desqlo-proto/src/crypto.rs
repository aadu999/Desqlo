use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, consts::U12},
};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey};

use crate::wire::{EncryptedEnvelope, ProtoError};

/// Direction byte used in deterministic 96-bit AES-256-GCM nonces for client -> agent frames.
pub const DIR_CLIENT_TO_AGENT: u8 = 0x01;
/// Direction byte used in deterministic 96-bit AES-256-GCM nonces for agent -> client frames.
pub const DIR_AGENT_TO_CLIENT: u8 = 0x02;

const HANDSHAKE_DOMAIN: &[u8] = b"desqlo-e2ee-v1";
const AGENT_AUTH_DOMAIN: &[u8] = b"desqlo-agent-auth-v1";
const HKDF_INFO_C2A: &[u8] = b"desqlo-c2a";
const HKDF_INFO_A2C: &[u8] = b"desqlo-a2c";

/// Initiator (browser viewer) E2EE handshake payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandshakeInit {
    pub session_id: String,
    pub viewer_eph_pk: [u8; 32],
    pub session_nonce: [u8; 16],
}

/// Responder (agent) E2EE handshake payload signed with the device's Ed25519 key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandshakeAck {
    pub agent_eph_pk: [u8; 32],
    pub signature: Vec<u8>,
}

/// Endpoint role determining directional HKDF send/receive keys and AES-GCM nonce prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionRole {
    Initiator,
    Responder,
}

/// Directional AES-256-GCM session cipher with strict monotonic replay protection.
pub struct SessionCipher {
    send: SendCipher,
    recv: RecvCipher,
}

/// Outbound half of a [`SessionCipher`].
pub struct SendCipher {
    cipher: Aes256Gcm,
    dir: u8,
    seq: u64,
}

/// Inbound half of a [`SessionCipher`] enforcing strictly increasing `seq`.
pub struct RecvCipher {
    cipher: Aes256Gcm,
    dir: u8,
    next_seq: u64,
}

impl SendCipher {
    /// Encrypt `plaintext` under the outbound directional key and increment `seq`.
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<EncryptedEnvelope, ProtoError> {
        let seq = self.seq;
        let next_seq = seq.checked_add(1).ok_or(ProtoError::Crypto)?;
        let nonce = deterministic_nonce(self.dir, seq);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| ProtoError::Crypto)?;
        self.seq = next_seq;
        Ok(EncryptedEnvelope { seq, ciphertext })
    }
}

impl RecvCipher {
    /// Verify monotonic `seq` and decrypt `env` under the inbound directional key.
    pub fn decrypt(&mut self, env: &EncryptedEnvelope) -> Result<Vec<u8>, ProtoError> {
        if env.seq < self.next_seq {
            return Err(ProtoError::Replay);
        }
        let next_seq = env.seq.checked_add(1).ok_or(ProtoError::Crypto)?;
        let nonce = deterministic_nonce(self.dir, env.seq);
        let plaintext = self
            .cipher
            .decrypt(&nonce, env.ciphertext.as_slice())
            .map_err(|_| ProtoError::Crypto)?;
        // Advance sequence counter only after AEAD tag verification succeeds.
        self.next_seq = next_seq;
        Ok(plaintext)
    }
}

impl SessionCipher {
    /// Construct an initiator (browser viewer) `SessionCipher` from an ephemeral X25519 secret,
    /// the peer's ephemeral X25519 public key, and the 16-byte `session_nonce`.
    pub fn new_initiator(
        local_eph_sk: EphemeralSecret,
        peer_eph_pk: &[u8; 32],
        session_nonce: &[u8; 16],
    ) -> Result<Self, ProtoError> {
        Self::from_ephemeral(
            local_eph_sk,
            peer_eph_pk,
            session_nonce,
            SessionRole::Initiator,
        )
    }

    /// Construct a responder (agent) `SessionCipher` from an ephemeral X25519 secret,
    /// the peer's ephemeral X25519 public key, and the 16-byte `session_nonce`.
    pub fn new_responder(
        local_eph_sk: EphemeralSecret,
        peer_eph_pk: &[u8; 32],
        session_nonce: &[u8; 16],
    ) -> Result<Self, ProtoError> {
        Self::from_ephemeral(
            local_eph_sk,
            peer_eph_pk,
            session_nonce,
            SessionRole::Responder,
        )
    }

    fn from_ephemeral(
        local_eph_sk: EphemeralSecret,
        peer_eph_pk: &[u8; 32],
        session_nonce: &[u8; 16],
        role: SessionRole,
    ) -> Result<Self, ProtoError> {
        let shared = local_eph_sk.diffie_hellman(&X25519PublicKey::from(*peer_eph_pk));
        if !shared.was_contributory() {
            return Err(ProtoError::InvalidKey(
                "non-contributory X25519 shared secret".to_string(),
            ));
        }
        Self::from_shared_secret(shared.as_bytes(), session_nonce, role)
    }

    /// Construct a `SessionCipher` directly from a 32-byte X25519 shared secret.
    pub fn from_shared_secret(
        shared_secret: &[u8; 32],
        session_nonce: &[u8; 16],
        role: SessionRole,
    ) -> Result<Self, ProtoError> {
        if shared_secret.iter().all(|&b| b == 0) {
            return Err(ProtoError::InvalidKey(
                "all-zero X25519 shared secret".to_string(),
            ));
        }

        let hk = Hkdf::<Sha256>::new(Some(session_nonce), shared_secret);
        let mut c2a_key = [0u8; 32];
        let mut a2c_key = [0u8; 32];
        hk.expand(HKDF_INFO_C2A, &mut c2a_key)
            .map_err(|_| ProtoError::Crypto)?;
        hk.expand(HKDF_INFO_A2C, &mut a2c_key)
            .map_err(|_| ProtoError::Crypto)?;

        let c2a_cipher = Aes256Gcm::new(&c2a_key.into());
        let a2c_cipher = Aes256Gcm::new(&a2c_key.into());

        let (send_cipher, recv_cipher, send_dir, recv_dir) = match role {
            SessionRole::Initiator => (
                c2a_cipher,
                a2c_cipher,
                DIR_CLIENT_TO_AGENT,
                DIR_AGENT_TO_CLIENT,
            ),
            SessionRole::Responder => (
                a2c_cipher,
                c2a_cipher,
                DIR_AGENT_TO_CLIENT,
                DIR_CLIENT_TO_AGENT,
            ),
        };

        Ok(Self {
            send: SendCipher {
                cipher: send_cipher,
                dir: send_dir,
                seq: 0,
            },
            recv: RecvCipher {
                cipher: recv_cipher,
                dir: recv_dir,
                next_seq: 0,
            },
        })
    }

    /// Encrypt `plaintext` under the outbound directional key and increment the send `seq`.
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<EncryptedEnvelope, ProtoError> {
        self.send.encrypt(plaintext)
    }

    /// Verify monotonic `seq` and decrypt `env` under the inbound directional key.
    pub fn decrypt(&mut self, env: &EncryptedEnvelope) -> Result<Vec<u8>, ProtoError> {
        self.recv.decrypt(env)
    }

    /// Split into independently owned outbound and inbound halves.
    pub fn split(self) -> (SendCipher, RecvCipher) {
        (self.send, self.recv)
    }
}

fn deterministic_nonce(dir_byte: u8, seq: u64) -> aes_gcm::Nonce<U12> {
    let mut bytes = [0u8; 12];
    bytes[0] = dir_byte;
    bytes[4..12].copy_from_slice(&seq.to_be_bytes());
    bytes.into()
}

/// Compute lowercase colon-separated SHA-256 fingerprint of a 32-byte Ed25519 public key.
pub fn ed25519_fingerprint(pk: &[u8; 32]) -> String {
    let digest = Sha256::digest(pk);
    let mut out = String::with_capacity(digest.len() * 3 - 1);
    for (i, byte) in digest.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Build the canonical handshake transcript:
/// `b"desqlo-e2ee-v1" || session_id.as_bytes() || viewer_eph_pk || agent_eph_pk || session_nonce`.
pub fn handshake_transcript(
    session_id: &str,
    viewer_eph_pk: &[u8; 32],
    agent_eph_pk: &[u8; 32],
    session_nonce: &[u8; 16],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(HANDSHAKE_DOMAIN.len() + session_id.len() + 32 + 32 + 16);
    out.extend_from_slice(HANDSHAKE_DOMAIN);
    out.extend_from_slice(session_id.as_bytes());
    out.extend_from_slice(viewer_eph_pk);
    out.extend_from_slice(agent_eph_pk);
    out.extend_from_slice(session_nonce);
    out
}

/// Sign the E2EE handshake transcript with an agent's Ed25519 `SigningKey`.
pub fn sign_handshake(
    signing_key: &SigningKey,
    session_id: &str,
    viewer_eph_pk: &[u8; 32],
    agent_eph_pk: &[u8; 32],
    session_nonce: &[u8; 16],
) -> Vec<u8> {
    let transcript = handshake_transcript(session_id, viewer_eph_pk, agent_eph_pk, session_nonce);
    signing_key.sign(&transcript).to_bytes().to_vec()
}

/// Verify an agent's Ed25519 signature over the E2EE handshake transcript.
pub fn verify_handshake(
    verifying_key: &VerifyingKey,
    session_id: &str,
    viewer_eph_pk: &[u8; 32],
    agent_eph_pk: &[u8; 32],
    session_nonce: &[u8; 16],
    signature: &[u8],
) -> Result<(), ProtoError> {
    let sig = Signature::from_slice(signature).map_err(|_| ProtoError::InvalidSignature)?;
    let transcript = handshake_transcript(session_id, viewer_eph_pk, agent_eph_pk, session_nonce);
    verifying_key
        .verify(&transcript, &sig)
        .map_err(|_| ProtoError::InvalidSignature)
}

fn challenge_message(nonce: &[u8; 32]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(AGENT_AUTH_DOMAIN.len() + 32);
    msg.extend_from_slice(AGENT_AUTH_DOMAIN);
    msg.extend_from_slice(nonce);
    msg
}

/// Sign a 32-byte server WebSocket authentication challenge with the agent's Ed25519 key.
pub fn sign_challenge(signing_key: &SigningKey, nonce: &[u8; 32]) -> Vec<u8> {
    let msg = challenge_message(nonce);
    signing_key.sign(&msg).to_bytes().to_vec()
}

/// Verify an agent's Ed25519 signature over a 32-byte server WebSocket challenge.
pub fn verify_challenge(
    verifying_key: &VerifyingKey,
    nonce: &[u8; 32],
    signature: &[u8],
) -> Result<(), ProtoError> {
    let sig = Signature::from_slice(signature).map_err(|_| ProtoError::InvalidSignature)?;
    let msg = challenge_message(nonce);
    verifying_key
        .verify(&msg, &sig)
        .map_err(|_| ProtoError::InvalidSignature)
}

/// Countersignature of this device's freshly signed handshake, scoped to one role.
pub fn verify_operator_proof(
    key: &VerifyingKey,
    device: &[u8; 32],
    ack: &[u8],
    proof: &[u8],
) -> bool {
    let Ok(signature) = Signature::from_slice(proof) else {
        return false;
    };
    let message = [b"desqlo-operator-v1".as_slice(), device, ack].concat();
    ack.len() == 64 && key.verify_strict(&message, &signature).is_ok()
}

#[test]
fn operator_proof_binds_role_device_and_handshake() {
    let key = SigningKey::from_bytes(&[3; 32]);
    let pk = key.verifying_key();
    let message = [b"desqlo-operator-v1".as_slice(), &[4; 32], &[5; 64]].concat();
    let proof = key.sign(&message).to_bytes();
    assert!(verify_operator_proof(&pk, &[4; 32], &[5; 64], &proof));
    assert!(!verify_operator_proof(&pk, &[6; 32], &[5; 64], &proof));
    assert!(!verify_operator_proof(&pk, &[4; 32], &[6; 64], &proof));
    assert!(!verify_operator_proof(&pk, &[4; 32], &[5; 64], &[]));
    assert!(!verify_operator_proof(
        &pk,
        &[4; 32],
        &[5; 64],
        &key.sign(&[5; 64]).to_bytes()
    ));
    assert!(!verify_operator_proof(
        &SigningKey::from_bytes(&[7; 32]).verifying_key(),
        &[4; 32],
        &[5; 64],
        &proof
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::Rng;

    fn random_signing_key() -> SigningKey {
        let mut seed = [0u8; 32];
        rand::rng().fill_bytes(&mut seed);
        SigningKey::from_bytes(&seed)
    }

    #[test]
    fn test_replay_and_direction_isolation() {
        let agent_sk = random_signing_key();
        let agent_vk = agent_sk.verifying_key();

        let session_id = "sess-replay-test";
        let mut session_nonce = [0u8; 16];
        rand::rng().fill_bytes(&mut session_nonce);

        let viewer_eph_sk = EphemeralSecret::random();
        let viewer_eph_pk = X25519PublicKey::from(&viewer_eph_sk).to_bytes();

        let agent_eph_sk = EphemeralSecret::random();
        let agent_eph_pk = X25519PublicKey::from(&agent_eph_sk).to_bytes();

        let sig = sign_handshake(
            &agent_sk,
            session_id,
            &viewer_eph_pk,
            &agent_eph_pk,
            &session_nonce,
        );
        verify_handshake(
            &agent_vk,
            session_id,
            &viewer_eph_pk,
            &agent_eph_pk,
            &session_nonce,
            &sig,
        )
        .unwrap();

        let mut initiator =
            SessionCipher::new_initiator(viewer_eph_sk, &agent_eph_pk, &session_nonce).unwrap();
        let mut responder =
            SessionCipher::new_responder(agent_eph_sk, &viewer_eph_pk, &session_nonce).unwrap();

        let env0 = initiator.encrypt(b"hello-0").unwrap();
        let env1 = initiator.encrypt(b"hello-1").unwrap();
        assert_eq!(env0.seq, 0);
        assert_eq!(env1.seq, 1);

        assert_eq!(responder.decrypt(&env0).unwrap(), b"hello-0");
        assert_eq!(responder.decrypt(&env1).unwrap(), b"hello-1");

        // Replaying seq=0 must be rejected with ProtoError::Replay
        assert_eq!(responder.decrypt(&env0), Err(ProtoError::Replay));

        // Initiator cannot decrypt its own ClientToAgent ciphertext (different key + direction nonce)
        assert_eq!(initiator.decrypt(&env0), Err(ProtoError::Crypto));

        // Responder -> Initiator works in reverse direction
        let reply = responder.encrypt(b"pong-0").unwrap();
        assert_eq!(reply.seq, 0);
        assert_eq!(initiator.decrypt(&reply).unwrap(), b"pong-0");
        assert_eq!(initiator.decrypt(&reply), Err(ProtoError::Replay));
    }

    #[test]
    fn test_tampered_ed25519_signature_rejected() {
        let agent_sk = random_signing_key();
        let agent_vk = agent_sk.verifying_key();

        let session_id = "sess-tamper-test";
        let viewer_eph_pk = [0x12u8; 32];
        let agent_eph_pk = [0x34u8; 32];
        let session_nonce = [0x56u8; 16];

        let mut sig = sign_handshake(
            &agent_sk,
            session_id,
            &viewer_eph_pk,
            &agent_eph_pk,
            &session_nonce,
        );
        sig[0] ^= 0x01;

        assert_eq!(
            verify_handshake(
                &agent_vk,
                session_id,
                &viewer_eph_pk,
                &agent_eph_pk,
                &session_nonce,
                &sig,
            ),
            Err(ProtoError::InvalidSignature)
        );
    }

    #[test]
    fn test_forged_seq_does_not_poison_replay_window() {
        let mut session_nonce = [0x42u8; 16];
        rand::rng().fill_bytes(&mut session_nonce);

        let viewer_eph_sk = EphemeralSecret::random();
        let viewer_eph_pk = X25519PublicKey::from(&viewer_eph_sk).to_bytes();
        let agent_eph_sk = EphemeralSecret::random();
        let agent_eph_pk = X25519PublicKey::from(&agent_eph_sk).to_bytes();

        let mut initiator =
            SessionCipher::new_initiator(viewer_eph_sk, &agent_eph_pk, &session_nonce).unwrap();
        let mut responder =
            SessionCipher::new_responder(agent_eph_sk, &viewer_eph_pk, &session_nonce).unwrap();

        let env0 = initiator.encrypt(b"legit").unwrap();
        let forged = EncryptedEnvelope {
            seq: 999,
            ciphertext: env0.ciphertext.clone(),
        };
        assert_eq!(responder.decrypt(&forged), Err(ProtoError::Crypto));
        assert_eq!(responder.decrypt(&env0).unwrap(), b"legit");
    }

    #[test]
    fn test_split_halves_interoperate() {
        let nonce = [0x10u8; 16];
        let shared = [0x20u8; 32];
        let (mut i_send, mut i_recv) =
            SessionCipher::from_shared_secret(&shared, &nonce, SessionRole::Initiator)
                .unwrap()
                .split();
        let mut responder =
            SessionCipher::from_shared_secret(&shared, &nonce, SessionRole::Responder).unwrap();

        let env = i_send.encrypt(b"to-agent").unwrap();
        assert_eq!(responder.decrypt(&env).unwrap(), b"to-agent");
        let back = responder.encrypt(b"to-viewer").unwrap();
        assert_eq!(i_recv.decrypt(&back).unwrap(), b"to-viewer");
        assert_eq!(i_recv.decrypt(&back), Err(ProtoError::Replay));
    }

    #[test]
    fn test_low_order_x25519_key_rejected() {
        let sk = EphemeralSecret::random();
        let nonce = [0x77u8; 16];
        let res = SessionCipher::new_initiator(sk, &[0u8; 32], &nonce);
        assert!(matches!(res, Err(ProtoError::InvalidKey(_))));
    }

    #[test]
    fn test_challenge_sign_and_verify() {
        let sk = random_signing_key();
        let vk = sk.verifying_key();
        let nonce = [0x99u8; 32];
        let mut sig = sign_challenge(&sk, &nonce);
        verify_challenge(&vk, &nonce, &sig).unwrap();
        sig[10] ^= 0x80;
        assert_eq!(
            verify_challenge(&vk, &nonce, &sig),
            Err(ProtoError::InvalidSignature)
        );
    }

    #[test]
    fn test_handshake_structs_and_fingerprint() {
        let init = HandshakeInit {
            session_id: "sess-1".into(),
            viewer_eph_pk: [0xAA; 32],
            session_nonce: [0xBB; 16],
        };
        let init_json = serde_json::to_string(&init).unwrap();
        assert_eq!(
            serde_json::from_str::<HandshakeInit>(&init_json).unwrap(),
            init
        );

        let ack = HandshakeAck {
            agent_eph_pk: [0xCC; 32],
            signature: vec![1, 2, 3],
        };
        let ack_json = serde_json::to_string(&ack).unwrap();
        assert_eq!(
            serde_json::from_str::<HandshakeAck>(&ack_json).unwrap(),
            ack
        );

        let fp = ed25519_fingerprint(&[0u8; 32]);
        assert_eq!(
            fp,
            "66:68:7a:ad:f8:62:bd:77:6c:8f:c1:8b:8e:9f:8e:20:08:97:14:85:6e:e2:33:b3:90:2a:59:1d:0d:5f:29:25"
        );
        assert_ne!(fp, ed25519_fingerprint(&[1u8; 32]));
    }
}
