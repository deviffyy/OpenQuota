use std::{
    fs,
    path::{Path, PathBuf},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::Value;

use super::CodexError;

#[derive(Debug, Clone)]
pub struct CodexAuthState {
    source: AuthSource,
    pub document: Value,
    pub access_token: String,
    pub account_id: Option<String>,
}

#[derive(Debug, Clone)]
enum AuthSource {
    File(PathBuf),
    #[cfg(target_os = "macos")]
    Keychain,
}

impl CodexAuthState {
    pub fn has_local_credentials() -> bool {
        let file_credentials = auth_paths().into_iter().any(|path| {
            fs::read_to_string(path)
                .ok()
                .and_then(|text| parse_auth_document(&text))
                .is_some_and(|document| auth_document_has_credentials(&document))
        });
        file_credentials
            || keychain_document().is_some_and(|document| auth_document_has_credentials(&document))
    }

    pub fn load_candidates() -> Result<Vec<Self>, CodexError> {
        let mut candidates = Vec::new();
        let mut api_key_only = false;
        for path in auth_paths() {
            if !path.is_file() {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(document) = parse_auth_document(&text) else {
                continue;
            };
            let access_token = document
                .pointer("/tokens/access_token")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            if let Some(access_token) = access_token {
                candidates.push(Self {
                    source: AuthSource::File(path),
                    account_id: string_at(&document, "/tokens/account_id"),
                    document,
                    access_token,
                });
                continue;
            }
            api_key_only |= document
                .get("OPENAI_API_KEY")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty());
        }
        if let Some(state) = load_keychain_candidate() {
            candidates.push(state);
        }
        if !candidates.is_empty() {
            Ok(candidates)
        } else if api_key_only {
            Err(CodexError::ApiKeyOnly)
        } else {
            Err(CodexError::NotLoggedIn)
        }
    }

    pub(super) fn observed_login() -> Option<Self> {
        Self::load_candidates()
            .ok()?
            .into_iter()
            .find(|state| state.account_identity().is_some())
    }

    pub(super) fn account_label(&self) -> Option<String> {
        ["id_token", "access_token"]
            .into_iter()
            .find_map(|field| {
                let claims = jwt_payload(self.document["tokens"][field].as_str()?)?;
                display_email(&claims["email"])
                    .or_else(|| display_email(&claims["https://api.openai.com/profile"]["email"]))
            })
            .or_else(|| display_email(&self.document["email"]))
    }

    pub(super) fn account_identity(&self) -> Option<String> {
        self.account_id
            .as_deref()
            .and_then(nonempty_lowercase)
            .or_else(|| {
                self.document
                    .pointer("/tokens/id_token")
                    .and_then(Value::as_str)
                    .and_then(jwt_payload)
                    .and_then(|payload| {
                        payload
                            .pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id")
                            .or_else(|| payload.get("chatgpt_account_id"))
                            .and_then(Value::as_str)
                            .and_then(nonempty_lowercase)
                    })
            })
    }

    pub(super) fn identity_key(&self) -> Option<String> {
        self.member_key().or_else(|| self.workspace_key())
    }

    /// An automatic reading may rely on a workspace alone in a single-account
    /// setup. With linked profiles, that could describe any member of the team.
    pub(super) fn usage_identity(
        &self,
        single_account: bool,
    ) -> Result<Option<String>, CodexError> {
        if single_account {
            return Ok(self.identity_key());
        }
        self.profile_key()
            .map(Some)
            .ok_or(CodexError::UnverifiedAccount)
    }

    pub(super) fn workspace_key(&self) -> Option<String> {
        self.account_identity()
            .map(|identity| crate::hashing::sha256_hex(identity.as_bytes()))
    }

    /// A ChatGPT account ID can describe a workspace shared by multiple members.
    /// Never use a display name or an email to decide which member owns a login.
    pub(super) fn member_key(&self) -> Option<String> {
        self.resolve_member(&self.account_identity()?, false)
    }

    /// A selected profile must identify the workspace sent with the usage
    /// request. Don't bind an inferred or conflicting workspace to a card.
    pub(super) fn profile_key(&self) -> Option<String> {
        let workspace = nonempty_lowercase(self.account_id.as_deref()?)?;
        self.resolve_member(&workspace, true)
    }

    fn resolve_member(&self, workspace: &str, require_consistency: bool) -> Option<String> {
        let mut member = None;
        for field in ["access_token", "id_token"] {
            let Some(claims) = self.document["tokens"][field]
                .as_str()
                .and_then(jwt_payload)
            else {
                continue;
            };
            let auth = claims.get("https://api.openai.com/auth").unwrap_or(&claims);
            if require_consistency
                && auth["chatgpt_account_id"]
                    .as_str()
                    .and_then(nonempty_lowercase)
                    .is_some_and(|account| account != workspace)
            {
                return None;
            }
            if let Some(user) = auth
                .get("chatgpt_user_id")
                .or_else(|| auth.get("user_id"))
                .and_then(Value::as_str)
                .and_then(nonempty_lowercase)
            {
                if member.as_ref().is_some_and(|previous| previous != &user) {
                    return None;
                }
                member = Some(user);
                if !require_consistency {
                    break;
                }
            }
        }
        Some(member_key_for(workspace, &member?))
    }

    pub fn reload(&self) -> Result<Self, CodexError> {
        match &self.source {
            AuthSource::File(path) => load_from_path(path),
            #[cfg(target_os = "macos")]
            AuthSource::Keychain => load_from_keychain(),
        }
    }
}

pub(super) fn load_from_path(path: &Path) -> Result<CodexAuthState, CodexError> {
    let text = fs::read_to_string(path).map_err(|_| CodexError::InvalidAuth)?;
    let document = parse_auth_document(&text).ok_or(CodexError::InvalidAuth)?;
    let access_token = string_at(&document, "/tokens/access_token")
        .filter(|value| !value.trim().is_empty())
        .ok_or(CodexError::NotLoggedIn)?;
    Ok(CodexAuthState {
        source: AuthSource::File(path.to_path_buf()),
        account_id: string_at(&document, "/tokens/account_id"),
        document,
        access_token,
    })
}

#[cfg(target_os = "macos")]
fn keychain_document() -> Option<Value> {
    use security_framework::passwords::{generic_password, PasswordOptions};

    let bytes = generic_password(PasswordOptions::new_generic_password("Codex Auth", "")).ok()?;
    parse_auth_document(std::str::from_utf8(&bytes).ok()?)
}

#[cfg(target_os = "macos")]
fn load_keychain_candidate() -> Option<CodexAuthState> {
    let document = keychain_document()?;
    let access_token =
        string_at(&document, "/tokens/access_token").filter(|value| !value.is_empty())?;
    Some(CodexAuthState {
        source: AuthSource::Keychain,
        account_id: string_at(&document, "/tokens/account_id"),
        document,
        access_token,
    })
}

#[cfg(not(target_os = "macos"))]
fn load_keychain_candidate() -> Option<CodexAuthState> {
    None
}

#[cfg(not(target_os = "macos"))]
fn keychain_document() -> Option<Value> {
    None
}

#[cfg(target_os = "macos")]
fn load_from_keychain() -> Result<CodexAuthState, CodexError> {
    let document = keychain_document().ok_or(CodexError::NotLoggedIn)?;
    let access_token = string_at(&document, "/tokens/access_token")
        .filter(|value| !value.is_empty())
        .ok_or(CodexError::NotLoggedIn)?;
    Ok(CodexAuthState {
        source: AuthSource::Keychain,
        account_id: string_at(&document, "/tokens/account_id"),
        document,
        access_token,
    })
}

pub fn auth_paths() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    candidate_paths(
        &home,
        crate::provider_environment::value("CODEX_HOME")
            .map(PathBuf::from)
            .as_deref(),
    )
}

