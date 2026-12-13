//! Telegram notification, sent only when an instance is created.
use crate::config::Cfg;
use crate::util::sleep;
use serde_json::{json, Value};

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub struct Created<'a> {
    pub inst: &'a Value,
    pub fallback_name: &'a str,
    pub ad: &'a str,
    pub count: usize,
    pub attempts: u64,
    pub elapsed: String,
}

pub fn success_message(cfg: &Cfg, c: &Created) -> String {
    let ocid = c.inst["id"].as_str().unwrap_or_default();
    format!(
        "<b>Tạo máy Oracle Cloud thành công</b>\n\n\
         {}\
         <b>Tên:</b> {}\n\
         <b>Cấu hình:</b> {} · {} OCPU · {} GB RAM\n\
         <b>Region:</b> {}\n\
         <b>AD:</b> {}\n\
         <b>Trạng thái:</b> {}\n\
         <b>Số máy:</b> {}/{}\n\
         <b>Số lần thử:</b> {} trong {}\n\
         <b>OCID:</b> <code>{}</code>\n\n\
         <a href=\"https://cloud.oracle.com/compute/instances/{}?region={}\">Mở trên Oracle Console</a>\n\
         Máy chưa có IP public: vào Attached VNICs, mục IPv4 Addresses để gán.",
        if cfg.account.is_empty() { String::new() } else { format!("<b>Tài khoản:</b> {}\n", esc(&cfg.account)) },
        esc(c.inst["displayName"].as_str().unwrap_or(c.fallback_name)),
        esc(&cfg.shape),
        cfg.ocpus,
        cfg.memory,
        esc(&cfg.region),
        esc(c.ad),
        esc(c.inst["lifecycleState"].as_str().unwrap_or("?")),
        c.count,
        cfg.max_instances,
        c.attempts,
        c.elapsed,
        esc(ocid),
        ocid,
        cfg.region,
    )
}

pub async fn send(http: &reqwest::Client, cfg: &Cfg, text: &str) {
    if cfg.tg_token.is_empty() || cfg.tg_chat.is_empty() {
        return;
    }
    let url = format!("https://api.telegram.org/bot{}/sendMessage", cfg.tg_token);
    let body = json!({ "chat_id": cfg.tg_chat, "text": text, "parse_mode": "HTML", "disable_web_page_preview": true });
    for _ in 0..3 {
        match http.post(&url).json(&body).send().await {
            Ok(r) if r.status().is_success() => return info!("Telegram notification sent"),
            Ok(r) => warn!("Telegram API error", status = r.status().as_u16(), body = r.text().await.unwrap_or_default()),
            Err(e) => warn!("Telegram request failed", error = e),
        }
        sleep(5).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html() {
        assert_eq!(esc("a<b>&c"), "a&lt;b&gt;&amp;c");
    }
}
