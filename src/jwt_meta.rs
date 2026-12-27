//! JWT metadata extraction and `auth.json` validation.
//!
//! Produces byte-for-byte identical `identity_key` and `token_fingerprint` hashes
//! to the Python `codex_switcher/jwt_meta.py` implementation.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub struct AuthIdentity {
    pub identity_key: String,
    pub auth_mode: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub account_id: Option<String>,
    pub user_id: Option<String>,
    pub plan_type: Option<String>,
    pub access_token_exp: Option<i64>,
    pub last_refresh: Option<String>,
    pub token_fingerprint: String,
}

pub fn decode_jwt_payload(token: Option<&str>) -> serde_json::Map<String, Value> {
    let Some(tok) = token else {
        return Default::default();
    };
    let mut parts = tok.split('.');
    let _header = parts.next();
    let Some(segment) = parts.next() else {
        return Default::default();
    };
    let clean = segment.trim_end_matches('=');
    let Ok(raw) = URL_SAFE_NO_PAD.decode(clean.as_bytes()) else {
        return Default::default();
    };
    match serde_json::from_slice::<Value>(&raw) {
        Ok(Value::Object(map)) => map,
        _ => Default::default(),
    }
}

pub fn validate_auth_value(data: &Value) -> Result<Value, String> {
    let obj = data
        .as_object()
        .ok_or_else(|| "auth.json 必须是 JSON 对象".to_string())?;

    let tokens = obj.get("tokens").and_then(Value::as_object);
    let has_tokens = tokens
        .map(|t| {
            non_empty_str(t.get("access_token")).is_some()
                || non_empty_str(t.get("refresh_token")).is_some()
                || non_empty_str(t.get("id_token")).is_some()
        })
        .unwrap_or(false);

    let has_api_key = non_empty_str(obj.get("OPENAI_API_KEY")).is_some();

    if !has_tokens && !has_api_key {
        return Err("auth.json 缺少有效的 tokens 或 OPENAI_API_KEY".to_string());
    }

    if obj.get("auth_mode").is_none() || obj.get("auth_mode") == Some(&Value::Null) {
        let mut cloned = obj.clone();
        cloned.insert(
            "auth_mode".to_string(),
            Value::String(if has_tokens { "chatgpt" } else { "apikey" }.to_string()),
        );
        return Ok(Value::Object(cloned));
    }
    Ok(data.clone())
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn extract_auth_identity(auth_data: &Value) -> Result<AuthIdentity, String> {
    let validated = validate_auth_value(auth_data)?;
    let obj = validated
        .as_object()
        .ok_or_else(|| "auth.json 必须是 JSON 对象".to_string())?;

    let auth_mode = non_empty_str(obj.get("auth_mode")).unwrap_or_else(|| "chatgpt".to_string());
    let tokens = obj.get("tokens").and_then(Value::as_object);

    let id_token = tokens.and_then(|t| t.get("id_token")).and_then(Value::as_str);
    let access_token = tokens
        .and_then(|t| t.get("access_token"))
        .and_then(Value::as_str);
    let refresh_token = tokens
        .and_then(|t| t.get("refresh_token"))
        .and_then(Value::as_str);

    let id_claims = decode_jwt_payload(id_token);
    let access_claims = decode_jwt_payload(access_token);

    let id_auth = id_claims
        .get("https://api.openai.com/auth")
        .and_then(Value::as_object);
    let access_auth = access_claims
        .get("https://api.openai.com/auth")
        .and_then(Value::as_object);
    let access_profile = access_claims
        .get("https://api.openai.com/profile")
        .and_then(Value::as_object);

    let email = non_empty_str(id_claims.get("email"))
        .or_else(|| access_profile.and_then(|m| non_empty_str(m.get("email"))))
        .or_else(|| non_empty_str(access_claims.get("email")));

    let name = non_empty_str(id_claims.get("name"))
        .or_else(|| access_profile.and_then(|m| non_empty_str(m.get("name"))));

    let account_id = tokens
        .and_then(|t| non_empty_str(t.get("account_id")))
        .or_else(|| id_auth.and_then(|m| non_empty_str(m.get("chatgpt_account_id"))))
        .or_else(|| access_auth.and_then(|m| non_empty_str(m.get("chatgpt_account_id"))));

    let user_id = id_auth
        .and_then(|m| non_empty_str(m.get("chatgpt_user_id")))
        .or_else(|| access_auth.and_then(|m| non_empty_str(m.get("chatgpt_user_id"))))
        .or_else(|| id_auth.and_then(|m| non_empty_str(m.get("user_id"))))
        .or_else(|| access_auth.and_then(|m| non_empty_str(m.get("user_id"))))
        .or_else(|| non_empty_str(id_claims.get("sub")))
        .or_else(|| non_empty_str(access_claims.get("sub")));

    let plan_type = id_auth
        .and_then(|m| non_empty_str(m.get("chatgpt_plan_type")))
        .or_else(|| access_auth.and_then(|m| non_empty_str(m.get("chatgpt_plan_type"))))
        .or_else(|| {
            if auth_mode == "apikey" {
                Some("apikey".to_string())
            } else {
                None
            }
        })
        .map(|s| s.to_lowercase());

    let access_token_exp = access_claims
        .get("exp")
        .or_else(|| id_claims.get("exp"))
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)));

    let last_refresh = obj
        .get("last_refresh")
        .and_then(Value::as_str)
        .map(str::to_string);

    let identity_source = if let Some(ref acct) = account_id {
        let suffix = user_id
            .as_deref()
            .or(email.as_deref())
            .unwrap_or("");
        format!("{auth_mode}:acct:{acct}:{suffix}")
    } else if let Some(ref uid) = user_id {
        format!("{auth_mode}:user:{uid}")
    } else if let Some(ref em) = email {
        format!("{auth_mode}:email:{}", em.to_lowercase())
    } else {
        let api_key = obj
            .get("OPENAI_API_KEY")
            .and_then(Value::as_str)
            .unwrap_or("");
        let fallback_tok = refresh_token.or(access_token).unwrap_or("");
        let material = if !api_key.is_empty() {
            api_key
        } else {
            fallback_tok
        };
        let digest = &sha256_hex(material)[..24];
        format!("{auth_mode}:hash:{digest}")
    };

    let identity_key = sha256_hex(&identity_source)[..16].to_string();

    let fp_material = [
        access_token.unwrap_or(""),
        refresh_token.unwrap_or(""),
        id_token.unwrap_or(""),
        obj.get("OPENAI_API_KEY")
            .and_then(Value::as_str)
            .unwrap_or(""),
        last_refresh.as_deref().unwrap_or(""),
    ]
    .join("|");
    let token_fingerprint = sha256_hex(&fp_material)[..20].to_string();

    Ok(AuthIdentity {
        identity_key,
        auth_mode,
        email,
        name,
        account_id,
        user_id,
        plan_type,
        access_token_exp,
        last_refresh,
        token_fingerprint,
    })
}

