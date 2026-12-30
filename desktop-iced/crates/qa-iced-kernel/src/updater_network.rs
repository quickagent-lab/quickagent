//! Cross-platform updater HTTP transport (OS system proxy + SOCKS5 + direct fallback)
//! and structured network diagnostics for AI-assisted troubleshooting.

use crate::updater::{
    CURRENT_APP_VERSION, HTTP_USER_AGENT, current_install_target, current_platform_key,
    normalize_update_source, parse_update_response,
};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

pub(crate) fn build_proxy_http_client(timeout_secs: u64) -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(timeout_secs.min(15)))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .context("初始化更新 HTTP 客户端失败")
}

pub(crate) fn build_direct_http_client(timeout_secs: u64) -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .user_agent(HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(timeout_secs.min(15)))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .context("初始化直连更新 HTTP 客户端失败")
}

/// Execute a GET request using OS system proxy / env proxy first; if TCP connect fails
/// (for example a stale local proxy port returning Windows 10061 / ECONNREFUSED),
/// automatically retry once via direct connection (`.no_proxy()`).
pub(crate) fn send_get_with_fallback(
    timeout_secs: u64,
    url: &str,
    accept_github_json: bool,
) -> Result<(reqwest::blocking::Response, &'static str)> {
    let proxy_client = build_proxy_http_client(timeout_secs)?;
    let mut req = proxy_client.get(url);
    if accept_github_json {
        req = req.header("Accept", "application/vnd.github+json");
    }
    match req.send() {
        Ok(resp) => Ok((resp, "system_proxy")),
        Err(proxy_err) if proxy_err.is_connect() || proxy_err.is_timeout() => {
            let direct_client = build_direct_http_client(timeout_secs)?;
            let mut direct_req = direct_client.get(url);
            if accept_github_json {
                direct_req = direct_req.header("Accept", "application/vnd.github+json");
            }
            match direct_req.send() {
                Ok(resp) => Ok((resp, "direct_fallback")),
                Err(direct_err) => Err(anyhow!(
                    "{proxy_err}（自动回退直连仍失败：{direct_err}）"
                )),
            }
        }
        Err(proxy_err) => Err(proxy_err.into()),
    }
}

/// Mask credentials in proxy URLs (`http://user:pass@host:port` -> `http://***@host:port`).
pub fn mask_proxy_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((before_at, after_at)) = trimmed.rsplit_once('@') {
        if let Some((scheme, _creds)) = before_at.split_once("://") {
            return format!("{scheme}://***@{after_at}");
        }
        return format!("***@{after_at}");
    }
    trimmed.to_owned()
}

/// Parse Windows `ProxyServer` registry strings such as:
/// - `127.0.0.1:7890`
/// - `http=127.0.0.1:10809;https=127.0.0.1:10809`
/// - `socks=127.0.0.1:10808`
pub fn extract_proxy_host_ports(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([';', ',']) {
        let mut s = part.trim();
        if s.is_empty() {
            continue;
        }
        if let Some((_, rhs)) = s.split_once('=') {
            s = rhs.trim();
        }
        if let Some((_, rhs)) = s.split_once("://") {
            s = rhs;
        }
        if let Some((_, rhs)) = s.rsplit_once('@') {
            s = rhs;
        }
        let host_port = s.split('/').next().unwrap_or("").trim();
        if host_port.contains(':') && !out.iter().any(|x| x == host_port) {
            out.push(host_port.to_owned());
        }
    }
    out
}

fn probe_tcp_endpoint(host_port: &str, timeout_ms: u64) -> Value {
    let started = Instant::now();
    let addrs: Vec<SocketAddr> = match host_port.to_socket_addrs() {
        Ok(it) => it.collect(),
        Err(e) => {
            return json!({
                "endpoint": host_port,
                "reachable": false,
                "error": e.to_string(),
            });
        }
    };
    let Some(addr) = addrs.first().copied() else {
        return json!({
            "endpoint": host_port,
            "reachable": false,
            "error": "DNS resolved 0 addresses",
        });
    };
    match TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)) {
        Ok(_) => json!({
            "endpoint": host_port,
            "resolved": addr.to_string(),
            "reachable": true,
            "latency_ms": started.elapsed().as_millis() as u64,
        }),
        Err(e) => json!({
            "endpoint": host_port,
            "resolved": addr.to_string(),
            "reachable": false,
            "latency_ms": started.elapsed().as_millis() as u64,
            "error": e.to_string(),
        }),
    }
}

