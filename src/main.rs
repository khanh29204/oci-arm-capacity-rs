macro_rules! log {
    ($($t:tt)*) => { println!("[{}] {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), format!($($t)*)) };
}

mod account;
mod config;
mod launcher;
mod oci;
mod state;
mod telegram;
mod util;

use launcher::Outcome;
use oci::{ApiError, Oci};
use state::Store;
use std::time::Duration;
use util::{backoff, fatal, human, jitter, now, sleep};

async fn read_private_key(http: &reqwest::Client, src: &str) -> String {
    if src.starts_with("http://") || src.starts_with("https://") {
        match http.get(src).send().await.and_then(|r| r.error_for_status()) {
            Ok(r) => r.text().await.unwrap_or_else(|e| fatal(e)),
            Err(e) => fatal(format!("không tải được private key: {e}")),
        }
    } else {
        std::fs::read_to_string(src).unwrap_or_else(|e| fatal(format!("không đọc được private key {src}: {e}")))
    }
}

#[tokio::main]
async fn main() {
    // Optional env file argument (multi-account), same as `php index.php .env.acc1`.
    let env_file = std::env::args().nth(1);
    match &env_file {
        Some(f) => {
            dotenvy::from_filename(f).unwrap_or_else(|e| fatal(format!("không đọc được {f}: {e}")));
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

    let mut cfg = config::load(env_file.as_deref());
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap();
    let pem = read_private_key(&http, &cfg.key_src).await;
    let oci = Oci::new(http.clone(), &cfg.tenancy, &cfg.user, &cfg.fingerprint, &pem, &cfg.region).unwrap_or_else(|e| fatal(e));
    cfg.account = account::resolve(&oci, &cfg).await;
    let mut st = Store::load();
    if !cfg.account.is_empty() {
        log!("👤 Tài khoản: {}", cfg.account);
    }
    log!("▶️ Bắt đầu: {} · {} OCPU · {} GB · tối đa {} máy · region {}", cfg.shape, cfg.ocpus, cfg.memory, cfg.max_instances, cfg.region);

    loop {
        let wait = st.s.rate_limit_until.saturating_sub(now());
        if wait > 0 {
            log!("⏳ Đang trong thời gian chờ rate limit, còn {wait}s (~{})", human(wait));
            sleep(wait).await;
        }

        let result = launcher::attempt(&http, &oci, &cfg, &mut st).await;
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
