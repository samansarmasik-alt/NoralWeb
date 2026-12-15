//! Paylaşımlı HTTP ajan havuzları, yeniden deneme, hız freni ve çerez kavanozu.

use super::host_of;
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Dönen kullanıcı ajanları — bot imzasını dağıtmak için (deneysel hasat desteği).
pub(crate) const UAS: [&str; 3] = [
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/125.0 Edg/125.0",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36",
];

pub(crate) static UA_IDX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn ua_rot() -> &'static str {
    let i = UA_IDX.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    UAS[i % UAS.len()]
}

pub(crate) fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(6))
            .build()
    })
}

/// IPv4 adresinin kamuya açık (yönlendirilebilir) olup olmadığını kontrol eder.
fn is_public_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || o[0] == 0 // 0.0.0.0/8 ("this network")
        || ip.is_loopback() // 127.0.0.0/8
        || ip.is_private() // 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
        || ip.is_link_local() // 169.254.0.0/16 (cloud metadata dahil)
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10 CGNAT
        || ip.is_multicast() // 224.0.0.0/4
        || ip.is_broadcast() // 255.255.255.255
        || o[0] >= 240) // 240.0.0.0/4 ayrılmış
}

/// IPv6 adresinin kamuya açık olup olmadığını kontrol eder (IPv4-mapped dahil).
fn is_public_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg = ip.segments();
    // NAT64 well-known prefix: 64:ff9b::/96
    if seg[0] == 0x0064
        && seg[1] == 0xff9b
        && seg[2] == 0
        && seg[3] == 0
        && seg[4] == 0
        && seg[5] == 0
    {
        let v4 = std::net::Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_public_ipv4(v4);
    }
    // Kullanımdan kalkmış IPv4-uyumlu IPv6 (::a.b.c.d)
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        return false;
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique-local
        || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (seg[0] & 0xffc0) == 0xfec0) // fec0::/10 site-local
}

/// Verilen IP adresinin kamuya açık olup olmadığını doğrular.
fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_public_ipv4(v4),
        std::net::IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// HTTP/HTTPS URL'sinden (şema, ana bilgisayar, port) üçlüsünü ayrıştırır.
fn parse_http_url(url: &str) -> Result<(&str, &str, u16), String> {
    if url.is_empty() || url.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace()) {
        return Err("geçersiz url karakteri".to_string());
    }
    let Some(sep) = url.find("://") else {
        return Err("şema eksik".to_string());
    };
    let scheme = &url[..sep];
    let default_port = if scheme.eq_ignore_ascii_case("http") {
        80
    } else if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        return Err("yalnızca http/https desteklenir".to_string());
    };
    let rest = &url[sep + 3..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err("geçersiz otorite".to_string());
    }
    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err("kapanmamış ipv6 parantezi".to_string());
        };
        let host = &after_open[..close];
        if host.is_empty() || host.contains('%') {
            return Err("geçersiz ipv6 adresi".to_string());
        }
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            default_port
        } else if let Some(p) = tail.strip_prefix(':') {
            let parsed = p.parse::<u16>().map_err(|_| "geçersiz port".to_string())?;
            if parsed == 0 {
                return Err("geçersiz port".to_string());
            }
            parsed
        } else {
            return Err("geçersiz ipv6 otoritesi".to_string());
        };
        (host, port)
    } else {
        let mut parts = authority.split(':');
        let host = parts.next().unwrap_or("");
        let port = match (parts.next(), parts.next()) {
            (None, None) => default_port,
            (Some(p), None) => {
                let parsed = p.parse::<u16>().map_err(|_| "geçersiz port".to_string())?;
                if parsed == 0 {
                    return Err("geçersiz port".to_string());
                }
                parsed
            }
            _ => return Err("geçersiz otorite".to_string()),
        };
        (host, port)
    };
    if host.is_empty() {
        return Err("boş ana bilgisayar".to_string());
    }
    Ok((scheme, host, port))
}

