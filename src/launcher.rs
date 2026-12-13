//! One round: count existing instances, then try LaunchInstance in each AD.
use crate::config::Cfg;
use crate::oci::{ApiError, Oci};
use crate::state::Store;
use crate::telegram;
use crate::util::{human, jitter, now, sleep};
use reqwest::Method;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub enum Outcome {
    Full(String),
    NoCapacity,
    Created,
}

async fn availability_domains(oci: &Oci, cfg: &Cfg, st: &mut Store) -> Result<Vec<String>, ApiError> {
    if !cfg.ads.is_empty() {
        return Ok(cfg.ads.clone());
    }
    let key = format!("{:x}", Sha256::digest(format!("{}|{}|{}", cfg.region, cfg.tenancy, cfg.user)));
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

/// Instances of this shape that still count toward the limit (same rule as PHP: everything but TERMINATED).
fn active<'a>(list: &'a Value, shape: &str) -> Vec<&'a Value> {
    list.as_array().into_iter().flatten().filter(|i| i["shape"] == shape && i["lifecycleState"] != "TERMINATED").collect()
}

fn launch_body(cfg: &Cfg, name: &str, ad: &str) -> Value {
    json!({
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
    })
}

pub async fn attempt(http: &reqwest::Client, oci: &Oci, cfg: &Cfg, st: &mut Store) -> Result<Outcome, ApiError> {
    let list = oci.call(Method::GET, "iaas", "/instances/", &[("compartmentId", &cfg.tenancy)], None).await?;
    let active = active(&list, &cfg.shape);
    if active.len() >= cfg.max_instances {
        let names = active.iter().map(|i| format!("{} ({})", i["displayName"].as_str().unwrap_or("?"), i["lifecycleState"].as_str().unwrap_or("?")));
        return Ok(Outcome::Full(names.collect::<Vec<_>>().join(", ")));
    }

    for (idx, ad) in availability_domains(oci, cfg, st).await?.iter().enumerate() {
        if idx > 0 {
            sleep(jitter(cfg.ad_interval)).await;
        }
        let name = format!("instance-{}", chrono::Local::now().format("%Y%m%d-%H%M"));
        st.s.attempts += 1;
        info!("Launching instance", attempt = st.s.attempts, ad = ad, shape = cfg.shape, ocpus = cfg.ocpus, memory_gb = cfg.memory);
        match oci.call(Method::POST, "iaas", "/instances/", &[], Some(&launch_body(cfg, &name, ad))).await {
            Ok(inst) => {
                info!(
                    "Instance created",
                    name = inst["displayName"].as_str().unwrap_or(&name),
                    id = inst["id"].as_str().unwrap_or_default(),
                    state = inst["lifecycleState"].as_str().unwrap_or_default(),
                    ad = ad,
                    attempts = st.s.attempts,
                );
                let msg = telegram::success_message(
                    cfg,
                    &telegram::Created {
                        inst: &inst,
                        fallback_name: &name,
                        ad,
                        count: active.len() + 1,
                        attempts: st.s.attempts,
                        elapsed: human(now().saturating_sub(st.s.since)),
                    },
                );
                st.s.attempts = 0;
                st.s.since = now();
                st.save();
                telegram::send(http, cfg, &msg).await;
                return Ok(Outcome::Created);
            }
            Err(e) if e.is_out_of_capacity() => info!("Out of capacity", ad = ad),
            Err(e) => return Err(e),
        }
    }
    Ok(Outcome::NoCapacity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_non_terminated_of_shape() {
        let list = json!([
            { "shape": "A1", "lifecycleState": "RUNNING" },
            { "shape": "A1", "lifecycleState": "TERMINATED" },
            { "shape": "A1", "lifecycleState": "STOPPED" },
            { "shape": "E2", "lifecycleState": "RUNNING" }
        ]);
        assert_eq!(active(&list, "A1").len(), 2);
    }
}
