//! Checking an xpub before it is sent to the server.
//!
//! Two inputs feed the "Add a wallet" form: the pasted text field and a JSON
//! file made by the offline `derive-xpub --json` tool. Both end in the same
//! private-key refusal, so a private key is caught the same way whichever
//! route it arrived by.

use std::fmt;

/// Prefixes of extended PRIVATE keys. Whoever holds one can spend, so it is
/// refused here, before anything is sent.
const PRIVATE_KEY_PREFIXES: [&str; 2] = ["xprv", "tprv"];

/// Why an xpub input was refused. Each message is shown to the merchant as-is
/// and never echoes any part of the input.
#[derive(Debug, PartialEq, Eq)]
pub enum XpubInputError {
    Unreadable,
    NotJson,
    MissingXpub,
    PrivateKey,
}

impl fmt::Display for XpubInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable => f.write_str("Could not read that file."),
            Self::NotJson => f.write_str(
                "That file is not JSON. Upload the output of derive-xpub --json.",
            ),
            Self::MissingXpub => f.write_str(
                "That file has no xpub. Upload the output of derive-xpub --json.",
            ),
            Self::PrivateKey => f.write_str(
                "That is a private key (xprv/tprv), not an xpub. Only the public key can be added here.",
            ),
        }
    }
}

/// Refuse a value that is a private key rather than an xpub.
pub fn check_not_private(xpub: &str) -> Result<(), XpubInputError> {
    if PRIVATE_KEY_PREFIXES
        .iter()
        .any(|prefix| xpub.starts_with(prefix))
    {
        Err(XpubInputError::PrivateKey)
    } else {
        Ok(())
    }
}

/// The trimmed `xpub` field of a `derive-xpub --json` document. Other fields
/// (`path`, `verification_addresses`) are ignored: the merchant compares those
/// against their own wallet, and this form does not need them.
pub fn xpub_from_export(text: &str) -> Result<String, XpubInputError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| XpubInputError::NotJson)?;
    let xpub = value
        .get("xpub")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(XpubInputError::MissingXpub)?;
    check_not_private(xpub)?;
    Ok(xpub.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XPUB: &str = "xpub6DCoCpSuQZB2jawqnGMEPS63ePKWkwWPH4TU45Q7LPXWuNd8TMtVxRrgjtEshuqpK3mdhaWHPFsBngh5GFZaM6si3yZdUsT8ddYM3PwnATt";

    fn export(xpub: &str) -> String {
        serde_json::json!({
            "xpub": xpub,
            "path": "m/44'/60'/0'",
            "verification_addresses": ["0x0000000000000000000000000000000000000001"],
        })
        .to_string()
    }

    #[test]
    fn valid_export_yields_its_xpub() {
        assert_eq!(xpub_from_export(&export(XPUB)), Ok(XPUB.to_string()));
    }

    #[test]
    fn surrounding_whitespace_is_trimmed() {
        let padded = format!("  {XPUB}\n");
        assert_eq!(xpub_from_export(&export(&padded)), Ok(XPUB.to_string()));
    }

    #[test]
    fn non_json_is_refused() {
        assert_eq!(
            xpub_from_export("this is not json"),
            Err(XpubInputError::NotJson)
        );
    }

    #[test]
    fn json_without_an_xpub_key_is_refused() {
        let text = serde_json::json!({ "path": "m/44'/60'/0'" }).to_string();
        assert_eq!(xpub_from_export(&text), Err(XpubInputError::MissingXpub));
    }

    #[test]
    fn json_that_is_not_an_object_is_refused() {
        assert_eq!(
            xpub_from_export("[\"xpub\"]"),
            Err(XpubInputError::MissingXpub)
        );
    }

    #[test]
    fn empty_or_non_string_xpub_is_refused() {
        assert_eq!(
            xpub_from_export(&export("   ")),
            Err(XpubInputError::MissingXpub)
        );
        let numeric = serde_json::json!({ "xpub": 42 }).to_string();
        assert_eq!(xpub_from_export(&numeric), Err(XpubInputError::MissingXpub));
    }

    #[test]
    fn private_key_in_an_export_is_refused() {
        let xprv = format!("xprv{}", &XPUB[4..]);
        assert_eq!(
            xpub_from_export(&export(&xprv)),
            Err(XpubInputError::PrivateKey)
        );
        let tprv = format!("tprv{}", &XPUB[4..]);
        assert_eq!(
            xpub_from_export(&export(&tprv)),
            Err(XpubInputError::PrivateKey)
        );
    }

    #[test]
    fn pasted_private_key_is_refused_and_pasted_xpub_passes() {
        assert_eq!(check_not_private(XPUB), Ok(()));
        assert_eq!(
            check_not_private(&format!("xprv{}", &XPUB[4..])),
            Err(XpubInputError::PrivateKey)
        );
        assert_eq!(
            check_not_private(&format!("tprv{}", &XPUB[4..])),
            Err(XpubInputError::PrivateKey)
        );
    }
}
