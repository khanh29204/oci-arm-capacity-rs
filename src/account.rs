//! Account name shown in the Telegram message and logs.
use crate::config::Cfg;
use crate::oci::Oci;
use reqwest::Method;

/// ACCOUNT_NAME wins. Otherwise ask OCI once at startup: tenancy name (the "Cloud account name"
/// in the Console), then the API user's name. If both calls fail, use the env file suffix.
pub async fn resolve(oci: &Oci, cfg: &Cfg) -> String {
    if !cfg.account.is_empty() {
        return cfg.account.clone();
    }
    for path in [format!("/tenancies/{}", cfg.tenancy), format!("/users/{}", cfg.user)] {
        match oci.call(Method::GET, "identity", &path, &[], None).await {
            Ok(v) => {
                if let Some(name) = v["name"].as_str().filter(|n| !n.is_empty()) {
                    return name.to_string();
                }
            }
            Err(e) => warn!("Could not read account name", path = path, error = e),
        }
    }
    cfg.account_fallback.clone()
}
