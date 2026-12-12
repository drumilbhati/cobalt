//! HS256 JWT minting/verification and SHA-256 refresh token hashing.

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use cobalt_protocol::SessionMode;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JwtClaims {
    pub sub: Uuid,
    pub email: String,
    pub display_name: String,
    pub mode: SessionMode,
    pub invite_id: Option<String>,
    pub exp: i64,
    pub iat: i64,
}

/// Mints a signed HS256 JWT and returns `(token, expires_at)`.
pub fn mint_access_token(
    secret: &str,
    user_id: Uuid,
    email: &str,
    display_name: &str,
    mode: SessionMode,
    invite_id: Option<String>,
    ttl: Duration,
) -> Result<(String, DateTime<Utc>)> {
    let now = Utc::now();
    let expires_at = now + ttl;
    let claims = JwtClaims {
        sub: user_id,
        email: email.to_string(),
        display_name: display_name.to_string(),
        mode,
        invite_id,
        exp: expires_at.timestamp(),
        iat: now.timestamp(),
    };

    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .context("failed to encode JWT")?;

    Ok((token, expires_at))
}

/// Verifies an HS256 JWT and returns its claims.
pub fn verify_access_token(secret: &str, token: &str) -> Result<JwtClaims> {
    let data = decode::<JwtClaims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .context("invalid or expired JWT")?;
    Ok(data.claims)
}

/// Hashes opaque refresh tokens with SHA-256 before database storage.
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex::encode(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mint_and_verify_jwt_round_trip_and_reject_wrong_secret() {
        let user_id = Uuid::new_v4();
        let (token, _) = mint_access_token(
            "super-secret-signing-key",
            user_id,
            "ada@cobalt.dev",
            "Ada Lovelace",
            SessionMode::B2cPractice,
            None,
            Duration::minutes(30),
        )
        .unwrap();

        let claims = verify_access_token("super-secret-signing-key", &token).unwrap();
        assert_eq!(claims.sub, user_id);
        assert_eq!(claims.email, "ada@cobalt.dev");
        assert_eq!(claims.mode, SessionMode::B2cPractice);

        assert!(verify_access_token("wrong-secret", &token).is_err());
    }
}