#[cfg(windows)]
fn read_windows_system_proxy() -> Value {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_SZ, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn query_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let wname = to_wide(name);
        let mut kind = 0u32;
        let mut val = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                (&mut val as *mut u32).cast::<u8>(),
                &mut size,
            )
        };
        (rc == 0 && kind == REG_DWORD).then_some(val)
    }

    fn query_string(hkey: HKEY, name: &str) -> Option<String> {
        let wname = to_wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if rc != 0 || size == 0 || (kind != REG_SZ && kind != 2) {
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2];
        let rc2 = unsafe {
            RegQueryValueExW(
                hkey,
                wname.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buf.as_mut_ptr().cast::<u8>(),
                &mut size,
            )
        };
        if rc2 != 0 {
            return None;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }

    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey.is_null() {
        return json!({ "supported": true, "readable": false });
    }
    let enabled = query_dword(hkey, "ProxyEnable").unwrap_or(0) != 0;
    let server = query_string(hkey, "ProxyServer");
    let override_list = query_string(hkey, "ProxyOverride");
    let auto_config_url = query_string(hkey, "AutoConfigURL");
    unsafe {
        RegCloseKey(hkey);
    }

    let mut probes = Vec::new();
    if enabled {
        if let Some(ref srv) = server {
            for ep in extract_proxy_host_ports(srv) {
                probes.push(probe_tcp_endpoint(&ep, 1500));
            }
        }
    }

    json!({
        "supported": true,
        "readable": true,
        "proxy_enable": enabled,
        "proxy_server": server.as_deref().map(mask_proxy_value),
        "proxy_override": override_list,
        "auto_config_url": auto_config_url.as_deref().map(mask_proxy_value),
        "proxy_port_probes": probes,
    })
}

#[cfg(not(windows))]
fn read_windows_system_proxy() -> Value {
    json!({ "supported": false })
}

fn detect_proxy_config() -> Value {
    let mut env_proxies = serde_json::Map::new();
    let mut env_probes = Vec::new();
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        if let Ok(val) = std::env::var(key)
            && !val.trim().is_empty()
        {
            let masked = mask_proxy_value(&val);
            if !key.eq_ignore_ascii_case("no_proxy") {
                for ep in extract_proxy_host_ports(&val) {
                    env_probes.push(probe_tcp_endpoint(&ep, 1500));
                }
            }
            env_proxies.insert(key.to_owned(), Value::String(masked));
        }
    }
    json!({
        "env": env_proxies,
        "env_proxy_probes": env_probes,
        "windows_internet_settings": read_windows_system_proxy(),
    })
}

pub fn is_loopback_or_unspecified_ip(ip: IpAddr) -> bool {
    ip.is_loopback() || ip.is_unspecified()
}

fn probe_dns_host(host: &str) -> Value {
    let started = Instant::now();
    match (host, 443u16).to_socket_addrs() {
        Ok(it) => {
            let mut ips = Vec::new();
            let mut suspicious_loopback = false;
            for addr in it {
                let ip = addr.ip();
                if is_loopback_or_unspecified_ip(ip) {
                    suspicious_loopback = true;
                }
                let s = ip.to_string();
                if !ips.contains(&s) {
                    ips.push(s);
                }
            }
            json!({
                "host": host,
                "ok": !ips.is_empty(),
                "ips": ips,
                "suspicious_loopback": suspicious_loopback,
                "latency_ms": started.elapsed().as_millis() as u64,
            })
        }
        Err(e) => json!({
            "host": host,
            "ok": false,
            "ips": [],
            "suspicious_loopback": false,
            "latency_ms": started.elapsed().as_millis() as u64,
            "error": e.to_string(),
        }),
    }
}

fn classify_reqwest_error(err: &reqwest::Error) -> &'static str {
    let msg = format!("{err:#}").to_ascii_lowercase();
    if msg.contains("10061") || msg.contains("connection refused") || msg.contains("积极拒绝") {
        "connection_refused"
    } else if err.is_timeout() || msg.contains("timed out") {
        "timeout"
    } else if msg.contains("dns") || msg.contains("resolve") || msg.contains("no such host") {
        "dns_error"
    } else if msg.contains("tls") || msg.contains("certificate") || msg.contains("handshake") {
        "tls_error"
    } else if err.is_connect() {
        "connect_error"
    } else {
        "http_error"
    }
}

