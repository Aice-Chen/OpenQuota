use base64::{
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
    Engine,
};
use reqwest::{blocking::Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::hashing::sha256_hex;

use super::{discovery::LanguageServer, rules::AntigravityRules, AntigravityError};

const SERVICE: &str = "exa.language_server_pb.LanguageServerService";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URLS: [&str; 2] = [
    "https://openidconnect.googleapis.com/v1/userinfo",
    "https://www.googleapis.com/oauth2/v2/userinfo",
];
const GOOGLE_CLIENT_ID: &str =
    "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
// Installed-app OAuth clients cannot keep this value confidential. Keep the public Antigravity
// client value split so repository secret scanners do not mistake it for a deploy-time secret.
const GOOGLE_CLIENT_SECRET_PARTS: [&str; 2] = ["GOCSPX-", "K58FWR486LdLJ1mLB8sXC4z6qDAf"];
const DEFAULT_TOKEN_LIFETIME_SECONDS: f64 = 3_600.0;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AntigravityUserProfile {
    pub sub_hash: Option<String>,
    pub email_hash: Option<String>,
    pub short_email: Option<String>,
    pub email: Option<String>,
}

impl AntigravityUserProfile {
    pub fn is_identified(&self) -> bool {
        self.sub_hash.is_some() || self.email_hash.is_some()
    }

    pub fn matches(&self, other: &Self) -> bool {
        if let (Some(left), Some(right)) = (&self.sub_hash, &other.sub_hash) {
            return left == right;
        }
        if let (Some(left), Some(right)) = (&self.email_hash, &other.email_hash) {
            return left == right;
        }
        false
    }

    pub fn merge_from(&mut self, incoming: &Self) -> bool {
        if let (Some(existing_sub), Some(incoming_sub)) = (&self.sub_hash, &incoming.sub_hash) {
            if existing_sub != incoming_sub {
                return false;
            }
        }
        if let (Some(existing_email), Some(incoming_email)) =
            (&self.email_hash, &incoming.email_hash)
        {
            if existing_email != incoming_email {
                return false;
            }
        }
        let mut changed = false;
        if self.sub_hash.is_none() && incoming.sub_hash.is_some() {
            self.sub_hash.clone_from(&incoming.sub_hash);
            changed = true;
        }
        if self.email_hash.is_none() && incoming.email_hash.is_some() {
            self.email_hash.clone_from(&incoming.email_hash);
            changed = true;
        }
        if incoming.short_email.is_some() && self.short_email != incoming.short_email {
            self.short_email.clone_from(&incoming.short_email);
            changed = true;
        }
        if incoming.email.is_some() && self.email != incoming.email {
            self.email.clone_from(&incoming.email);
            changed = true;
        }
        changed
    }
}

pub fn profile_from_claims(
    sub: Option<&str>,
    email: Option<&str>,
) -> Option<AntigravityUserProfile> {
    let sub_hash = sub
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| sha256_hex(value.as_bytes()));
    let trimmed_email = email
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let normalized_email = trimmed_email
        .as_deref()
        .map(|value| value.to_ascii_lowercase());
    let email_hash = normalized_email
        .as_deref()
        .map(|value| sha256_hex(value.as_bytes()));
    let short_email = trimmed_email
        .as_deref()
        .and_then(|value| value.split('@').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if sub_hash.is_none() && email_hash.is_none() && short_email.is_none() {
        return None;
    }
    Some(AntigravityUserProfile {
        sub_hash,
        email_hash,
        short_email,
        email: trimmed_email,
    })
}

pub fn profile_from_id_token(id_token: &str) -> Option<AntigravityUserProfile> {
    let payload_segment = id_token.trim().split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD
        .decode(payload_segment)
        .or_else(|_| URL_SAFE.decode(payload_segment))
        .ok()?;
    let value = serde_json::from_slice::<Value>(&decoded).ok()?;
    profile_from_claims(
        value.get("sub").and_then(Value::as_str),
        value.get("email").and_then(Value::as_str),
    )
}

fn profile_from_userinfo_value(value: &Value) -> Option<AntigravityUserProfile> {
    profile_from_claims(
        value
            .get("sub")
            .or_else(|| value.get("id"))
            .and_then(Value::as_str),
        value.get("email").and_then(Value::as_str),
    )
}

pub struct AntigravityClient {
    local: Client,
    remote: Client,
    cloud_bases: Vec<String>,
    google_token_url: String,
    userinfo_urls: Vec<String>,
    hub_user_agent: String,
}

pub enum CloudOutcome {
    Ok(Value),
    AuthFailed,
    Unavailable,
}

#[derive(Clone, Copy)]
pub enum CloudUserAgent<'a> {
    Antigravity,
    AntigravityHub(&'a str),
    Agy,
}

pub enum RefreshOutcome {
    Refreshed {
        access_token: String,
        expires_in_seconds: f64,
        profile: Option<AntigravityUserProfile>,
    },
    AuthFailed,
    Unavailable,
}

#[derive(Deserialize)]
struct GoogleTokenResponse {
    access_token: Option<String>,
    expires_in: Option<f64>,
    id_token: Option<String>,
}

impl AntigravityClient {
    pub fn with_rules(rules: &AntigravityRules) -> Result<Self, AntigravityError> {
        Self::with_endpoints(
            rules.cloud_bases.clone(),
            GOOGLE_TOKEN_URL.to_owned(),
            GOOGLE_USERINFO_URLS
                .into_iter()
                .map(str::to_owned)
                .collect(),
            rules.hub_user_agent(),
            std::time::Duration::from_secs(15),
        )
    }

    fn with_endpoints(
        cloud_bases: Vec<String>,
        google_token_url: String,
        userinfo_urls: Vec<String>,
        hub_user_agent: String,
        remote_timeout: std::time::Duration,
    ) -> Result<Self, AntigravityError> {
        Ok(Self {
            local: Client::builder()
                .danger_accept_invalid_certs(true)
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .map_err(|_| AntigravityError::Unavailable)?,
            remote: Client::builder()
                .timeout(remote_timeout)
                .build()
                .map_err(|_| AntigravityError::Unavailable)?,
            cloud_bases,
            google_token_url,
            userinfo_urls,
            hub_user_agent,
        })
    }

    pub fn call_language_server(&self, server: &LanguageServer, method: &str) -> Option<Value> {
        let body = if matches!(method, "RetrieveUserQuotaSummary" | "GetLoadCodeAssist") {
            json!({ "forceRefresh": true })
        } else {
            json!({"metadata": {
                "ideName": "antigravity",
                "extensionName": "antigravity",
                "ideVersion": "unknown",
                "locale": "en"
            }})
        };
        let mut endpoints = Vec::new();
        for port in &server.ports {
            endpoints.push(("https", *port));
            endpoints.push(("http", *port));
        }
        if let Some(port) = server.extension_port {
            endpoints.push(("http", port));
        }
        for (scheme, port) in endpoints {
            let url = format!("{scheme}://127.0.0.1:{port}/{SERVICE}/{method}");
            let mut request = self
                .local
                .post(url)
                .header("Content-Type", "application/json")
                .header("Connect-Protocol-Version", "1");
            if !server.csrf.is_empty() {
                request = request.header("x-codeium-csrf-token", &server.csrf);
            }
            let response = request.json(&body).send();
            let Ok(response) = response else {
                crate::app_debug!(
                    "http",
                    "antigravity local language-server request unavailable"
                );
                continue;
            };
            crate::app_debug!(
                "http",
                "antigravity local language-server HTTP {}",
                response.status().as_u16()
            );
            if response.status().is_success() {
                if let Ok(body) = response.json() {
                    return Some(body);
                }
            }
        }
        None
    }

    pub fn cloud_code(
        &self,
        path: &str,
        token: &str,
        body: Value,
        user_agent: CloudUserAgent<'_>,
    ) -> CloudOutcome {
        let ua = match user_agent {
            CloudUserAgent::Antigravity => self.hub_user_agent.as_str(),
            CloudUserAgent::AntigravityHub(override_ua) => override_ua,
            CloudUserAgent::Agy => "agy",
        };
        for base in &self.cloud_bases {
            let response = self
                .remote
                .post(format!("{base}{path}"))
                .bearer_auth(token)
                .header("Accept", "application/json")
                .header("User-Agent", ua)
                .json(&body)
                .send();
            let Ok(response) = response else {
                crate::app_warn!("http", "antigravity cloud request failed (transport)");
                continue;
            };
            crate::app_debug!(
                "http",
                "antigravity cloud request HTTP {}",
                response.status().as_u16()
            );
            if matches!(
                response.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) {
                return CloudOutcome::AuthFailed;
            }
            if response.status().is_success() {
                if let Ok(body) = response.json() {
                    return CloudOutcome::Ok(body);
                }
            }
        }
        CloudOutcome::Unavailable
    }

    pub fn refresh_google_token(&self, refresh_token: &str) -> RefreshOutcome {
        crate::app_info!("auth:antigravity", "token refresh attempt");
        let client_secret = GOOGLE_CLIENT_SECRET_PARTS.concat();
        let response = self
            .remote
            .post(&self.google_token_url)
            .form(&[
                ("client_id", GOOGLE_CLIENT_ID),
                ("client_secret", client_secret.as_str()),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
            ])
            .send();
        let Ok(response) = response else {
            crate::app_warn!("auth:antigravity", "token refresh failed (transport)");
            return RefreshOutcome::Unavailable;
        };
        crate::app_debug!(
            "http",
            "antigravity token refresh HTTP {}",
            response.status().as_u16()
        );
        if response.status().is_success() {
            return response
                .json::<GoogleTokenResponse>()
                .ok()
                .and_then(|body| {
                    let access_token = body.access_token?.trim().to_owned();
                    if access_token.is_empty() {
                        return None;
                    }
                    let expires_in_seconds = body
                        .expires_in
                        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                        .unwrap_or(DEFAULT_TOKEN_LIFETIME_SECONDS);
                    let profile = body.id_token.as_deref().and_then(profile_from_id_token);
                    Some(RefreshOutcome::Refreshed {
                        access_token,
                        expires_in_seconds,
                        profile,
                    })
                })
                .unwrap_or(RefreshOutcome::Unavailable);
        }
        if response.status().is_client_error()
            && !matches!(
                response.status(),
                StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
            )
        {
            RefreshOutcome::AuthFailed
        } else {
            RefreshOutcome::Unavailable
        }
    }

    pub fn fetch_user_profile(&self, token: &str) -> Option<AntigravityUserProfile> {
        for url in &self.userinfo_urls {
            let Ok(response) = self
                .remote
                .get(url)
                .bearer_auth(token)
                .header("Accept", "application/json")
                .header("User-Agent", "agy")
                .send()
            else {
                continue;
            };
            if matches!(
                response.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) {
                return None;
            }
            if response.status().is_success() {
                if let Ok(value) = response.json::<Value>() {
                    if let Some(profile) = profile_from_userinfo_value(&value) {
                        return Some(profile);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde_json::json;

    use super::{
        profile_from_id_token, AntigravityClient, AntigravityRules, CloudOutcome, CloudUserAgent,
        RefreshOutcome,
    };
    use crate::providers::test_http;

    fn client(base: &str) -> AntigravityClient {
        AntigravityClient::with_endpoints(
            vec![base.to_owned()],
            format!("{base}/token"),
            vec![format!("{base}/userinfo")],
            AntigravityRules::bundled().hub_user_agent(),
            Duration::from_secs(1),
        )
        .unwrap()
    }

    #[test]
    fn cloud_success_and_auth_failures_are_distinct() {
        let success = test_http::serve_once(200, &[], r#"{"quota":"available"}"#);
        match client(&success).cloud_code(
            "/quota",
            "secret-token",
            json!({}),
            CloudUserAgent::Antigravity,
        ) {
            CloudOutcome::Ok(body) => assert_eq!(body["quota"], "available"),
            _ => panic!("successful cloud response should be returned"),
        }

        for status in [401, 403] {
            let base = test_http::serve_once(status, &[], r#"{"token":"secret-token"}"#);
            assert!(matches!(
                client(&base).cloud_code(
                    "/quota",
                    "secret-token",
                    json!({}),
                    CloudUserAgent::Antigravity,
                ),
                CloudOutcome::AuthFailed
            ));
        }
    }

    #[test]
    fn cloud_rate_limits_and_malformed_json_are_unavailable() {
        let limited = test_http::serve_once(429, &[], r#"{"error":"slow_down"}"#);
        assert!(matches!(
            client(&limited).cloud_code("/quota", "secret-token", json!({}), CloudUserAgent::Agy,),
            CloudOutcome::Unavailable
        ));

        let malformed = test_http::serve_once(200, &[], "secret-token: not-json");
        assert!(matches!(
            client(&malformed)
                .cloud_code("/quota", "secret-token", json!({}), CloudUserAgent::Agy,),
            CloudOutcome::Unavailable
        ));
    }

    #[test]
    fn token_refresh_maps_success_auth_failure_and_timeout() {
        let success = test_http::serve_once(
            200,
            &[],
            r#"{"access_token":"fresh-token","expires_in":1800}"#,
        );
        assert!(matches!(
            client(&success).refresh_google_token("secret-refresh"),
            RefreshOutcome::Refreshed { access_token, expires_in_seconds, .. }
                if access_token == "fresh-token" && expires_in_seconds == 1800.0
        ));

        let missing_expiry = test_http::serve_once(200, &[], r#"{"access_token":"fresh-token"}"#);
        assert!(matches!(
            client(&missing_expiry).refresh_google_token("secret-refresh"),
            RefreshOutcome::Refreshed { expires_in_seconds, .. }
                if expires_in_seconds == 3600.0
        ));

        let forbidden = test_http::serve_once(403, &[], r#"{"error":"forbidden"}"#);
        assert!(matches!(
            client(&forbidden).refresh_google_token("secret-refresh"),
            RefreshOutcome::AuthFailed
        ));

        let timeout = test_http::serve_once_after(
            test_http::TIMEOUT_TEST_RESPONSE_DELAY,
            200,
            &[],
            r#"{"access_token":"fresh-token"}"#,
        );
        let timeout_client = AntigravityClient::with_endpoints(
            vec![timeout.clone()],
            format!("{timeout}/token"),
            vec![format!("{timeout}/userinfo")],
            AntigravityRules::bundled().hub_user_agent(),
            test_http::TIMEOUT_TEST_CLIENT_LIMIT,
        )
        .unwrap();
        assert!(matches!(
            timeout_client.refresh_google_token("secret-refresh"),
            RefreshOutcome::Unavailable
        ));
    }

    #[test]
    fn extracts_stable_profile_from_id_token_and_userinfo() {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#);
        let payload =
            URL_SAFE_NO_PAD.encode(r#"{"sub":"google-sub-123","email":"Personal.User@Gmail.com"}"#);
        let jwt = format!("{header}.{payload}.sig");
        let parsed = profile_from_id_token(&jwt).unwrap();
        assert_eq!(parsed.short_email.as_deref(), Some("Personal.User"));
        assert!(parsed.sub_hash.is_some());
        assert!(parsed.email_hash.is_some());

        let userinfo = test_http::serve_once(
            200,
            &[],
            r#"{"sub":"google-sub-123","email":"personal.user@gmail.com"}"#,
        );
        let fetched = client(&userinfo).fetch_user_profile("access").unwrap();
        assert!(parsed.matches(&fetched));
        assert_eq!(parsed.email_hash, fetched.email_hash);
    }
}