fn candidate_paths(home: &Path, codex_home: Option<&Path>) -> Vec<PathBuf> {
    if let Some(codex_home) = codex_home.filter(|path| !path.as_os_str().is_empty()) {
        return vec![codex_home.join("auth.json")];
    }
    vec![
        home.join(".config").join("codex").join("auth.json"),
        home.join(".codex").join("auth.json"),
    ]
}

fn parse_auth_document(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().or_else(|| {
        let trimmed = text.trim();
        if !trimmed.len().is_multiple_of(2) || !trimmed.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return None;
        }
        let bytes = (0..trimmed.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&trimmed[index..index + 2], 16).ok())
            .collect::<Option<Vec<_>>>()?;
        serde_json::from_slice(&bytes).ok()
    })
}

// Only use these claims to reject mismatched CLI sessions. The provider
// authenticates the request and checks workspace access.
pub(super) fn activity_identity(token: &str) -> Option<String> {
    let claims = jwt_payload(token)?;
    let auth = claims.get("https://api.openai.com/auth")?;
    let workspace = nonempty_lowercase(auth["chatgpt_account_id"].as_str()?)?;
    let member = nonempty_lowercase(
        auth.get("chatgpt_user_id")
            .or_else(|| auth.get("user_id"))?
            .as_str()?,
    )?;
    Some(member_key_for(&workspace, &member))
}

fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn display_email(value: &Value) -> Option<String> {
    let email = value.as_str()?.trim();
    let (local, domain) = email.split_once('@')?;
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || email.len() > 254
        || email.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(email.to_owned())
}

pub(super) fn member_key_for(workspace: &str, user: &str) -> String {
    crate::hashing::sha256_hex(format!("{workspace}\0{user}").as_bytes())
}