/// Dışa giden URL'nin http/https olduğunu ve yalnızca kamuya açık IP'lere çözümlendiğini doğrular.
/// DNS çözümü başarısızsa veya boş dönerse kapalı (Err) olarak başarısız olur.
pub fn validate_public_url(url: &str) -> Result<(), String> {
    let (_scheme, host, port) = parse_http_url(url)?;
    let host_no_dot = host.trim_end_matches('.');
    if host_no_dot.is_empty()
        || host_no_dot.eq_ignore_ascii_case("localhost")
        || host_no_dot.to_ascii_lowercase().ends_with(".localhost")
    {
        return Err("localhost engellendi".to_string());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return if is_public_ip(ip) {
            Ok(())
        } else {
            Err("kamuya açık olmayan ip engellendi".to_string())
        };
    }
    let addrs: Vec<std::net::SocketAddr> =
        std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
            .map_err(|_| "dns çözümü başarısız".to_string())?
            .collect();
    if addrs.is_empty() {
        return Err("dns boş döndü".to_string());
    }
    if addrs.iter().any(|a| !is_public_ip(a.ip())) {
        return Err("kamuya açık olmayan ip engellendi".to_string());
    }
    Ok(())
}

/// Her bağlantıda çözümlenen tüm SocketAddr hedeflerini doğrulayan ureq çözücüsü.
pub(crate) struct PublicResolver;

impl ureq::Resolver for PublicResolver {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        let addrs: Vec<std::net::SocketAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(netloc)?.collect();
        if addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "dns boş döndü",
            ));
        }
        if addrs.iter().any(|a| !is_public_ip(a.ip())) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "kamuya açık olmayan ip engellendi",
            ));
        }
        Ok(addrs)
    }
}

pub(crate) fn agent_fast() -> &'static ureq::Agent {
    static AGENT_FAST: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT_FAST.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .redirects(0)
            .resolver(PublicResolver)
            .build()
    })
}

/// Uzun kuyruk: ilk atışta 6sn'yi aşan yavaş uçlar (Marginalia + OpenLib) için.
/// SADECE bu iki src fns kullanır, diğerlerine dokunma.
pub(crate) const AGENT_LONG_SECS: u64 = 12;

pub(crate) fn agent_long() -> &'static ureq::Agent {
    static AGENT_LONG: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT_LONG.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(AGENT_LONG_SECS))
            .build()
    })
}

/// Yönlendirmesiz ajan: 307 bekçisinden çerez toplamak için (Yahoo 2-adımı).
pub(crate) fn agent_noredir() -> &'static ureq::Agent {
    static AGENT_NOREDIR: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT_NOREDIR.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(6))
            .redirects(0)
            .build()
    })
}

/// 429/503/5xx + taşıma hatalarında beklemeli tekrar (ajan şikayeti #4).
/// Her denemede istek freni alınır; tekrar beklemesi öncesi yuva bırakılır.
pub(crate) fn with_retry<F>(f: F) -> Result<ureq::Response, Box<ureq::Error>>
where
    F: FnMut() -> Result<ureq::Response, Box<ureq::Error>>,
{
    with_retry_with(throttle, f)
}

pub(crate) fn with_retry_with<'a, S, F>(
    mut acquire_slot: S,
    mut f: F,
) -> Result<ureq::Response, Box<ureq::Error>>
where
    S: FnMut() -> Slot<'a>,
    F: FnMut() -> Result<ureq::Response, Box<ureq::Error>>,
{
    let mut wait = 1u64;
    for attempt in 1..=3u32 {
        let res = {
            let _slot = acquire_slot();
            f()
        };
        match res {
            Ok(r) => return Ok(r),
            Err(e) => match *e {
                ureq::Error::Status(429 | 500 | 502 | 503, _) if attempt < 3 => {
                    std::thread::sleep(Duration::from_secs(wait));
                    wait *= 2;
                }
                ureq::Error::Transport(_) if attempt < 2 => {
                    std::thread::sleep(Duration::from_secs(1));
                }
                _ => return Err(e),
            },
        }
    }
    unreachable!("retry döngüsü ya döner ya biter")
}

pub(crate) fn get_text(url: &str) -> Option<String> {
    with_retry(|| {
        agent()
            .get(url)
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json, text/html")
            .set("Accept-Charset", "utf-8")
            .call().map_err(Box::new)
    })
    .ok()?
    .into_string()
    .ok()
}

/// Paralel istek freni (varsayılan en fazla 24 uçuşan istek, Condvar semaforu).
/// Drop olunca yalnızca izin alınmışsa yuva bırakılır (RAII, underflow imkansız).
pub(crate) const DEFAULT_MAX_CONCURRENT_REQ: usize = 24;
pub(crate) const DEFAULT_THROTTLE_WAIT: Duration = Duration::from_secs(10);

pub(crate) struct ReqSemaphore {
    active: Mutex<usize>,
    cvar: Condvar,
    limit: usize,
    wait_timeout: Duration,
}

pub(crate) struct Slot<'a> {
    sem: &'a ReqSemaphore,
    pub(crate) acquired: bool,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if !self.acquired {
            return;
        }
        let mut active = self.sem.active.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        drop(active);
        self.sem.cvar.notify_one();
    }
}

