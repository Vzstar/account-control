use std::net::IpAddr;

use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::Deserialize;

use crate::domain::{
    ChannelAccount, EnvironmentPreflightCheck, EnvironmentPreflightProbeOutput,
    EnvironmentPreflightReport, EnvironmentPreflightStatus, ExecutionBackend, PreflightSeverity,
};
use crate::error::CoreError;

pub const PROXY_LATENCY_WARN_THRESHOLD_MS: u64 = 1500;

#[derive(Debug, Clone)]
pub struct SiblingPreflightSnapshot {
    pub account_id: String,
    pub display_name: String,
    pub execution_backend: ExecutionBackend,
    pub is_dev_direct: bool,
    pub last_egress_ip: Option<String>,
    pub last_fingerprint_hash: Option<String>,
}

pub struct EnvironmentPreflightInput<'a> {
    pub account: &'a ChannelAccount,
    pub probe: &'a EnvironmentPreflightProbeOutput,
    pub sibling_accounts: &'a [SiblingPreflightSnapshot],
    pub checked_at: DateTime<Utc>,
}

pub(crate) fn preflight_needs_refresh(
    account: &ChannelAccount,
    now: DateTime<Utc>,
    validity: Option<Duration>,
) -> Result<bool, CoreError> {
    if account.last_preflight_status == Some(EnvironmentPreflightStatus::Fail) {
        return Err(CoreError::Validation(format!(
            "账号「{}」最近一次环境预检未通过（fail），请先修复阻断项并重新执行环境预检",
            account.display_name
        )));
    }
    Ok(validity.is_some_and(|validity| {
        account.last_preflight_at.is_none_or(|ts| now - ts >= validity)
    }))
}

pub(crate) fn require_ready_preflight(
    account: &ChannelAccount,
    now: DateTime<Utc>,
    validity: Option<Duration>,
) -> Result<(), CoreError> {
    if preflight_needs_refresh(account, now, validity)? {
        return Err(CoreError::Conflict(format!(
            "账号「{}」的环境预检结果已失效，请重新执行环境预检",
            account.display_name
        )));
    }
    Ok(())
}