pub fn mask_email(email: Option<&str>) -> String {
    let Some(em) = email.map(str::trim).filter(|s| !s.is_empty()) else {
        return "未知邮箱".to_string();
    };
    if let Some((local, domain)) = em.split_once('@') {
        let chars: Vec<char> = local.chars().collect();
        let masked_local = if chars.len() <= 2 {
            format!("{}*", chars.first().copied().unwrap_or('*'))
        } else {
            format!("{}***{}", chars[0], chars[chars.len() - 1])
        };
        format!("{masked_local}@{domain}")
    } else {
        let prefix: String = em.chars().take(2).collect();
        format!("{prefix}***")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mask_email_matches_python() {
        assert_eq!(mask_email(Some("alice@example.com")), "a***e@example.com");
        assert_eq!(mask_email(Some("ab@example.org")), "a*@example.org");
        assert_eq!(mask_email(None), "未知邮箱");
    }

    #[test]
    fn identity_key_stable_for_account_id() {
        let payload = json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": "a.e30.c",
                "refresh_token": "rt_123",
                "account_id": "acct_001"
            }
        });
        let id = extract_auth_identity(&payload).unwrap();
        assert_eq!(id.identity_key.len(), 16);
        assert_eq!(id.token_fingerprint.len(), 20);
        // Expected Python sha256("chatgpt:acct:acct_001:")[:16]
        assert_eq!(id.identity_key, sha256_hex("chatgpt:acct:acct_001:")[..16]);
    }
}