impl ReqSemaphore {
    pub(crate) fn new(limit: usize, wait_timeout: Duration) -> Self {
        Self {
            active: Mutex::new(0),
            cvar: Condvar::new(),
            limit: limit.max(1),
            wait_timeout,
        }
    }

    pub(crate) fn acquire(&self) -> Slot<'_> {
        self.acquire_with_timeout(self.wait_timeout)
    }

    pub(crate) fn acquire_with_timeout(&self, timeout: Duration) -> Slot<'_> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active < self.limit {
            *active += 1;
            return Slot {
                sem: self,
                acquired: true,
            };
        }
        let deadline = Instant::now() + timeout;
        while *active >= self.limit {
            let now = Instant::now();
            if now >= deadline {
                return Slot {
                    sem: self,
                    acquired: false,
                };
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, wait_res) = self
                .cvar
                .wait_timeout(active, remaining)
                .unwrap_or_else(|e| e.into_inner());
            active = guard;
            if *active < self.limit {
                *active += 1;
                return Slot {
                    sem: self,
                    acquired: true,
                };
            }
            if wait_res.timed_out() {
                return Slot {
                    sem: self,
                    acquired: false,
                };
            }
        }
        *active += 1;
        Slot {
            sem: self,
            acquired: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn active_count(&self) -> usize {
        *self.active.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static THROTTLE: OnceLock<ReqSemaphore> = OnceLock::new();

fn global_throttle() -> &'static ReqSemaphore {
    THROTTLE.get_or_init(|| {
        let limit = std::env::var("NORAL_MAX_CONCURRENT_REQ")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(DEFAULT_MAX_CONCURRENT_REQ);
        ReqSemaphore::new(limit, DEFAULT_THROTTLE_WAIT)
    })
}

pub(crate) fn throttle() -> Slot<'static> {
    global_throttle().acquire()
}

/// Çerez kavanozu: duvarlı uçlar (Yahoo YBV/sB, Qwant datadome, DDG kl/df)
/// ilk yanıttaki Set-Cookie'yi saklar, sonrakilere Cookie olarak ekler.
/// Sunucu tarafı HttpOnly çerezleri göremez — görebildikleri yeter.
pub(crate) static JAR: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

pub(crate) fn jar_get(url: &str) -> Option<String> {
    let host = host_of(url).to_lowercase();
    let g = JAR.lock().ok()?;
    let m = g.as_ref()?;
    // Alt alan adı da üst kavanozu kullanır (www.qwant.com ← qwant.com).
    let mut h = host.as_str();
    loop {
        if let Some(c) = m.get(h) {
            return Some(c.clone());
        }
        let i = h.find('.')?;
        h = &h[i + 1..];
    }
}

pub(crate) fn jar_put(url: &str, set_cookie: &str) {
    let host = host_of(url).to_lowercase();
    // Sadece ad=değer kısmı (bayrakları at).
    let pair = set_cookie.split(';').next().unwrap_or("").trim();
    let name = pair.split('=').next().unwrap_or("").trim();
    if pair.is_empty() || name.is_empty() || pair.len() > 800 {
        return;
    }
    if let Ok(mut g) = JAR.lock() {
        let m = g.get_or_insert_with(HashMap::new);
        // Aynı adlı eskiyi değiştir (yığında birikir yoksa).
        let cur = m.entry(host).or_default();
        let parts: Vec<&str> = cur
            .split("; ")
            .filter(|p| p.split('=').next().unwrap_or("") != name && !p.is_empty())
            .collect();
        *cur = if parts.is_empty() {
            pair.to_string()
        } else {
            format!("{}; {}", parts.join("; "), pair)
        };
    }
}

/// Kavanozlu istek kurucusu: UA + Accept + varsa Cookie (yeniden denenebilir closure'lar için).
pub(crate) fn jar_request(url: &str) -> ureq::Request {
    let r = agent()
        .get(url)
        .set("User-Agent", ua_rot())
        .set("Accept", "application/json, text/html")
        .set("Accept-Charset", "utf-8");
    match jar_get(url) {
        Some(c) => r.set("Cookie", &c),
        None => r,
    }
}

/// Yanıttaki ilk Set-Cookie'yi kavanoza at (yanıtı tüketmez).
pub(crate) fn jar_store(url: &str, resp: &ureq::Response) {
    if let Some(sc) = resp.header("set-cookie") {
        let s = sc.to_string();
        jar_put(url, &s);
    }
}