pub fn evaluate_environment_preflight(
    input: EnvironmentPreflightInput<'_>,
) -> EnvironmentPreflightReport {
    let EnvironmentPreflightInput {
        account,
        probe,
        sibling_accounts,
        checked_at,
    } = input;

    let mut checks = Vec::with_capacity(9);
    let is_dev_direct =
        account.execution_backend == ExecutionBackend::BuiltinBrowser && account.is_dev_direct;

    // 1. Hard Blocker: Proxy Connectivity
    let proxy_check = if is_dev_direct {
        EnvironmentPreflightCheck {
            id: "proxy_connectivity".to_string(),
            label: "代理连通性".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: if probe.proxy_reachable {
                "开发直连模式网络连通正常".to_string()
            } else {
                "开发直连模式已豁免代理连通性硬阻断".to_string()
            },
            detail: probe.proxy_error.clone(),
        }
    } else if probe.proxy_reachable {
        EnvironmentPreflightCheck {
            id: "proxy_connectivity".to_string(),
            label: "代理连通性".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "代理链路可达且鉴权正常".to_string(),
            detail: probe
                .proxy_latency_ms
                .map(|ms| format!("响应延迟 {ms} ms")),
        }
    } else {
        EnvironmentPreflightCheck {
            id: "proxy_connectivity".to_string(),
            label: "代理连通性".to_string(),
            severity: PreflightSeverity::Fail,
            passed: false,
            message: "代理不可达、认证失败或超时，已阻断执行以防回落本机直连".to_string(),
            detail: probe.proxy_error.clone(),
        }
    };
    checks.push(proxy_check);

    // 2. Hard Blocker: Egress IP Uniqueness
    let normalized_egress = probe
        .observed_egress_ip
        .as_deref()
        .map(str::trim)
        .filter(|ip| ip.parse::<IpAddr>().is_ok())
        .map(str::to_owned);
    let egress_check = if is_dev_direct {
        EnvironmentPreflightCheck {
            id: "egress_ip_uniqueness".to_string(),
            label: "出口 IP 独占性".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "开发直连账号豁免出口 IP 碰撞校验".to_string(),
            detail: normalized_egress.clone(),
        }
    } else if let Some(ref egress_ip) = normalized_egress {
        let colliding = sibling_accounts.iter().find(|s| {
            s.account_id != account.id
                && !s.is_dev_direct
                && normalize_non_empty(s.last_egress_ip.as_deref())
                    .is_some_and(|other| ips_equal(&other, egress_ip))
        });
        if let Some(other) = colliding {
            EnvironmentPreflightCheck {
                id: "egress_ip_uniqueness".to_string(),
                label: "出口 IP 独占性".to_string(),
                severity: PreflightSeverity::Fail,
                passed: false,
                message: format!(
                    "出口 IP ({egress_ip}) 与活跃账号「{}」碰撞，存在上游代理共享风险",
                    other.display_name
                ),
                detail: Some(format!("conflict_account_id={}", other.account_id)),
            }
        } else {
            EnvironmentPreflightCheck {
                id: "egress_ip_uniqueness".to_string(),
                label: "出口 IP 独占性".to_string(),
                severity: PreflightSeverity::Pass,
                passed: true,
                message: format!("出口 IP ({egress_ip}) 与其他活跃账号无碰撞"),
                detail: Some(egress_ip.clone()),
            }
        }
    } else {
        EnvironmentPreflightCheck {
            id: "egress_ip_uniqueness".to_string(),
            label: "出口 IP 独占性".to_string(),
            severity: PreflightSeverity::Fail,
            passed: false,
            message: "未观测到有效的出口 IPv4 或 IPv6 地址，已阻断执行".to_string(),
            detail: None,
        }
    };
    checks.push(egress_check);

    // 3. Hard Blocker: WebRTC Public IP Leak
    let webrtc_check = if let Some(ref egress_ip) = normalized_egress {
        let leaked: Vec<String> = probe
            .webrtc_ips
            .iter()
            .filter_map(|raw| normalize_non_empty(Some(raw.as_str())))
            .filter(|candidate| is_public_ip(candidate) && !ips_equal(candidate, egress_ip))
            .collect();
        if !leaked.is_empty() {
            EnvironmentPreflightCheck {
                id: "webrtc_ip_leak".to_string(),
                label: "WebRTC 真实 IP 防泄漏".to_string(),
                severity: PreflightSeverity::Fail,
                passed: false,
                message: format!(
                    "检测到 WebRTC 泄漏与代理出口不一致的公网 IP：{}",
                    leaked.join(", ")
                ),
                detail: Some(format!(
                    "egress_ip={egress_ip}; leaked_webrtc_ips={}",
                    leaked.join(",")
                )),
            }
        } else {
            EnvironmentPreflightCheck {
                id: "webrtc_ip_leak".to_string(),
                label: "WebRTC 真实 IP 防泄漏".to_string(),
                severity: PreflightSeverity::Pass,
                passed: true,
                message: "未检测到 WebRTC 公网 IP 泄漏".to_string(),
                detail: None,
            }
        }
    } else {
        EnvironmentPreflightCheck {
            id: "webrtc_ip_leak".to_string(),
            label: "WebRTC 真实 IP 防泄漏".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "未检测到 WebRTC 公网 IP 泄漏".to_string(),
            detail: None,
        }
    };
    checks.push(webrtc_check);

    // 4. Hard Blocker: navigator.webdriver Flag
    let webdriver_check = if probe.webdriver_detected {
        EnvironmentPreflightCheck {
            id: "webdriver_flag".to_string(),
            label: "WebDriver 自动化标志".to_string(),
            severity: PreflightSeverity::Fail,
            passed: false,
            message: "检测到 navigator.webdriver === true 自动化特征，已阻断执行".to_string(),
            detail: Some("navigator.webdriver=true".to_string()),
        }
    } else {
        EnvironmentPreflightCheck {
            id: "webdriver_flag".to_string(),
            label: "WebDriver 自动化标志".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "navigator.webdriver 检测正常（未暴露自动化特征）".to_string(),
            detail: None,
        }
    };
    checks.push(webdriver_check);

    // 5. Hard Blocker: External Antidetect Fingerprint Uniqueness
    let normalized_fp = normalize_non_empty(probe.fingerprint_hash.as_deref());
    let external_fp_check = if account.execution_backend.is_external_antidetect() {
        if let Some(ref fp) = normalized_fp {
            let colliding = sibling_accounts.iter().find(|s| {
                s.account_id != account.id
                    && normalize_non_empty(s.last_fingerprint_hash.as_deref())
                        .is_some_and(|other_fp| other_fp.eq_ignore_ascii_case(fp))
            });
            if let Some(other) = colliding {
                EnvironmentPreflightCheck {
                    id: "external_fingerprint_uniqueness".to_string(),
                    label: "外部防关联指纹唯一性".to_string(),
                    severity: PreflightSeverity::Fail,
                    passed: false,
                    message: format!(
                        "当前 {} 环境指纹与活跃账号「{}」完全一致，请检查是否误用了克隆配置",
                        account.execution_backend.as_str(),
                        other.display_name
                    ),
                    detail: Some(format!("conflict_account_id={}", other.account_id)),
                }
            } else {
                EnvironmentPreflightCheck {
                    id: "external_fingerprint_uniqueness".to_string(),
                    label: "外部防关联指纹唯一性".to_string(),
                    severity: PreflightSeverity::Pass,
                    passed: true,
                    message: "外部防关联浏览器指纹哈希与其他活跃账号无碰撞".to_string(),
                    detail: Some(fp.clone()),
                }
            }
        } else {
            EnvironmentPreflightCheck {
                id: "external_fingerprint_uniqueness".to_string(),
                label: "外部防关联指纹唯一性".to_string(),
                severity: PreflightSeverity::Pass,
                passed: true,
                message: "未上报指纹哈希，跳过外部指纹碰撞校验".to_string(),
                detail: None,
            }
        }
    } else {
        EnvironmentPreflightCheck {
            id: "external_fingerprint_uniqueness".to_string(),
            label: "外部防关联指纹唯一性".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "非外部防关联后端，不适用外部指纹硬阻断".to_string(),
            detail: None,
        }
    };
    checks.push(external_fp_check);

    // 6. Soft Warning: Proxy Latency (> 1500ms)
    let latency_check = match probe.proxy_latency_ms {
        Some(ms) if ms > PROXY_LATENCY_WARN_THRESHOLD_MS => EnvironmentPreflightCheck {
            id: "proxy_latency".to_string(),
            label: "代理响应延迟".to_string(),
            severity: PreflightSeverity::Warn,
            passed: true,
            message: format!(
                "代理响应延迟较高（{ms} ms > {PROXY_LATENCY_WARN_THRESHOLD_MS} ms），上传图片或保存草稿时可能变慢"
            ),
            detail: Some(format!("latency_ms={ms}")),
        },
        Some(ms) => EnvironmentPreflightCheck {
            id: "proxy_latency".to_string(),
            label: "代理响应延迟".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: format!("代理响应延迟正常（{ms} ms）"),
            detail: Some(format!("latency_ms={ms}")),
        },
        None => EnvironmentPreflightCheck {
            id: "proxy_latency".to_string(),
            label: "代理响应延迟".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "未采集到延迟指标".to_string(),
            detail: None,
        },
    };
    checks.push(latency_check);

    // 7. Soft Warning: Geo Timezone & Locale Consistency
    let geo_check = evaluate_geo_timezone_locale(probe);
    checks.push(geo_check);

    // 8. Soft Warning: Datacenter IP Heuristic
    let dc_check = if probe.datacenter_ip == Some(true) {
        EnvironmentPreflightCheck {
            id: "datacenter_ip_heuristic".to_string(),
            label: "机房/数据中心 IP 风险".to_string(),
            severity: PreflightSeverity::Warn,
            passed: true,
            message: "出口 IP 命中数据中心/机房特征，长期运营建议切换为独享住宅代理".to_string(),
            detail: normalized_egress.clone(),
        }
    } else {
        EnvironmentPreflightCheck {
            id: "datacenter_ip_heuristic".to_string(),
            label: "机房/数据中心 IP 风险".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "未命中数据中心 IP 启发式风险特征".to_string(),
            detail: None,
        }
    };
    checks.push(dc_check);

    // 9. Soft Warning: Built-In Hardware Fingerprint Overlap
    let builtin_overlap_check = if account.execution_backend == ExecutionBackend::BuiltinBrowser {
        if let Some(ref fp) = normalized_fp {
            let overlapping = sibling_accounts.iter().find(|s| {
                s.account_id != account.id
                    && s.execution_backend == ExecutionBackend::BuiltinBrowser
                    && normalize_non_empty(s.last_fingerprint_hash.as_deref())
                        .is_some_and(|other_fp| other_fp.eq_ignore_ascii_case(fp))
            });
            if let Some(other) = overlapping {
                EnvironmentPreflightCheck {
                    id: "builtin_hardware_overlap".to_string(),
                    label: "内置浏览器同机硬件指纹重叠".to_string(),
                    severity: PreflightSeverity::Warn,
                    passed: true,
                    message: format!(
                        "当前内置浏览器与同机账号「{}」硬件指纹重叠，多号矩阵运营建议升级至 AdsPower（adspower）或比特浏览器（bitbrowser）执行后端",
                        other.display_name
                    ),
                    detail: Some(format!("overlap_account_id={}", other.account_id)),
                }
            } else {
                EnvironmentPreflightCheck {
                    id: "builtin_hardware_overlap".to_string(),
                    label: "内置浏览器同机硬件指纹重叠".to_string(),
                    severity: PreflightSeverity::Pass,
                    passed: true,
                    message: "当前未检测到其他内置浏览器账号硬件指纹重叠".to_string(),
                    detail: None,
                }
            }
        } else {
            EnvironmentPreflightCheck {
                id: "builtin_hardware_overlap".to_string(),
                label: "内置浏览器同机硬件指纹重叠".to_string(),
                severity: PreflightSeverity::Pass,
                passed: true,
                message: "未上报浏览器硬件指纹哈希".to_string(),
                detail: None,
            }
        }
    } else {
        EnvironmentPreflightCheck {
            id: "builtin_hardware_overlap".to_string(),
            label: "内置浏览器同机硬件指纹重叠".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "当前已使用外部防关联执行后端".to_string(),
            detail: None,
        }
    };
    checks.push(builtin_overlap_check);

    let overall_status = if checks.iter().any(|c| c.severity == PreflightSeverity::Fail) {
        EnvironmentPreflightStatus::Fail
    } else if checks.iter().any(|c| c.severity == PreflightSeverity::Warn) {
        EnvironmentPreflightStatus::Warn
    } else {
        EnvironmentPreflightStatus::Pass
    };

    EnvironmentPreflightReport {
        account_id: account.id.clone(),
        execution_backend: account.execution_backend,
        status: overall_status,
        observed_egress_ip: normalized_egress,
        observed_geo_country: normalize_non_empty(probe.observed_geo_country.as_deref()),
        observed_geo_timezone: normalize_non_empty(probe.observed_geo_timezone.as_deref()),
        browser_timezone: normalize_non_empty(probe.browser_timezone.as_deref()),
        browser_locale: normalize_non_empty(probe.browser_locale.as_deref()),
        proxy_latency_ms: probe.proxy_latency_ms,
        webrtc_ips: probe.webrtc_ips.clone(),
        webdriver_detected: Some(probe.webdriver_detected),
        fingerprint_hash: normalized_fp,
        datacenter_ip: probe.datacenter_ip,
        checks,
        checked_at,
    }
}