pub(super) fn nonempty_lowercase(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_ascii_lowercase())
}

fn string_at(document: &Value, pointer: &str) -> Option<String> {
    document
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn auth_document_has_credentials(document: &Value) -> bool {
    document
        .pointer("/tokens/access_token")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    use serde_json::json;

    use super::{
        auth_document_has_credentials, candidate_paths, parse_auth_document, AuthSource,
        CodexAuthState,
    };

    #[test]
    fn labels_prefer_the_sign_in_email_and_never_replace_identity() {
        let token = |claims: serde_json::Value| {
            format!(
                "header.{}.signature",
                URL_SAFE_NO_PAD.encode(claims.to_string())
            )
        };
        let access =
            token(json!({"https://api.openai.com/profile":{"email":"member@example.invalid"}}));
        let mut login = CodexAuthState {
            source: AuthSource::File("auth.json".into()),
            document: json!({"tokens":{
                "id_token":token(json!({"email":" Test@example.invalid "})),
                "access_token":access
            }}),
            access_token: access,
            account_id: None,
        };
        assert_eq!(
            login.account_label().as_deref(),
            Some("Test@example.invalid")
        );
        assert!(login.identity_key().is_none());
        login.document["tokens"]["id_token"] = json!("invalid");
        assert_eq!(
            login.account_label().as_deref(),
            Some("member@example.invalid")
        );
        login.document = json!({"email":"example@example.invalid"});
        assert_eq!(
            login.account_label().as_deref(),
            Some("example@example.invalid")
        );
        for value in ["", "anonymous", "broken@@example.com", "a@b\nother"] {
            assert!(super::display_email(&json!(value)).is_none());
        }
    }

    #[test]
    fn login_keys_follow_members_and_workspaces_across_token_rotations() {
        let login = |workspace: &str, user: &str, nonce: &str| {
            let claims =
                json!({"https://api.openai.com/auth": {"chatgpt_user_id":user}, "nonce":nonce});
            let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
            let access_token = format!("header.{payload}.signature");
            CodexAuthState {
                source: AuthSource::File("auth.json".into()),
                document: json!({"tokens":{"access_token":access_token},"email":"same@example.invalid"}),
                access_token,
                account_id: Some(workspace.into()),
            }
        };
        let original = login("work", "alice", "first");
        let second = login("work", "bob", "second");
        assert_eq!(original.workspace_key(), second.workspace_key());
        assert_ne!(original.identity_key(), second.identity_key());
        assert_ne!(
            original.identity_key(),
            login("personal", "alice", "first").identity_key()
        );
        assert_eq!(
            original.identity_key(),
            login("work", "alice", "renewed").identity_key()
        );
    }

    #[test]
    fn codex_home_replaces_default_candidates() {
        assert_eq!(
            candidate_paths(Path::new("/users/me"), Some(Path::new("/custom/codex"))),
            vec![Path::new("/custom/codex/auth.json")]
        );
    }

    #[test]
    fn parses_hex_encoded_auth_without_exposing_tokens() {
        let raw = r#"{"tokens":{"access_token":"placeholder"}}"#;
        let hex = raw
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            parse_auth_document(&hex)
                .unwrap()
                .pointer("/tokens/access_token")
                .and_then(|value| value.as_str()),
            Some("placeholder")
        );
    }

    #[test]
    fn local_detection_only_accepts_a_usable_access_token() {
        assert!(auth_document_has_credentials(
            &json!({"tokens":{"access_token":"placeholder"}})
        ));
        assert!(!auth_document_has_credentials(
            &json!({"OPENAI_API_KEY":"placeholder"})
        ));
        assert!(!auth_document_has_credentials(
            &json!({"tokens":{"refresh_token":"placeholder"}})
        ));
        assert!(!auth_document_has_credentials(
            &json!({"tokens":{"access_token":""}})
        ));
    }

    #[test]
    fn account_identity_prefers_the_explicit_id_and_falls_back_to_the_id_token() {
        let state = CodexAuthState {
            source: AuthSource::File("auth.json".into()),
            document: json!({}),
            access_token: "access".into(),
            account_id: Some("  ACCOUNT-A  ".into()),
        };
        assert_eq!(state.account_identity().as_deref(), Some("account-a"));

        let payload = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&json!({
                "https://api.openai.com/auth": {"chatgpt_account_id": "Account-B"}
            }))
            .unwrap(),
        );
        let state = CodexAuthState {
            source: AuthSource::File("auth.json".into()),
            document: json!({"tokens": {"id_token": format!("header.{payload}.signature")}}),
            access_token: "access".into(),
            account_id: None,
        };
        assert_eq!(state.account_identity().as_deref(), Some("account-b"));
    }
}
