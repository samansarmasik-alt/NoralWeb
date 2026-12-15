//! Paylaşımlı HTTP ajan havuzları, yeniden deneme, hız freni ve çerez kavanozu.

use super::host_of;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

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

pub(crate) fn agent_fast() -> &'static ureq::Agent {
    static AGENT_FAST: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT_FAST.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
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
/// Girişte istek freni: en fazla 10 paralel + mini-jitter (kendi 429'umuzu üretmeyelim).
pub(crate) fn with_retry<F>(mut f: F) -> Result<ureq::Response, Box<ureq::Error>>
where
    F: FnMut() -> Result<ureq::Response, Box<ureq::Error>>,
{
    let _slot = throttle();
    let mut wait = 1u64;
    for attempt in 1..=3u32 {
        match f() {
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

/// Paralel istek freni (en fazla 10 uçuşan istek) + mini-jitter.
/// Drop olunca yuva bırakılır (RAII).
pub(crate) static ACTIVE_REQ: AtomicUsize = AtomicUsize::new(0);

pub(crate) static REQ_SEQ: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE_REQ.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) fn throttle() -> Slot {
    let seq = REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis((seq % 7) as u64 * 25));
    let mut spins = 0;
    while ACTIVE_REQ.fetch_add(1, Ordering::SeqCst) >= 10 {
        ACTIVE_REQ.fetch_sub(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        spins += 1;
        if spins > 200 {
            break;
        }
    }
    Slot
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