fn evaluate_geo_timezone_locale(
    probe: &EnvironmentPreflightProbeOutput,
) -> EnvironmentPreflightCheck {
    let geo_tz = normalize_non_empty(probe.observed_geo_timezone.as_deref());
    let browser_tz = normalize_non_empty(probe.browser_timezone.as_deref());
    let geo_country = normalize_non_empty(probe.observed_geo_country.as_deref())
        .map(|c| c.to_ascii_uppercase());
    let browser_locale = normalize_non_empty(probe.browser_locale.as_deref());

    let mut mismatches = Vec::new();
    if let (Some(gtz), Some(btz)) = (&geo_tz, &browser_tz) {
        if canonicalize_timezone(gtz) != canonicalize_timezone(btz) {
            mismatches.push(format!("出口时区({gtz})与浏览器时区({btz})不一致"));
        }
    }
    if let (Some(country), Some(locale)) = (&geo_country, &browser_locale) {
        if let Some(locale_region) = extract_locale_region(locale) {
            if locale_region != *country {
                mismatches.push(format!(
                    "出口国家/地区({country})与浏览器语言区域({locale})不一致"
                ));
            }
        }
    }

    if !mismatches.is_empty() {
        EnvironmentPreflightCheck {
            id: "geo_timezone_locale_match".to_string(),
            label: "地理归属与时区/语言一致性".to_string(),
            severity: PreflightSeverity::Warn,
            passed: true,
            message: format!("检测到环境地理一致性偏差：{}", mismatches.join("；")),
            detail: Some(mismatches.join("; ")),
        }
    } else {
        EnvironmentPreflightCheck {
            id: "geo_timezone_locale_match".to_string(),
            label: "地理归属与时区/语言一致性".to_string(),
            severity: PreflightSeverity::Pass,
            passed: true,
            message: "出口地理位置与浏览器时区、语言设置一致".to_string(),
            detail: None,
        }
    }
}