fn probe_http_url(url: &str, head_only: bool, use_system_proxy: bool) -> (Value, Option<Value>) {
    let started = Instant::now();
    let client = if use_system_proxy {
        build_proxy_http_client(12)
    } else {
        build_direct_http_client(12)
    };
    let client = match client {
        Ok(c) => c,
        Err(e) => {
            return (
                json!({
                    "ok": false,
                    "mode": if use_system_proxy { "system_proxy" } else { "direct" },
                    "error": e.to_string(),
                    "error_kind": "client_init",
                }),
                None,
            );
        }
    };
    let mut req = if head_only {
        client.head(url)
    } else {
        client.get(url)
    };
    if !head_only && url.contains("api.github.com") {
        req = req.header("Accept", "application/vnd.github+json");
    }
    match req.send() {
        Ok(resp) => {
            let status = resp.status();
            let final_url = resp.url().to_string();
            let content_length = resp.content_length();
            let parsed_json = if !head_only && status.is_success() {
                resp.json::<Value>().ok()
            } else {
                None
            };
            (
                json!({
                    "ok": status.is_success(),
                    "mode": if use_system_proxy { "system_proxy" } else { "direct" },
                    "status": status.as_u16(),
                    "final_url": final_url,
                    "content_length": content_length,
                    "latency_ms": started.elapsed().as_millis() as u64,
                }),
                parsed_json,
            )
        }
        Err(e) => (
            json!({
                "ok": false,
                "mode": if use_system_proxy { "system_proxy" } else { "direct" },
                "latency_ms": started.elapsed().as_millis() as u64,
                "error_kind": classify_reqwest_error(&e),
                "error": format!("{e:#}"),
            }),
            None,
        ),
    }
}

