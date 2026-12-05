//! B5: signed, short-lived bundle links for agents that cannot read the
//! Windows disk (SSH, a remote box, some containers).
//!
//! `http://127.0.0.1:<port>/b/<bundle_id>?t=<exp>.<mac>` serves the
//! (masked) manifest, `/b/<bundle_id>/<file>?t=...` one (masked) image.
//! `mac` is HMAC-SHA256 over the bundle id and the expiry with a key that
//! only the app knows (`mcp.http.link_key`): a link opens one bundle, at
//! most for an hour ([`MAX_TTL_SECS`]). Revoking = a new key, which kills
//! every link at once. The token never reaches a log line.

use sha2::{Digest, Sha256};

/// Longest life of a link.
pub const MAX_TTL_SECS: u64 = 3600;

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .fold(String::with_capacity(b.len() * 2), |mut s, x| {
            use std::fmt::Write as _;
            let _ = write!(s, "{x:02x}");
            s
        })
}

fn mac(key: &str, bundle_id: &str, exp: u64) -> String {
    hex(&hmac_sha256(
        key.as_bytes(),
        format!("pixtray-bundle-link\n{bundle_id}\n{exp}").as_bytes(),
    ))
}

/// Token for `bundle_id` valid until `exp` (Unix seconds).
#[must_use]
pub fn sign(key: &str, bundle_id: &str, exp: u64) -> String {
    format!("{exp}.{}", mac(key, bundle_id, exp))
}

/// Why a link is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Malformed, forged, for another bundle, or signed with a revoked key.
    Invalid,
    /// Past its expiry.
    Expired,
}

/// Check a token for `bundle_id` at time `now` (Unix seconds).
///
/// # Errors
/// [`Refusal`] when the link must not open.
pub fn verify(key: &str, bundle_id: &str, token: &str, now: u64) -> Result<(), Refusal> {
    if key.len() < 32 {
        return Err(Refusal::Invalid);
    }
    let (exp, got) = token.split_once('.').ok_or(Refusal::Invalid)?;
    let exp: u64 = exp.parse().map_err(|_| Refusal::Invalid)?;
    let want = mac(key, bundle_id, exp);
    let same = want.len() == got.len()
        && want
            .bytes()
            .zip(got.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    if !same {
        return Err(Refusal::Invalid);
    }
    // A link signed for longer than the maximum is not ours.
    if exp > now.saturating_add(MAX_TTL_SECS + 60) {
        return Err(Refusal::Invalid);
    }
    if now > exp {
        return Err(Refusal::Expired);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let m = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&m),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_link_opens_its_bundle_until_it_expires() {
        let t = sign(KEY, "01ABC", 1_000);
        assert_eq!(verify(KEY, "01ABC", &t, 999), Ok(()));
        assert_eq!(verify(KEY, "01ABC", &t, 1_000), Ok(()));
        assert_eq!(verify(KEY, "01ABC", &t, 1_001), Err(Refusal::Expired));
    }

    #[test]
    fn forged_moved_or_revoked_links_fail() {
        let t = sign(KEY, "01ABC", 1_000);
        // Another bundle.
        assert_eq!(verify(KEY, "01ABD", &t, 900), Err(Refusal::Invalid));
        // A longer life written by hand.
        let longer = t.replacen("1000", "9000", 1);
        assert_eq!(verify(KEY, "01ABC", &longer, 900), Err(Refusal::Invalid));
        // A new key (revocation).
        let other = "f".repeat(48);
        assert_eq!(verify(&other, "01ABC", &t, 900), Err(Refusal::Invalid));
        // Garbage, and no key at all.
        for bad in ["", "1000", "x.y", "1000.zz"] {
            assert_eq!(verify(KEY, "01ABC", bad, 900), Err(Refusal::Invalid));
        }
        assert_eq!(verify("", "01ABC", &t, 900), Err(Refusal::Invalid));
    }

    #[test]
    fn links_signed_for_too_long_are_refused() {
        let t = sign(KEY, "01ABC", 100_000);
        assert_eq!(verify(KEY, "01ABC", &t, 1_000), Err(Refusal::Invalid));
    }
}