fn canonicalize_timezone(tz: &str) -> String {
    let lower = tz.trim().to_ascii_lowercase();
    match lower.as_str() {
        "asia/chongqing" | "asia/harbin" | "asia/urumqi" | "prc" | "asia/beijing" => {
            "asia/shanghai".to_string()
        }
        "japan" => "asia/tokyo".to_string(),
        "etc/utc" | "utc" | "gmt" | "etc/gmt" => "utc".to_string(),
        _ => lower,
    }
}

fn extract_locale_region(locale: &str) -> Option<String> {
    let parts: Vec<&str> = locale.split(['-', '_']).collect();
    for part in parts.iter().skip(1) {
        if part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(part.to_ascii_uppercase());
        }
    }
    None
}

fn normalize_non_empty(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn ips_equal(a: &str, b: &str) -> bool {
    match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
        (Ok(ia), Ok(ib)) => ia == ib,
        _ => a.eq_ignore_ascii_case(b),
    }
}

pub fn is_public_ip(ip_str: &str) -> bool {
    let Ok(ip) = ip_str.trim().parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_cgnat = a == 100 && (64..=127).contains(&b);
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified()
                || is_cgnat)
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_unique_local
                || is_link_local)
        }
    }
}

#[derive(Debug, Deserialize)]
struct EgressGeoProbeResponse {
    ip: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
    timezone: Option<String>,
    datacenter: Option<bool>,
    is_datacenter: Option<bool>,
    hosting: Option<bool>,
}

pub async fn enrich_probe_from_egress_url(
    client: &Client,
    probe_url: &str,
    probe: &mut EnvironmentPreflightProbeOutput,
) {
    let needs_geo = probe.observed_geo_country.is_none()
        || probe.observed_geo_timezone.is_none()
        || probe.datacenter_ip.is_none();
    if !needs_geo || probe_url.trim().is_empty() {
        return;
    }

    let Ok(resp) = client.get(probe_url.trim()).send().await else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    let Ok(parsed) = resp.json::<EgressGeoProbeResponse>().await else {
        return;
    };

    if probe.observed_egress_ip.is_none() {
        probe.observed_egress_ip = parsed.ip;
    }
    if probe.observed_geo_country.is_none() {
        probe.observed_geo_country = parsed.country_code.or(parsed.country);
    }
    if probe.observed_geo_timezone.is_none() {
        probe.observed_geo_timezone = parsed.timezone;
    }
    if probe.datacenter_ip.is_none() {
        probe.datacenter_ip = parsed
            .datacenter
            .or(parsed.is_datacenter)
            .or(parsed.hosting);
    }
}