/// Run a comprehensive, read-only network & environment diagnosis for QuickAgent updates.
pub fn diagnose_update_network(raw_source: &str) -> Value {
    let endpoint_res = normalize_update_source(raw_source);
    let install_target = current_install_target().ok().map(|t| {
        json!({
            "install_root": t.install_root.display().to_string(),
            "executable_path": t.executable_path.display().to_string(),
            "can_self_replace": t.can_self_replace,
            "reason": t.reason,
        })
    });
    let proxy = detect_proxy_config();
    let mut findings: Vec<String> = Vec::new();
    let mut suggestions: Vec<String> = Vec::new();

    if let Some(probes) = proxy["windows_internet_settings"]["proxy_port_probes"].as_array() {
        for p in probes {
            if p["reachable"] == false {
                let ep = p["endpoint"].as_str().unwrap_or("unknown");
                findings.push(format!(
                    "Windows 系统代理已开启，但目标代理端口 {ep} 无法连接（连接被拒绝/未监听）"
                ));
                suggestions.push(format!(
                    "请启动对应代理软件使 {ep} 恢复监听，或在 Windows「设置 → 网络和 Internet → 代理」关闭失效的手动代理。"
                ));
            }
        }
    }
    if let Some(probes) = proxy["env_proxy_probes"].as_array() {
        for p in probes {
            if p["reachable"] == false {
                let ep = p["endpoint"].as_str().unwrap_or("unknown");
                findings.push(format!(
                    "环境变量代理指向的端口 {ep} 当前无法连接"
                ));
                suggestions.push(format!(
                    "检查并清理失效的 HTTP_PROXY/HTTPS_PROXY/ALL_PROXY 环境变量，或启动监听 {ep} 的本地代理。"
                ));
            }
        }
    }

    let endpoint = match endpoint_res {
        Ok(ep) => ep,
        Err(e) => {
            findings.push(format!("更新源地址格式无效：{e}"));
            suggestions.push("在设置中将更新源重置为默认 GitHub Release，或填写合法的 http(s)://latest.json 地址。".into());
            return json!({
                "current_version": CURRENT_APP_VERSION,
                "platform": current_platform_key(),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "update_source": raw_source,
                "endpoint": null,
                "install_target": install_target,
                "proxy": proxy,
                "dns": [],
                "endpoint_probes": null,
                "download_probes": null,
                "findings": findings,
                "suggestions": suggestions,
            });
        }
    };

    let mut hosts_to_check: Vec<String> = Vec::new();
    if let Ok(parsed) = reqwest::Url::parse(&endpoint)
        && let Some(h) = parsed.host_str()
    {
        hosts_to_check.push(h.to_owned());
        if h.contains("github.com") {
            for extra in ["github.com", "release-assets.githubusercontent.com"] {
                if !hosts_to_check.iter().any(|x| x == extra) {
                    hosts_to_check.push(extra.to_owned());
                }
            }
        }
    }
    let dns: Vec<Value> = hosts_to_check.iter().map(|h| probe_dns_host(h)).collect();
    for d in &dns {
        let host = d["host"].as_str().unwrap_or("");
        if d["suspicious_loopback"] == true {
            findings.push(format!(
                "域名 {host} 被解析到本机回环/空地址（{}），通常是 hosts 文件或本地加速工具残留导致",
                d["ips"]
            ));
            suggestions.push(format!(
                "检查系统 hosts 文件中是否有 {host} 指向 127.0.0.1 / 0.0.0.0 的记录，清理或开启对应的本地加速工具。"
            ));
        } else if d["ok"] == false {
            findings.push(format!(
                "域名 {host} DNS 解析失败：{}",
                d["error"].as_str().unwrap_or("unknown")
            ));
        }
    }

    let (ep_proxy, body_proxy) = probe_http_url(&endpoint, false, true);
    let (ep_direct, body_direct) = probe_http_url(&endpoint, false, false);
    let body = body_proxy.or(body_direct);

    let mut download_url: Option<String> = None;
    let mut latest_version: Option<String> = None;
    if let Some(ref b) = body
        && let Ok(parsed) = parse_update_response(&endpoint, b, current_platform_key(), CURRENT_APP_VERSION)
    {
        match parsed {
            crate::updater::UpdateCheckResult::Available(info) => {
                latest_version = Some(info.version);
                download_url = Some(info.download_url);
            }
            crate::updater::UpdateCheckResult::UpToDate { latest_version: v, .. } => {
                latest_version = Some(v);
            }
        }
    }

    let download_probes = download_url.as_ref().map(|dl| {
        let (dl_proxy, _) = probe_http_url(dl, true, true);
        let (dl_direct, _) = probe_http_url(dl, true, false);
        if dl_proxy["ok"] != true && dl_direct["ok"] != true {
            findings.push(format!(
                "更新源可访问，但安装包下载地址 {dl} 在系统代理与直连模式下均失败（代理：{}；直连：{}）",
                dl_proxy["error_kind"].as_str().unwrap_or("unknown"),
                dl_direct["error_kind"].as_str().unwrap_or("unknown"),
            ));
            suggestions.push(
                "若所在网络限制 GitHub 附件下载，请开启可访问 GitHub 的代理/TUN 模式，或在设置中切换到公司内网更新源，也可在浏览器打开 Release 页手动下载便携包覆盖。"
                    .into(),
            );
        } else if dl_proxy["ok"] != true && dl_direct["ok"] == true {
            findings.push("系统代理通道无法访问更新包下载地址，但直连通道正常（更新器将自动回退直连）。".into());
        } else if dl_proxy["ok"] == true && dl_direct["ok"] != true {
            findings.push("直连无法访问 GitHub 下载源，但通过系统代理可以正常下载。".into());
        }
        json!({
            "url": dl,
            "with_system_proxy": dl_proxy,
            "direct_no_proxy": dl_direct,
        })
    });

    if ep_proxy["ok"] != true && ep_direct["ok"] != true {
        findings.push(format!(
            "更新源 {endpoint} 在系统代理与直连模式下均无法访问（代理：{}；直连：{}）",
            ep_proxy["error_kind"].as_str().unwrap_or("unknown"),
            ep_direct["error_kind"].as_str().unwrap_or("unknown"),
        ));
        if suggestions.is_empty() {
            suggestions.push("请检查网络连通性、系统代理状态或切换至内网更新源。".into());
        }
    }
    if findings.is_empty() {
        findings.push("更新源与下载通道探测均正常。".into());
    }

    json!({
        "current_version": CURRENT_APP_VERSION,
        "latest_version": latest_version,
        "platform": current_platform_key(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "update_source": raw_source,
        "endpoint": endpoint,
        "install_target": install_target,
        "proxy": proxy,
        "dns": dns,
        "endpoint_probes": {
            "with_system_proxy": ep_proxy,
            "direct_no_proxy": ep_direct,
        },
        "download_probes": download_probes,
        "findings": findings,
        "suggestions": suggestions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_credentials_in_proxy_urls() {
        assert_eq!(
            mask_proxy_value("http://alice:s3cr3t@127.0.0.1:7890"),
            "http://***@127.0.0.1:7890"
        );
        assert_eq!(mask_proxy_value("127.0.0.1:10808"), "127.0.0.1:10808");
    }

    #[test]
    fn extracts_windows_and_url_proxy_host_ports() {
        assert_eq!(
            extract_proxy_host_ports("127.0.0.1:7890"),
            vec!["127.0.0.1:7890"]
        );
        assert_eq!(
            extract_proxy_host_ports("http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808"),
            vec!["127.0.0.1:10809", "127.0.0.1:10808"]
        );
        assert_eq!(
            extract_proxy_host_ports("socks5h://user:pw@127.0.0.1:10808/"),
            vec!["127.0.0.1:10808"]
        );
    }

    #[test]
    fn detects_loopback_and_unspecified_ips() {
        assert!(is_loopback_or_unspecified_ip("127.0.0.1".parse().unwrap()));
        assert!(is_loopback_or_unspecified_ip("0.0.0.0".parse().unwrap()));
        assert!(is_loopback_or_unspecified_ip("::1".parse().unwrap()));
        assert!(!is_loopback_or_unspecified_ip("140.82.113.4".parse().unwrap()));
    }
}
