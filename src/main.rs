mod oci;

use oci::{ApiError, Oci};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

macro_rules! log {
    ($($t:tt)*) => { println!("[{}] {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), format!($($t)*)) };
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default().trim().to_string()
}

fn env_u64(k: &str, default: u64) -> u64 {
    env(k).parse().unwrap_or(default)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn fatal(msg: impl std::fmt::Display) -> ! {
    log!("❌ Lỗi cấu hình: {msg}");
    std::process::exit(1);
}

struct Cfg {
    tenancy: String,
    user: String,
    subnet: String,
    ssh_key: String,
    shape: String,
    ocpus: u64,
    memory: u64,
    max_instances: usize,
    ads: Vec<String>,
    source_details: Value,
    cache_ads: bool,
    // Thời gian chờ (giây)
    rl_base: u64,
    rl_max: u64,
    retry_interval: u64,
    ad_interval: u64,
    error_interval: u64,
    full_interval: u64,
    tg_token: String,
    tg_chat: String,
}

/// Persisted to $DATA_DIR/state.json so a container restart keeps the AD cache and rate-limit cooldown.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct State {
    ad_cache: HashMap<String, Vec<String>>,
    rate_limit_until: u64,
    rate_limit_streak: u32,
    attempts: u64,
    since: u64,
}

struct Store {
    path: PathBuf,
    s: State,
}

impl Store {
    fn load() -> Self {
        let dir = PathBuf::from(match env("DATA_DIR") { d if d.is_empty() => ".".into(), d => d });
        let path = dir.join("state.json");
        let mut s: State = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if s.since == 0 {
            s.since = now();
        }
        Self { path, s }
    }
    fn save(&self) {
        let tmp = self.path.with_extension("json.tmp");
        let res = std::fs::write(&tmp, serde_json::to_vec_pretty(&self.s).unwrap()).and_then(|_| std::fs::rename(&tmp, &self.path));
        if let Err(e) = res {
            log!("⚠️ Không ghi được {}: {e}", self.path.display());
        }
    }
}

/// Exponential backoff for 429: base * 2^streak, capped at max, never shorter than Retry-After.
fn backoff(base: u64, max: u64, streak: u32, retry_after: Option<u64>) -> u64 {
    base.saturating_mul(1u64 << streak.min(20)).min(max).max(retry_after.unwrap_or(0))
}

/// Up to +10% random-ish jitter so many containers don't hit OCI in lockstep.
fn jitter(secs: u64) -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().subsec_nanos() as u64;
    secs + nanos % (secs / 10 + 1)
}

async fn sleep(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

fn human(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m} phút"),
        (0, _) => format!("{h} giờ {m} phút"),
        _ => format!("{d} ngày {h} giờ {m} phút"),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

async fn telegram(http: &reqwest::Client, cfg: &Cfg, text: &str) {
    if cfg.tg_token.is_empty() || cfg.tg_chat.is_empty() {
        return;
    }
    let url = format!("https://api.telegram.org/bot{}/sendMessage", cfg.tg_token);
    let body = json!({ "chat_id": cfg.tg_chat, "text": text, "parse_mode": "HTML", "disable_web_page_preview": true });
    for _ in 0..3 {
        match http.post(&url).json(&body).send().await {
            Ok(r) if r.status().is_success() => return log!("📨 Đã gửi thông báo Telegram"),
            Ok(r) => log!("⚠️ Telegram trả lỗi {}: {}", r.status(), r.text().await.unwrap_or_default()),
            Err(e) => log!("⚠️ Gửi Telegram thất bại: {e}"),
        }
        sleep(5).await;
    }
}

enum Outcome {
    Full(String),
    NoCapacity,
    Created,
}

async fn availability_domains(oci: &Oci, cfg: &Cfg, st: &mut Store) -> Result<Vec<String>, ApiError> {
    if !cfg.ads.is_empty() {
        return Ok(cfg.ads.clone());
    }
    let key = format!("{:x}", Sha256::digest(format!("{}|{}|{}", oci.region, cfg.tenancy, cfg.user)));
    if cfg.cache_ads {
        if let Some(ads) = st.s.ad_cache.get(&key) {
            return Ok(ads.clone());
        }
    }
    let list = oci.call(Method::GET, "identity", "/availabilityDomains/", &[("compartmentId", &cfg.tenancy)], None).await?;
    let ads: Vec<String> = list.as_array().into_iter().flatten().filter_map(|a| a["name"].as_str().map(String::from)).collect();
    if cfg.cache_ads && !ads.is_empty() {
        st.s.ad_cache.insert(key, ads.clone());
        st.save();
    }
    Ok(ads)
}

async fn attempt(http: &reqwest::Client, oci: &Oci, cfg: &Cfg, st: &mut Store) -> Result<Outcome, ApiError> {
    let list = oci.call(Method::GET, "iaas", "/instances/", &[("compartmentId", &cfg.tenancy)], None).await?;
    let active: Vec<&Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["shape"] == cfg.shape.as_str() && i["lifecycleState"] != "TERMINATED")
        .collect();
    if active.len() >= cfg.max_instances {
        let names = active.iter().map(|i| format!("{} ({})", i["displayName"].as_str().unwrap_or("?"), i["lifecycleState"].as_str().unwrap_or("?")));
        return Ok(Outcome::Full(names.collect::<Vec<_>>().join(", ")));
    }

    for (idx, ad) in availability_domains(oci, cfg, st).await?.iter().enumerate() {
        if idx > 0 {
            sleep(jitter(cfg.ad_interval)).await;
        }
        let name = format!("instance-{}", chrono::Local::now().format("%Y%m%d-%H%M"));
        let body = json!({
            "metadata": { "ssh_authorized_keys": cfg.ssh_key },
            "shape": cfg.shape,
            "compartmentId": cfg.tenancy,
            "displayName": name,
            "availabilityDomain": ad,
            "sourceDetails": cfg.source_details,
            "createVnicDetails": { "assignPublicIp": false, "subnetId": cfg.subnet, "assignPrivateDnsRecord": true },
            "agentConfig": {
                "pluginsConfig": [{ "name": "Compute Instance Monitoring", "desiredState": "ENABLED" }],
                "isMonitoringDisabled": false,
                "isManagementDisabled": false
            },
            "instanceOptions": { "areLegacyImdsEndpointsDisabled": false },
            "availabilityConfig": { "recoveryAction": "RESTORE_INSTANCE" },
            "shapeConfig": { "ocpus": cfg.ocpus, "memoryInGBs": cfg.memory }
        });
        st.s.attempts += 1;
        log!("🚀 Lần thử #{}: tạo {} ({} OCPU/{} GB) tại {ad}", st.s.attempts, cfg.shape, cfg.ocpus, cfg.memory);
        match oci.call(Method::POST, "iaas", "/instances/", &[], Some(&body)).await {
            Ok(inst) => {
                let ocid = inst["id"].as_str().unwrap_or_default();
                log!("✅ Tạo thành công: {}", serde_json::to_string_pretty(&inst).unwrap_or_default());
                let msg = format!(
                    "✅ <b>Tạo máy Oracle Cloud thành công!</b>\n\n\
                     🖥 <b>Tên:</b> {}\n\
                     📦 <b>Cấu hình:</b> {} · {} OCPU · {} GB RAM\n\
                     🌍 <b>Region:</b> {}\n\
                     📍 <b>AD:</b> {}\n\
                     ⚙️ <b>Trạng thái:</b> {}\n\
                     📊 <b>Số máy:</b> {}/{}\n\
                     🔁 <b>Số lần thử:</b> {} trong {}\n\
                     🆔 <code>{}</code>\n\n\
                     🔗 <a href=\"https://cloud.oracle.com/compute/instances/{}?region={}\">Mở trên Oracle Console</a>\n\
                     ℹ️ Máy chưa có IP public: vào Attached VNICs → IPv4 Addresses để gán.",
                    esc(inst["displayName"].as_str().unwrap_or(&name)),
                    esc(&cfg.shape),
                    cfg.ocpus,
                    cfg.memory,
                    esc(&oci.region),
                    esc(ad),
                    esc(inst["lifecycleState"].as_str().unwrap_or("?")),
                    active.len() + 1,
                    cfg.max_instances,
                    st.s.attempts,
                    human(now().saturating_sub(st.s.since)),
                    esc(ocid),
                    ocid,
                    oci.region,
                );
                st.s.attempts = 0;
                st.s.since = now();
                st.save();
                telegram(http, cfg, &msg).await;
                return Ok(Outcome::Created);
            }
            Err(e) if e.is_out_of_capacity() => log!("😴 {ad}: hết capacity"),
            Err(e) => return Err(e),
        }
    }
    Ok(Outcome::NoCapacity)
}

fn load_config() -> Cfg {
    let ads: Vec<String> = env("OCI_AVAILABILITY_DOMAIN").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let image = env("OCI_IMAGE_ID");
    let boot_size = env("OCI_BOOT_VOLUME_SIZE_IN_GBS");
    let boot_id = env("OCI_BOOT_VOLUME_ID");
    let source_details = match (boot_size.is_empty(), boot_id.is_empty()) {
        (false, false) => fatal("OCI_BOOT_VOLUME_ID và OCI_BOOT_VOLUME_SIZE_IN_GBS không được dùng cùng lúc"),
        (false, true) => {
            let size: u64 = boot_size.parse().unwrap_or_else(|_| fatal("OCI_BOOT_VOLUME_SIZE_IN_GBS phải là số"));
            json!({ "sourceType": "image", "imageId": image, "bootVolumeSizeInGBs": size })
        }
        (true, false) => {
            if ads.len() != 1 {
                fatal("Dùng OCI_BOOT_VOLUME_ID thì phải đặt đúng 1 OCI_AVAILABILITY_DOMAIN");
            }
            json!({ "sourceType": "bootVolume", "bootVolumeId": boot_id })
        }
        (true, true) => json!({ "sourceType": "image", "imageId": image }),
    };
    for k in ["OCI_REGION", "OCI_USER_ID", "OCI_TENANCY_ID", "OCI_KEY_FINGERPRINT", "OCI_PRIVATE_KEY_FILENAME", "OCI_SUBNET_ID"] {
        if env(k).is_empty() {
            fatal(format!("thiếu {k}"));
        }
    }
    if image.is_empty() && boot_id.is_empty() {
        fatal("thiếu OCI_IMAGE_ID");
    }
    Cfg {
        tenancy: env("OCI_TENANCY_ID"),
        user: env("OCI_USER_ID"),
        subnet: env("OCI_SUBNET_ID"),
        ssh_key: env("OCI_SSH_PUBLIC_KEY"),
        shape: match env("OCI_SHAPE") { s if s.is_empty() => "VM.Standard.A1.Flex".into(), s => s },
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

#[tokio::main]
async fn main() {
    // Optional env file argument (multi-account), same as `php index.php .env.acc1`.
    match std::env::args().nth(1) {
        Some(f) => {
            dotenvy::from_filename(&f).unwrap_or_else(|e| fatal(format!("không đọc được {f}: {e}")));
        }
        None => {
            dotenvy::dotenv().ok();
        }
    }

    // `docker stop` sends SIGTERM to PID 1; exit right away instead of waiting 10s to be killed.
    tokio::spawn(async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
        log!("👋 Nhận tín hiệu dừng, thoát.");
        std::process::exit(0);
    });

    let cfg = load_config();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap();
    let key_src = env("OCI_PRIVATE_KEY_FILENAME");
    let pem = if key_src.starts_with("http://") || key_src.starts_with("https://") {
        let r = http.get(&key_src).send().await.and_then(|r| r.error_for_status());
        match r {
            Ok(r) => r.text().await.unwrap_or_else(|e| fatal(e)),
            Err(e) => fatal(format!("không tải được private key: {e}")),
        }
    } else {
        std::fs::read_to_string(&key_src).unwrap_or_else(|e| fatal(format!("không đọc được private key {key_src}: {e}")))
    };
    let oci = Oci::new(http.clone(), &cfg.tenancy, &cfg.user, &env("OCI_KEY_FINGERPRINT"), &pem, &env("OCI_REGION"))
        .unwrap_or_else(|e| fatal(e));
    let mut st = Store::load();
    log!("▶️ Bắt đầu: {} · {} OCPU · {} GB · tối đa {} máy · region {}", cfg.shape, cfg.ocpus, cfg.memory, cfg.max_instances, oci.region);

    loop {
        let wait = st.s.rate_limit_until.saturating_sub(now());
        if wait > 0 {
            log!("⏳ Đang trong thời gian chờ rate limit, còn {wait}s (~{})", human(wait));
            sleep(wait).await;
        }

        let result = attempt(&http, &oci, &cfg, &mut st).await;
        if !matches!(result, Err(ApiError::RateLimited { .. })) && st.s.rate_limit_streak > 0 {
            st.s.rate_limit_streak = 0;
            st.save();
        }
        match result {
            Ok(Outcome::Created) => sleep(5).await,
            Ok(Outcome::Full(names)) => {
                log!("🎉 Đã đủ {} máy {}: {names}. Kiểm tra lại sau {}", cfg.max_instances, cfg.shape, human(cfg.full_interval));
                sleep(cfg.full_interval).await;
            }
            Ok(Outcome::NoCapacity) => {
                let w = jitter(cfg.retry_interval);
                log!("🔄 Tất cả AD đều hết capacity, thử lại sau {w}s");
                st.save();
                sleep(w).await;
            }
            Err(ApiError::RateLimited { retry_after, message }) => {
                let w = jitter(backoff(cfg.rl_base, cfg.rl_max, st.s.rate_limit_streak, retry_after.map(|d| d.as_secs())));
                st.s.rate_limit_streak += 1;
                st.s.rate_limit_until = now() + w;
                st.save();
                log!("🚦 Bị rate limit lần {} liên tiếp ({message}). Tự chờ {w}s rồi thử lại", st.s.rate_limit_streak);
            }
            Err(e) => {
                log!("⚠️ {e}. Thử lại sau {}s", cfg.error_interval);
                st.save();
                sleep(cfg.error_interval).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_caps_and_respects_retry_after() {
        assert_eq!(backoff(60, 3600, 0, None), 60);
        assert_eq!(backoff(60, 3600, 3, None), 480);
        assert_eq!(backoff(60, 3600, 10, None), 3600);
        assert_eq!(backoff(60, 3600, 0, Some(300)), 300);
        assert!(ApiError::Http { status: 500, code: "InternalError".into(), message: "Out of host capacity.".into() }.is_out_of_capacity());
        assert!(!ApiError::Http { status: 400, code: "x".into(), message: "Out of host capacity.".into() }.is_out_of_capacity());
    }
}
