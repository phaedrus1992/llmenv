//! Read the account of a login from a `.claude.json`-shaped document (#3997).

use super::{AuthEntry, OAUTH_ACCOUNT_KEY, rfc3339_now};

/// Extract an [`AuthEntry`] from a `.claude.json`-shaped JSON document.
///
/// Returns `None` when `oauthAccount` is absent or missing required fields. Claude Code 2.1.339
/// names the account id `accountUuid`, and older builds named it `id`, so both are read. The new
/// name wins when a document holds both.
#[must_use]
pub(crate) fn extract_auth_entry(doc: &serde_json::Value) -> Option<AuthEntry> {
    let account = doc.get(OAUTH_ACCOUNT_KEY)?;
    let uuid = account
        .get("accountUuid")
        .or_else(|| account.get("id"))?
        .as_str()?
        .to_owned();
    if uuid.is_empty() {
        return None;
    }
    let email = account
        .get("emailAddress")
        .or_else(|| account.get("email"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    Some(AuthEntry {
        uuid,
        email,
        last_seen: rfc3339_now(),
        raw: account.clone(),
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::extract_auth_entry;
    use serde_json::json;

    #[test]
    fn the_account_uuid_key_of_claude_code_2_1_339_is_read() {
        let doc = json!({ "oauthAccount": {
            "accountUuid": "aaaaaaaa-0000-0000-0000-000000000001",
            "emailAddress": "user@example.com",
            "organizationUuid": "bbbbbbbb-0000-0000-0000-000000000002"
        }});
        let entry = extract_auth_entry(&doc).expect("an entry");
        assert_eq!(entry.uuid, "aaaaaaaa-0000-0000-0000-000000000001");
        assert_eq!(entry.email, "user@example.com");
        assert_eq!(
            entry.raw["organizationUuid"],
            "bbbbbbbb-0000-0000-0000-000000000002"
        );
    }

    #[test]
    fn the_account_uuid_wins_over_the_old_id_key() {
        let doc = json!({ "oauthAccount": { "accountUuid": "new", "id": "old" } });
        assert_eq!(extract_auth_entry(&doc).expect("an entry").uuid, "new");
    }

    proptest::proptest! {
        /// A non-empty `accountUuid` is always read back, whatever the other keys hold.
        #[test]
        fn a_non_empty_account_uuid_is_always_read(
            uuid in "[ -~]{1,40}",
            old in proptest::option::of("[ -~]{0,40}"),
        ) {
            let mut account = json!({ "accountUuid": uuid });
            if let Some(old) = old {
                account["id"] = json!(old);
            }
            let entry = extract_auth_entry(&json!({ "oauthAccount": account })).expect("an entry");
            proptest::prop_assert_eq!(&entry.uuid, &uuid);
        }
    }

    #[test]
    fn an_empty_account_uuid_gives_no_entry() {
        let doc = json!({ "oauthAccount": { "accountUuid": "" } });
        assert!(extract_auth_entry(&doc).is_none());
    }

    #[test]
    fn an_account_with_neither_key_gives_no_entry() {
        let doc = json!({ "oauthAccount": { "emailAddress": "user@example.com" } });
        assert!(extract_auth_entry(&doc).is_none());
    }
}
