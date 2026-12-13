//! Minimal OCI REST client: HTTP Signature (rsa-sha256) signing + error classification.
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use reqwest::{Method, Url};
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{Duration, SystemTime};

#[derive(Debug)]
pub enum ApiError {
    /// HTTP 429 / TooManyRequests. `retry_after` comes from the Retry-After header if Oracle sent one.
    RateLimited { retry_after: Option<Duration>, message: String },
    Http { status: u16, code: String, message: String },
    Network(String),
}

impl ApiError {
    pub fn is_out_of_capacity(&self) -> bool {
        match self {
            ApiError::Http { status: 500, message, .. } => {
                let m = message.to_lowercase();
                m.contains("out of") && m.contains("capacity")
            }
            _ => false,
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ApiError::RateLimited { message, .. } => write!(f, "429 TooManyRequests: {message}"),
            ApiError::Http { status, code, message } => write!(f, "HTTP {status} {code}: {message}"),
            ApiError::Network(e) => write!(f, "Lỗi mạng: {e}"),
        }
    }
}

pub struct Oci {
    http: reqwest::Client,
    key: SigningKey<Sha256>,
    key_id: String,
    pub region: String,
}

impl Oci {
    pub fn new(http: reqwest::Client, tenancy: &str, user: &str, fingerprint: &str, pem: &str, region: &str) -> Result<Self, String> {
        // Oracle's downloaded .pem has an extra "OCI_API_KEY" line after END; keep only the PEM block.
        let start = pem.find("-----BEGIN").ok_or("Private key không đúng định dạng PEM")?;
        let end_at = start + pem[start..].find("-----END").ok_or("Private key thiếu dòng -----END")? + 8;
        let end = end_at + pem[end_at..].find("-----").ok_or("Private key thiếu dòng -----END")? + 5;
        let block = &pem[start..end];
        let key = RsaPrivateKey::from_pkcs8_pem(block)
            .or_else(|_| RsaPrivateKey::from_pkcs1_pem(block))
            .map_err(|e| format!("Không đọc được private key (cần RSA PEM, không mã hoá): {e}"))?;
        Ok(Self {
            http,
            key: SigningKey::<Sha256>::new(key),
            key_id: format!("{tenancy}/{user}/{fingerprint}"),
            region: region.to_string(),
        })
    }

    pub async fn call(&self, method: Method, api: &str, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value, ApiError> {
        let mut url = Url::parse(&format!("https://{api}.{}.oraclecloud.com/20160918{path}", self.region))
            .map_err(|e| ApiError::Network(e.to_string()))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let target = match url.query() {
            Some(q) => format!("{} {}?{}", method.as_str().to_lowercase(), url.path(), q),
            None => format!("{} {}", method.as_str().to_lowercase(), url.path()),
        };
        let date = httpdate::fmt_http_date(SystemTime::now());
        let mut signed = vec![
            ("date", date.clone()),
            ("(request-target)", target),
            ("host", url.host_str().unwrap_or_default().to_string()),
        ];
        let mut req = self.http.request(method, url.clone()).header("date", &date);
        if let Some(b) = body {
            let bytes = serde_json::to_vec(b).expect("json");
            let sha = B64.encode(Sha256::digest(&bytes));
            signed.push(("content-length", bytes.len().to_string()));
            signed.push(("content-type", "application/json".into()));
            signed.push(("x-content-sha256", sha.clone()));
            req = req.header("content-type", "application/json").header("x-content-sha256", sha).body(bytes);
        }
        let signing_string = signed.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n");
        let names = signed.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(" ");
        let sig = B64.encode(self.key.sign(signing_string.as_bytes()).to_bytes());
        req = req.header(
            "authorization",
            format!(r#"Signature version="1",keyId="{}",algorithm="rsa-sha256",headers="{names}",signature="{sig}""#, self.key_id),
        );

        let resp = req.send().await.map_err(|e| ApiError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let text = resp.text().await.map_err(|e| ApiError::Network(e.to_string()))?;
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(json);
        }
        let code = json["code"].as_str().unwrap_or_default().to_string();
        let message = json["message"].as_str().map(str::to_string).unwrap_or(text);
        if status == 429 || code == "TooManyRequests" {
            return Err(ApiError::RateLimited { retry_after, message });
        }
        Err(ApiError::Http { status, code, message })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_capacity_only_on_500() {
        assert!(ApiError::Http { status: 500, code: "InternalError".into(), message: "Out of host capacity.".into() }.is_out_of_capacity());
        assert!(!ApiError::Http { status: 400, code: "x".into(), message: "Out of host capacity.".into() }.is_out_of_capacity());
    }
}
