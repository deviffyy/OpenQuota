use std::path::Path;

use serde_json::{json, Value};

use super::{active_session, reading, CodexError, Server};
use crate::providers::codex::reset_claim::ResetClaimOutcome as Outcome;

pub(in crate::providers::codex) async fn claim_reset(
    home: &Path,
    identity: &str,
    request_id: &str,
    select: impl FnOnce(&Value) -> Result<String, Outcome>,
    still_current: impl FnOnce() -> bool,
) -> Outcome {
    let Ok(mut server) = Server::start(home).await else {
        return Outcome::Failed;
    };
    let result = claim(&mut server, identity, request_id, select, still_current).await;
    server.stop().await;
    result.unwrap_or(Outcome::Failed)
}

trait Session {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError>;
}

impl Session for Server {
    async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
        self.call(method, params).await
    }
}

async fn sessions(session: &mut impl Session) -> Result<Value, CodexError> {
    session
        .request(
            "accountSession/list",
            json!({"refreshWorkspaceMetadata":false}),
        )
        .await
}

async fn claim(
    server: &mut impl Session,
    identity: &str,
    request_id: &str,
    select: impl FnOnce(&Value) -> Result<String, Outcome>,
    still_current: impl FnOnce() -> bool,
) -> Result<Outcome, CodexError> {
    let before = sessions(server).await?;
    let account = active_session(&before)?;
    let limits = server.request("account/rateLimits/read", json!({})).await?;
    if reading(account, &limits)?.identity != identity {
        return Err(CodexError::ProfileChanged);
    }
    let credit = match select(&limits["rateLimitResetCredits"]) {
        Ok(id) if !id.trim().is_empty() => id,
        Ok(_) => return Ok(Outcome::Failed),
        Err(outcome) => return Ok(outcome),
    };
    // A refresh, disconnect or workspace switch can race the credit lookup.
    let after = sessions(server).await?;
    let current = active_session(&after)?;
    if account["sessionId"].as_str().is_none_or(|id| id.is_empty())
        || current["sessionId"] != account["sessionId"]
        || current["selectedWorkspaceAccountId"] != account["selectedWorkspaceAccountId"]
        || current["userId"] != account["userId"]
        || !still_current()
    {
        return Err(CodexError::ProfileChanged);
    }
    let response = server
        .request(
            "account/rateLimitResetCredit/consume",
            json!({
                "creditId":credit,"idempotencyKey":request_id,
            }),
        )
        .await?;
    Ok(match response["outcome"].as_str() {
        Some("reset" | "alreadyRedeemed") => Outcome::Success,
        Some("nothingToReset") => Outcome::NothingToReset,
        Some("noCredit") => Outcome::NoCredit,
        _ => Outcome::Failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::codex::auth::member_key_for;

    struct FakeSession {
        account: Value,
        limits: Value,
        requests: Vec<(String, Value)>,
        outcome: &'static str,
    }

    fn session() -> FakeSession {
        FakeSession {
            account: json!({"sessionId":"one","userId":"member","selectedWorkspaceAccountId":"work","isActive":true}),
            limits: json!({"accountId":"work","rateLimits":{"primary":{"usedPercent":100}},
              "rateLimitResetCredits":{"availableCount":1,"credits":[{"id":"selected","expiresAt":4_102_444_800_i64,"status":"available"}]}}),
            requests: vec![],
            outcome: "reset",
        }
    }
    impl Session for FakeSession {
        async fn request(&mut self, method: &str, params: Value) -> Result<Value, CodexError> {
            self.requests.push((method.into(), params));
            Ok(match method {
                "accountSession/list" if self.requests.len() == 1 => {
                    json!({"sessions":[session().account]})
                }
                "accountSession/list" => json!({"sessions":[self.account]}),
                "account/rateLimits/read" => self.limits.clone(),
                "account/rateLimitResetCredit/consume" => json!({"outcome":self.outcome}),
                _ => panic!("unexpected method"),
            })
        }
    }
    fn run(server: &mut FakeSession, active: bool) -> Result<Outcome, CodexError> {
        tauri::async_runtime::block_on(claim(
            server,
            &member_key_for("work", "member"),
            "same-request",
            |credits| {
                credits["credits"][0]["id"]
                    .as_str()
                    .map(String::from)
                    .ok_or(Outcome::NoCredit)
            },
            || active,
        ))
    }

    #[test]
    fn private_cli_targets_exactly_one_credit_and_preserves_the_retry_key() {
        for (code, expected) in [
            ("reset", Outcome::Success),
            ("alreadyRedeemed", Outcome::Success),
            ("nothingToReset", Outcome::NothingToReset),
            ("noCredit", Outcome::NoCredit),
            ("unknown", Outcome::Failed),
        ] {
            let mut server = session();
            server.outcome = code;
            assert_eq!(run(&mut server, true).unwrap(), expected);
            assert_eq!(server.requests.len(), 4);
            assert_eq!(
                server.requests[3],
                (
                    "account/rateLimitResetCredit/consume".into(),
                    json!({"creditId":"selected","idempotencyKey":"same-request"})
                )
            );
        }
    }

    #[test]
    fn private_cli_stops_before_consumption_if_any_part_of_the_target_changed() {
        for field in [
            "sessionId",
            "selectedWorkspaceAccountId",
            "userId",
            "accountId",
            "removed",
            "missing",
        ] {
            let mut server = session();
            match field {
                "accountId" => server.limits[field] = json!("other"),
                "missing" => server.limits["rateLimitResetCredits"] = Value::Null,
                "removed" => {}
                _ => server.account[field] = json!("changed"),
            }
            assert!(matches!(
                run(&mut server, field != "removed"),
                Err(CodexError::ProfileChanged) | Ok(Outcome::NoCredit)
            ));
            assert!(!server
                .requests
                .iter()
                .any(|(method, _)| method == "account/rateLimitResetCredit/consume"));
        }
    }
}
