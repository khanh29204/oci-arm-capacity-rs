//! Reads and validates configuration from environment variables (.env).
use crate::util::{env, env_u64, fatal};
use serde_json::{json, Value};

pub struct Cfg {
    /// Tên tài khoản hiển thị trong tin Telegram và log (rỗng thì không hiện)
    pub account: String,
    pub region: String,
    pub tenancy: String,
    pub user: String,
    pub fingerprint: String,
    pub key_src: String,
    pub subnet: String,
    pub ssh_key: String,
    pub shape: String,
    pub ocpus: u64,
    pub memory: u64,
    pub max_instances: usize,
    pub ads: Vec<String>,
    pub source_details: Value,
    pub cache_ads: bool,
    // Thời gian chờ (giây)
    pub rl_base: u64,
    pub rl_max: u64,
    pub retry_interval: u64,
    pub ad_interval: u64,
    pub error_interval: u64,
    pub full_interval: u64,
    pub tg_token: String,
    pub tg_chat: String,
}

/// Same rules as the PHP OciConfig::getSourceDetails.
fn source_details(image: &str, boot_size: &str, boot_id: &str, ads: &[String]) -> Result<Value, &'static str> {
    if image.is_empty() && boot_id.is_empty() {
        return Err("thiếu OCI_IMAGE_ID");
    }
    match (boot_size.is_empty(), boot_id.is_empty()) {
        (false, false) => Err("OCI_BOOT_VOLUME_ID và OCI_BOOT_VOLUME_SIZE_IN_GBS không được dùng cùng lúc"),
        (false, true) => {
            let size: u64 = boot_size.parse().map_err(|_| "OCI_BOOT_VOLUME_SIZE_IN_GBS phải là số")?;
            Ok(json!({ "sourceType": "image", "imageId": image, "bootVolumeSizeInGBs": size }))
        }
        (true, false) if ads.len() != 1 => Err("Dùng OCI_BOOT_VOLUME_ID thì phải đặt đúng 1 OCI_AVAILABILITY_DOMAIN"),
        (true, false) => Ok(json!({ "sourceType": "bootVolume", "bootVolumeId": boot_id })),
        (true, true) => Ok(json!({ "sourceType": "image", "imageId": image })),
    }
}

/// ACCOUNT_NAME, or else the env file's suffix (`.env.acc1` -> `acc1`) when one was passed as argument.
fn account_name(explicit: &str, env_file: Option<&str>) -> String {
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    let file = env_file.and_then(|f| std::path::Path::new(f).file_name()?.to_str()).unwrap_or_default();
    file.strip_prefix(".env.").unwrap_or_default().to_string()
}

fn parse_ads(s: &str) -> Vec<String> {
    s.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

pub fn load(env_file: Option<&str>) -> Cfg {
    for k in ["OCI_REGION", "OCI_USER_ID", "OCI_TENANCY_ID", "OCI_KEY_FINGERPRINT", "OCI_PRIVATE_KEY_FILENAME", "OCI_SUBNET_ID"] {
        if env(k).is_empty() {
            fatal(format!("thiếu {k}"));
        }
    }
    let ads = parse_ads(&env("OCI_AVAILABILITY_DOMAIN"));
    let source_details = source_details(&env("OCI_IMAGE_ID"), &env("OCI_BOOT_VOLUME_SIZE_IN_GBS"), &env("OCI_BOOT_VOLUME_ID"), &ads)
        .unwrap_or_else(|e| fatal(e));
    Cfg {
        account: account_name(&env("ACCOUNT_NAME"), env_file),
        region: env("OCI_REGION"),
        tenancy: env("OCI_TENANCY_ID"),
        user: env("OCI_USER_ID"),
        fingerprint: env("OCI_KEY_FINGERPRINT"),
        key_src: env("OCI_PRIVATE_KEY_FILENAME"),
        subnet: env("OCI_SUBNET_ID"),
        ssh_key: env("OCI_SSH_PUBLIC_KEY"),
        shape: match env("OCI_SHAPE") {
            s if s.is_empty() => "VM.Standard.A1.Flex".into(),
            s => s,
        },
        ocpus: env_u64("OCI_OCPUS", 4),
        memory: env_u64("OCI_MEMORY_IN_GBS", 24),
        max_instances: env_u64("OCI_MAX_INSTANCES", 1) as usize,
        ads,
        source_details,
        cache_ads: !matches!(env("CACHE_AVAILABILITY_DOMAINS").as_str(), "" | "0" | "false"),
        rl_base: env_u64("TOO_MANY_REQUESTS_TIME_WAIT", 60).max(1),
        rl_max: env_u64("TOO_MANY_REQUESTS_MAX_WAIT", 3600),
        retry_interval: env_u64("RETRY_INTERVAL", 60),
        ad_interval: env_u64("AD_INTERVAL", 16),
        error_interval: env_u64("ERROR_INTERVAL", 60),
        full_interval: env_u64("FULL_CHECK_INTERVAL", 3600),
        tg_token: env("TELEGRAM_BOT_API_KEY"),
        tg_chat: env("TELEGRAM_USER_ID"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_details_rules() {
        let one = vec!["AD-1".to_string()];
        assert_eq!(source_details("img", "", "", &[]).unwrap(), json!({ "sourceType": "image", "imageId": "img" }));
        assert_eq!(source_details("img", "50", "", &[]).unwrap()["bootVolumeSizeInGBs"], 50);
        assert_eq!(source_details("img", "", "bv", &one).unwrap(), json!({ "sourceType": "bootVolume", "bootVolumeId": "bv" }));
        assert!(source_details("img", "50", "bv", &one).is_err());
        assert!(source_details("img", "abc", "", &[]).is_err());
        assert!(source_details("img", "", "bv", &[]).is_err());
        assert!(source_details("", "", "", &[]).is_err());
        assert!(source_details("", "50", "", &[]).is_err());
    }

    #[test]
    fn account_name_fallback() {
        assert_eq!(account_name("Acc A", Some(".env.acc1")), "Acc A");
        assert_eq!(account_name("", Some("/cfg/.env.acc1")), "acc1");
        assert_eq!(account_name("", Some(".env")), "");
        assert_eq!(account_name("", None), "");
    }

    #[test]
    fn ads_comma_list() {
        assert_eq!(parse_ads(" a:AD-1, ,a:AD-2 "), vec!["a:AD-1", "a:AD-2"]);
        assert!(parse_ads("").is_empty());
    }
}
