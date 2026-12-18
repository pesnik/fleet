//! Who a home is signed in as: the state file's `oauthAccount`, optionally
//! overridden by the official `claude auth status --json`.

use crate::{read_json, run_env, state_file, ID, VENDOR};
use anyhow::Result;
use chrono::{DateTime, Utc};
use fleet_core::{
    account_key, AdapterManifest, AuthKind, Home, Host, LimitMode, LoginObservation, LoginSource,
};
use serde_json::Value;
use std::time::Duration;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn empty(home: &Home, now: DateTime<Utc>) -> LoginObservation {
    LoginObservation {
        agent: ID.into(),
        home_id: home.id.clone(),
        auth: AuthKind::None,
        account: None,
        org_name: None,
        email: None,
        plan: None,
        provider: None,
        login_expires_at: None,
        source: LoginSource::StateFile,
        observed_at: now,
    }
}

/// Observation from a parsed state file.
pub(crate) fn from_state(home: &Home, json: &Value, now: DateTime<Utc>) -> LoginObservation {
    let mut o = empty(home, now);
    let Some(a) = json.get("oauthAccount").filter(|v| v.is_object()) else {
        return o;
    };
    o.auth = AuthKind::Subscription;
    o.account =
        s(a, "accountUuid").map(|id| account_key(VENDOR, &id, s(a, "organizationUuid").as_deref()));
    o.org_name = s(a, "organizationName");
    o.email = s(a, "emailAddress");
    o.plan = s(a, "organizationType")
        .map(|t| t.strip_prefix("claude_").unwrap_or(&t).to_string())
        .or_else(|| s(a, "billingType"));
    o.provider = Some(VENDOR.into());
    o
}

/// Apply `claude auth status --json` output to an observation. Never logs the JSON.
pub(crate) fn apply_auth_status(mut o: LoginObservation, status: &Value) -> LoginObservation {
    o.source = LoginSource::AuthStatus;
    if status.get("loggedIn").and_then(Value::as_bool) == Some(false) {
        o.auth = AuthKind::None;
        o.account = None;
        return o;
    }
    if let Some(method) = status.get("authMethod").and_then(Value::as_str) {
        let m = method.to_ascii_lowercase();
        o.auth = if m == "none" {
            AuthKind::None
        } else if m == "claude.ai" {
            AuthKind::Subscription
        } else if m.contains("console") {
            AuthKind::ConsoleProfile
        } else if m.contains("api") {
            AuthKind::ApiKey
        } else {
            o.auth
        };
    }
    if let Some(p) = status.get("apiProvider").and_then(Value::as_str) {
        match p.to_ascii_lowercase().as_str() {
            "firstparty" => o.provider = Some(VENDOR.into()),
            "bedrock" | "vertex" | "foundry" => {
                o.provider = Some(p.to_ascii_lowercase());
                o.auth = AuthKind::ThirdPartyProvider;
            }
            _ => {}
        }
    }
    if let Some(plan) = s(status, "subscriptionType") {
        o.plan = Some(plan);
    }
    if let Some(v) = status.get("loginExpiresAt") {
        o.login_expires_at = v
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok().map(Into::into))
            .or_else(|| v.as_i64().and_then(DateTime::from_timestamp_millis));
    }
    // The status has no account UUID: keep the state file's unless the org differs.
    if let (Some(org), Some(key)) = (s(status, "orgId"), o.account.as_deref()) {
        if key.splitn(3, ':').nth(2) != Some(org.as_str()) {
            o.account = None;
        }
    }
    o
}

