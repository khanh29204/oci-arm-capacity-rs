/// `info!("Message", key = value, ...)`; see logging.rs for the line format.
macro_rules! log_at {
    ($lvl:expr, $msg:expr $(, $k:ident = $v:expr)* $(,)?) => {{
        #[allow(unused_mut)]
        let mut line = format!("{} {:<5} {}", chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z"), $lvl, $msg);
        $(
            line.push(' ');
            line.push_str(stringify!($k));
            line.push('=');
            line.push_str(&crate::logging::value(&$v));
        )*
        crate::logging::emit($lvl, &line);
    }};
}
macro_rules! info { ($($t:tt)*) => { log_at!("INFO", $($t)*) }; }
macro_rules! warn { ($($t:tt)*) => { log_at!("WARN", $($t)*) }; }
macro_rules! error { ($($t:tt)*) => { log_at!("ERROR", $($t)*) }; }

mod account;
mod config;
mod launcher;
mod logging;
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
        info!("Received stop signal, exiting");
        std::process::exit(0);
    });

    let mut cfg = config::load(env_file.as_deref());
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap();
    let pem = read_private_key(&http, &cfg.key_src).await;
    let oci = Oci::new(http.clone(), &cfg.tenancy, &cfg.user, &cfg.fingerprint, &pem, &cfg.region).unwrap_or_else(|e| fatal(e));
    cfg.account = account::resolve(&oci, &cfg).await;
    let mut st = Store::load();
    info!(
        "Started",
        account = cfg.account,
        region = cfg.region,
        shape = cfg.shape,
        ocpus = cfg.ocpus,
        memory_gb = cfg.memory,
        max_instances = cfg.max_instances,
    );

    loop {
        let wait = st.s.rate_limit_until.saturating_sub(now());
        if wait > 0 {
            info!("Waiting for rate limit cooldown", remaining_s = wait, remaining = human(wait));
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
                info!("Instance limit reached", max_instances = cfg.max_instances, instances = names, next_check_s = cfg.full_interval);
                sleep(cfg.full_interval).await;
            }
            Ok(Outcome::NoCapacity) => {
                let w = jitter(cfg.retry_interval);
                info!("No capacity in any availability domain", retry_in_s = w);
                st.save();
                sleep(w).await;
            }
            Err(ApiError::RateLimited { retry_after, message }) => {
                let w = jitter(backoff(cfg.rl_base, cfg.rl_max, st.s.rate_limit_streak, retry_after.map(|d| d.as_secs())));
                st.s.rate_limit_streak += 1;
                st.s.rate_limit_until = now() + w;
                st.save();
                warn!("Rate limited by OCI", streak = st.s.rate_limit_streak, wait_s = w, detail = message);
            }
            Err(e) => {
                error!("Request failed", error = e, retry_in_s = cfg.error_interval);
                st.save();
                sleep(cfg.error_interval).await;
            }
        }
    }
}
