//! The app's JWT: RS256 over a header and claims that GitHub expects, signed with the app's
//! private key (ADR-20261206-1451).

use std::time::{SystemTime, UNIX_EPOCH};

use base64ct::{Base64UrlUnpadded, Encoding};
use rsa::PrivateKey;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer};

use crate::json;

/// The JWT's header: RS256, the only algorithm GitHub accepts for an app.
const HEADER: &str = r#"{"alg":"RS256","typ":"JWT"}"#;

/// How far `iat` is backdated, in seconds, to tolerate clock drift.
const BACKDATE: u64 = 60;

/// How long after now the JWT expires, in seconds: with the backdating, a lifetime of nine
/// minutes from now and ten in all, the most GitHub allows.
const LIFETIME: u64 = 540;

/// The private key in the PEM text `pem`, in PKCS1 (`BEGIN RSA PRIVATE KEY`, what GitHub
/// hands out) or PKCS8 (`BEGIN PRIVATE KEY`) form; `None` if it is neither.
pub(crate) fn private_key(pem: &str) -> Option<PrivateKey> {
    let key = PrivateKey::from_pkcs1_pem(pem).or_else(|_| PrivateKey::from_pkcs8_pem(pem)).ok();
    assert!(key.is_none() || pem.contains("-----BEGIN"), "a decoded key had a PEM header");
    key
}

/// The seconds since 1970 now.
///
/// # Errors
///
/// When the clock is before 1970.
#[expect(
    clippy::disallowed_methods,
    reason = "a JWT's `iat` and `exp` are wall-clock times that GitHub checks against its own \
              clock; nothing else in this crate reads the clock (ADR-20261206-1451)"
)]
pub(crate) fn now() -> Result<u64, String> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = since.map_err(|_| "the clock is before 1970; set the clock".to_owned())?;
    assert!(seconds.as_secs() > BACKDATE, "the clock is after 1970");
    Ok(seconds.as_secs())
}

/// The JWT that `key` signs for the app with the client ID `client_id`, issued at `now`, in
/// seconds since 1970.
pub(crate) fn sign(key: PrivateKey, client_id: &str, now: u64) -> String {
    assert!(now > BACKDATE, "the time is after 1970");
    assert!(!client_id.is_empty(), "an app has a client ID");
    let issued = now - BACKDATE;
    let expires = now + LIFETIME;
    let issuer = json::quote(client_id);
    let claims = format!(r#"{{"iat":{issued},"exp":{expires},"iss":{issuer}}}"#);
    let header = Base64UrlUnpadded::encode_string(HEADER.as_bytes());
    let payload = Base64UrlUnpadded::encode_string(claims.as_bytes());
    let message = format!("{header}.{payload}");
    let signature = SigningKey::<Sha256>::new(key).sign(message.as_bytes());
    let encoded = Base64UrlUnpadded::encode_string(&signature.to_bytes());
    assert!(!encoded.is_empty(), "a signature has bytes");
    format!("{message}.{encoded}")
}