pub(crate) fn observe(
    m: &AdapterManifest,
    host: &Host,
    home: &Home,
    mode: LimitMode,
) -> Result<Option<LoginObservation>> {
    let Some(json) = read_json(host, m, &state_file(host, home))? else {
        return Ok(None);
    };
    let base = from_state(home, &json, Utc::now());
    if mode == LimitMode::Cached {
        return Ok(Some(base));
    }
    match run_status(m, host, home) {
        Ok(Some(status)) => Ok(Some(apply_auth_status(base, &status))),
        Ok(None) => Ok(Some(base)),
        Err(e) => {
            eprintln!(
                "fleet-claude: auth status for {} failed ({e}); using state file",
                home.label
            );
            Ok(Some(base))
        }
    }
}

fn run_status(m: &AdapterManifest, host: &Host, home: &Home) -> Result<Option<Value>> {
    let (k, v) = run_env(home, host);
    let out = host.run(
        m,
        "claude",
        &["auth", "status", "--json"],
        &[(k.as_str(), v.as_deref())],
        Some(&host.cache_dir().join("probe")),
        Duration::from_secs(30),
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(serde_json::from_str(text.trim()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> LoginObservation {
        let home = Home {
            agent: ID.into(),
            id: "claude-code:/h".into(),
            label: "h".into(),
            path: "/h".into(),
            layout: "user".into(),
            auto: true,
        };
        let state = json!({"oauthAccount":{"accountUuid":"a1","organizationUuid":"o1","organizationType":"claude_pro"}});
        from_state(&home, &state, Utc::now())
    }

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn logged_out_clears_account() {
        let o = apply_auth_status(base(), &parse(r#"{"loggedIn":false,"authMethod":"none"}"#));
        assert_eq!(
            (o.auth, o.account.clone(), o.source),
            (AuthKind::None, None, LoginSource::AuthStatus)
        );
    }

    #[test]
    fn subscription_keeps_state_account_and_reads_plan_and_expiry() {
        let s = r#"{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"max","orgId":"o1","loginExpiresAt":"2026-12-20T00:00:00Z"}"#;
        let o = apply_auth_status(base(), &parse(s));
        assert_eq!(o.auth, AuthKind::Subscription);
        assert_eq!(o.account.as_deref(), Some("anthropic:a1:o1"));
        assert_eq!(
            (o.plan.as_deref(), o.provider.as_deref()),
            (Some("max"), Some("anthropic"))
        );
        assert_eq!(
            o.login_expires_at.unwrap().to_rfc3339(),
            "2026-12-20T00:00:00+00:00"
        );
        assert_eq!(o.source, LoginSource::AuthStatus);
    }

    #[test]
    fn org_mismatch_drops_account() {
        let o = apply_auth_status(
            base(),
            &parse(r#"{"loggedIn":true,"authMethod":"claude.ai","orgId":"other"}"#),
        );
        assert!(o.account.is_none());
    }

    #[test]
    fn auth_methods_and_providers() {
        let k = |s: &str| apply_auth_status(base(), &parse(s));
        assert_eq!(
            k(r#"{"loggedIn":true,"authMethod":"console"}"#).auth,
            AuthKind::ConsoleProfile
        );
        assert_eq!(
            k(r#"{"loggedIn":true,"authMethod":"oauth_console"}"#).auth,
            AuthKind::ConsoleProfile
        );
        assert_eq!(
            k(r#"{"loggedIn":true,"authMethod":"api_key"}"#).auth,
            AuthKind::ApiKey
        );
        assert_eq!(
            k(r#"{"loggedIn":true,"authMethod":"none"}"#).auth,
            AuthKind::None
        );
        let o = k(r#"{"loggedIn":true,"authMethod":"api_key","apiProvider":"bedrock"}"#);
        assert_eq!(
            (o.auth, o.provider.as_deref()),
            (AuthKind::ThirdPartyProvider, Some("bedrock"))
        );
        assert_eq!(
            k(r#"{"loggedIn":true,"apiProvider":"vertex"}"#)
                .provider
                .as_deref(),
            Some("vertex")
        );
        assert_eq!(
            k(r#"{"loggedIn":true,"apiProvider":"foundry"}"#).auth,
            AuthKind::ThirdPartyProvider
        );
    }
}
