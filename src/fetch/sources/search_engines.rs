//! search_engines kaynak toplayıcıları.

use crate::research::Candidate;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use super::super::{collect_with_deadline, dec, enc, host_of, is_http_url, norm_url, strip_tags};
use super::super::http::{agent, agent_long, agent_noredir, get_text, jar_request, jar_store, ua_rot, with_retry};
use super::super::parsers::*;

/// 1) DuckDuckGo Instant Answer (resmi API).
pub(crate) fn src_ddg_ia(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://api.duckduckgo.com/?q={}&format=json&no_html=1&lang=tr-tr",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let abs = v.get("AbstractText").and_then(|x| x.as_str()).unwrap_or("");
    let abs_url = v.get("AbstractURL").and_then(|x| x.as_str()).unwrap_or("");
    let mut n = 0;
    if !abs.is_empty() && is_http_url(abs_url) {
        out.push(Candidate {
            title: v.get("Heading").and_then(|x| x.as_str()).unwrap_or(query).to_string(),
            url: abs_url.to_string(),
            snippet: abs.to_string(),
            source: "ddg-özet".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if let Some(topics) = v.get("RelatedTopics").and_then(|x| x.as_array()) {
        for t in topics.iter().take(6) {
            let (text, url) = if t.get("Topics").is_some() {
                match t.get("Topics").and_then(|x| x.as_array()).and_then(|a| a.first()) {
                    Some(f) => (
                        f.get("Text").and_then(|x| x.as_str()).unwrap_or(""),
                        f.get("FirstURL").and_then(|x| x.as_str()).unwrap_or(""),
                    ),
                    None => continue,
                }
            } else {
                (
                    t.get("Text").and_then(|x| x.as_str()).unwrap_or(""),
                    t.get("FirstURL").and_then(|x| x.as_str()).unwrap_or(""),
                )
            };
            if text.is_empty() || !is_http_url(url) {
                continue;
            }
            n += 1;
            let mut parts = text.splitn(2, " - ");
            out.push(Candidate {
                title: parts.next().unwrap_or(text).to_string(),
                url: url.to_string(),
                snippet: parts.next().unwrap_or("").to_string(),
                source: "ddg".into(),
                depth: 0,
                page: String::new(),
            });
        }
    }
    if n > 0 {
        sources.push(format!("DuckDuckGo({})", n));
    }
}

/// 21) Wiby — bağımsız küçük web indeksi (anahtarsız JSON).
pub(crate) fn src_wiby(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!("https://wiby.me/json/?q={}", enc(query))) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let arr = if let Some(a) = v.as_array() {
        a
    } else if let Some(a) = v.get("results").and_then(|x| x.as_array()) {
        a
    } else {
        return;
    };
    let mut n = 0;
    // limit artışı: Wiby 8→15
    for it in arr.iter().take(15) {
        let (url, title, snip) = (
            it.get("URL").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("Title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("Snippet").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if !is_http_url(url) {
            continue;
        }
        out.push(Candidate {
            title: if title.is_empty() { url.to_string() } else { title.to_string() },
            url: url.to_string(),
            snippet: snip.chars().take(300).collect(),
            source: "wiby".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Wiby({})", n));
    }
}

/// 21b) SearXNG havuzu — sırayla dene, ilk dolu sonuçta dur (anahtarsız).
pub(crate) const SEARXNG_INSTANCES: [&str; 6] = [
    "https://searxng.eshnetwork.space",
    "https://opnxng.com",
    "https://priv.au",
    "https://search.inetol.net",
    "https://search.rhscz.eu",
    "https://baresearch.org",
];

/// Tek sayfayı havuzda paralel gruplarla dene — ilk dolu sonuçta hemen dön.
const SEARXNG_BATCH_SIZE: usize = 6;
const SEARXNG_BATCH_DEADLINE: Duration = Duration::from_secs(7);

pub(crate) fn src_searxng_page_with_instances(
    query: &str,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
    pageno: u8,
    instances: &[&str],
) {
    let q_enc = enc(query);
    for batch in instances.chunks(SEARXNG_BATCH_SIZE) {
        let (tx, rx) = mpsc::channel::<Option<Vec<(String, String, String)>>>();
        for &inst in batch {
            let url = format!(
                "{}/search?q={}&format=json&categories=general&language=all&pageno={}&safesearch=0",
                inst.trim_end_matches('/'),
                q_enc,
                pageno
            );
            let tx = tx.clone();
            std::thread::spawn(move || {
                // with_retry yok — ölü instance'ta takılma.
                let rows = agent()
                    .get(&url)
                    .set("User-Agent", ua_rot())
                    .set("Accept", "application/json")
                    .set("Accept-Charset", "utf-8")
                    .call()
                    .ok()
                    .and_then(|resp| {
                        let ct = resp.header("content-type").unwrap_or("").to_lowercase();
                        if !ct.contains("json") {
                            return None;
                        }
                        let body = resp.into_string().ok()?;
                        let parsed = parse_searxng(&body);
                        if parsed.is_empty() { None } else { Some(parsed) }
                    });
                let _ = tx.send(rows);
            });
        }
        drop(tx);
        let deadline = Instant::now() + SEARXNG_BATCH_DEADLINE;
        let mut winner: Option<Vec<(String, String, String)>> = None;
        collect_with_deadline(rx, batch.len(), deadline, |item| {
            if let Some(rows) = item {
                winner = Some(rows);
                return false;
            }
            true
        });
        if let Some(rows) = winner {
            let mut n = 0;
            // limit artışı: SearXNG-p1 10→20
            for (ti, ur, sn) in rows.into_iter().take(20) {
                out.push(Candidate {
                    title: ti,
                    url: ur,
                    snippet: sn.chars().take(400).collect(),
                    source: "searxng".into(),
                    depth: 0,
                    page: String::new(),
                });
                n += 1;
            }
            if n > 0 {
                sources.push(format!("SearXNG({})", n));
            }
            return;
        }
    }
}

pub(crate) fn src_searxng_page(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>, pageno: u8) {
    src_searxng_page_with_instances(query, out, sources, pageno, &SEARXNG_INSTANCES);
}

/// SearXNG 1. sayfa (her aramada).
pub(crate) fn src_searxng(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_searxng_page(query, out, sources, 1);
}

/// SearXNG 2. sayfa (yalnızca derin modda).
pub(crate) fn src_searxng_p2(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_searxng_page(query, out, sources, 2);
}

/// 22) Common Crawl URL avcısı — kullanıcı adı/handle keşfi (anahtarsız, sınırsız).
///     En son taramada URL'sinde sorgu geçen sayfaları listeler.
pub(crate) const CC_INDEXES: [&str; 2] = ["CC-MAIN-2026-34", "CC-MAIN-2026-30"];

pub(crate) fn src_cc(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // En az 4 harfli alfanümerik çekirdek gerekli (yoksa her şeyi döndürür).
    let core: String = query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.chars().count() >= 4)
        .collect::<Vec<_>>()
        .join("");
    if core.chars().count() < 4 || core.chars().count() > 40 {
        return;
    }
    // Birincil + yedek index: 404/boş ("No Captures") dönerse diğerini dene.
    // (collinfo.json'daki en yeni 2 index, 2026-08'de doğrulandı.)
    let mut body = String::new();
    for idx in CC_INDEXES {
        let got = agent()
            .get(&format!(
                "https://index.commoncrawl.org/{}-index?url=*{}*&output=json&limit=25",
                idx, core
            ))
            .set("User-Agent", ua_rot())
            .call()
            .ok()
            .and_then(|r| r.into_string().ok())
            .unwrap_or_default();
        if got.is_empty() || got.contains("No Captures") {
            continue;
        }
        body = got;
        break;
    }
    if body.is_empty() || body.contains("No Captures") {
        return;
    }
    let mut n = 0;
    let mut seen_here = std::collections::HashSet::new();
    for line in body.lines().take(25) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let (url, mime, status) = (
            v.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            v.get("mime").and_then(|x| x.as_str()).unwrap_or(""),
            v.get("status").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if url.is_empty() || status != "200" || !mime.contains("html") {
            continue;
        }
        if !seen_here.insert(norm_url(url)) {
            continue;
        }
        // Başlık yok — URL'den okunabilir başlık üret (terim eşleşsin diye).
        let h = host_of(url);
        let path_tail = url
            .split("://")
            .nth(1)
            .unwrap_or(url)
            .split('/')
            .rfind(|s| !s.is_empty())
            .unwrap_or("");
        let pretty = format!(
            "{} {}",
            h.replace(['.', '-'], " "),
            path_tail.replace(['-', '_', '+'], " ")
        );
        let ts = v.get("timestamp").and_then(|x| x.as_str()).unwrap_or("");
        out.push(Candidate {
            title: pretty.chars().take(120).collect(),
            url: url.to_string(),
            snippet: format!("Common Crawl arşivi · {}", &ts[..ts.len().min(8)]),
            source: "cc".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
        // limit artışı: CC 10→15
        if n >= 15 {
            break;
        }
    }
    if n > 0 {
        sources.push(format!("CC({})", n));
    }
}

pub(crate) fn src_ddg_html_with<FHtml, FLite>(
    query: &str,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
    fetch_html: FHtml,
    fetch_lite: FLite,
) where
    FHtml: FnOnce(&str) -> Option<String>,
    FLite: FnOnce(&str) -> Option<String>,
{
    let mut n = 0;
    if let Some(body) = fetch_html(query) {
        let mut pos = 0;
        while n < 20 {
            // limit artışı: DDG-Web 10→20
            let a = match body[pos..].find("result__a") {
                Some(i) => pos + i,
                None => break,
            };
            let href_s = match body[a..].find("href=\"") {
                Some(i) => a + i + 6,
                None => {
                    pos = a + 9;
                    continue;
                }
            };
            let href_e = match body[href_s..].find('"') {
                Some(i) => href_s + i,
                None => {
                    pos = href_s;
                    continue;
                }
            };
            let mut href = body[href_s..href_e].replace("&amp;", "&");
            if let Some(u) = href.find("uddg=").map(|i| href[i + 5..].to_string()) {
                let end = u.find('&').unwrap_or(u.len());
                href = dec(&u[..end]);
            }
            // Protokolsüz DDG iç linkini gerçek http'ye çevirmeyi dene
            if href.starts_with("//") {
                href = format!("https:{}", href);
            }
            let title_s = match body[href_e..].find('>') {
                Some(i) => href_e + i + 1,
                None => {
                    pos = href_e;
                    continue;
                }
            };
            let title_e = match body[title_s..].find("</a>") {
                Some(i) => title_s + i,
                None => {
                    pos = title_s;
                    continue;
                }
            };
            let title = strip_tags(&body[title_s..title_e]);
            let block_end = body[title_e..]
                .find("result__a")
                .map(|i| title_e + i)
                .unwrap_or(body.len());
            let snippet = if let Some(s) = body[title_e..block_end].find("result__snippet") {
                let sp = title_e + s;
                if let Some(gt) = body[sp..].find('>') {
                    let ts = sp + gt + 1;
                    // sınır-güvenli: bul, sonra karakterle kısalt
                    if let Some(e) = body[ts..].find("</a>") {
                        let raw = strip_tags(&body[ts..ts + e]);
                        raw.chars().take(500).collect()
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            pos = title_e + 4;
            if title.is_empty() || !(href.starts_with("http://") || href.starts_with("https://")) {
                continue;
            }
            if href.contains("duckduckgo.com") {
                continue;
            }
            out.push(Candidate {
                title,
                url: href,
                snippet,
                source: "ddg-web".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    // html ucu challenge yediyse (n==0) lite yedeğine düş — POST form ister.
    if n == 0 {
        if let Some(lb) = fetch_lite(query) {
            for (title, href, snippet) in parse_ddg_lite(&lb) {
                out.push(Candidate {
                    title,
                    url: href,
                    snippet,
                    source: "ddg-web".into(),
                    depth: 0,
                    page: String::new(),
                });
                n += 1;
            }
        }
    }
    if n > 0 {
        sources.push(format!("DDG-Web({})", n));
    }
}

pub(crate) fn src_ddg_html(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_ddg_html_with(
        query,
        out,
        sources,
        |q| get_text(&format!("https://html.duckduckgo.com/html/?q={}", enc(q))),
        |q| {
            with_retry(|| {
                agent()
                    .post("https://lite.duckduckgo.com/lite/")
                    .set("User-Agent", ua_rot())
                    .set("Content-Type", "application/x-www-form-urlencoded")
                    .send_string(&format!("q={}", enc(q)))
                    .map_err(Box::new)
            })
            .ok()
            .and_then(|r| r.into_string().ok())
        },
    );
}

/// 27) Bing web arama (anahtarsız HTML, sayfalama yok).
pub(crate) fn src_bing(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        "https://www.bing.com/search?q={}&adlt=off&mkt=tr-TR&setlang=tr",
        enc(query)
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    if !body.contains("b_algo") {
        return;
    }
    let mut n = 0;
    // limit artışı: Bing 10→20
    for (ti, ur, sn) in parse_bing_html(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(400).collect(),
            source: "bing".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Bing({})", n));
    }
}

/// Bing 2. sayfa (derin mod): first=11&FORM=PERE — canlı doğrulandı (b_algo var).
pub(crate) fn src_bing_p2(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        "https://www.bing.com/search?q={}&adlt=off&mkt=tr-TR&setlang=tr&first=11&FORM=PERE",
        enc(query)
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    if !body.contains("b_algo") {
        return;
    }
    let mut n = 0;
    for (ti, ur, sn) in parse_bing_html(&body).into_iter().take(15) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(400).collect(),
            source: "bing".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Bing({})", n));
    }
}

/// 28) Google web arama (best-effort; duvarlı IP'de sessiz döner).
pub(crate) fn src_google_page(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>, start: u32) {
    let url = format!(
        // limit artışı: num 10→20
        "https://www.google.com/search?q={}&num=20&hl=tr&start={}",
        enc(query),
        start
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .set("Cookie", "CONSENT=YES+")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    if !body.contains("/url?q=") {
        return;
    }
    let dl = body.to_lowercase();
    if dl.contains("sorry") || dl.contains("captcha") || dl.contains("consent.google") {
        return;
    }
    let mut n = 0;
    // limit artışı: Google-ureq 10→20
    for (ti, ur, sn) in parse_google_html(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "google".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Google({})", n));
    }
}

/// Google 1. sayfa (her aramada).
pub(crate) fn src_google(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_google_page(query, out, sources, 0);
}

/// Google 2. sayfa (yalnızca derin modda).
pub(crate) fn src_google_p2(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // limit artışı: num=20 olunca 2. sayfa 20'den başlar
    src_google_page(query, out, sources, 20);
}

/// 29) Marginalia bağımsız indeks (anahtarsız JSON, tek atış).
pub(crate) fn src_marginalia(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // limit artışı: Marginalia 10→15
    let url = format!("https://api.marginalia.nu/public/search/{}?count=15", enc(query));
    let Some(body) = with_retry(|| {
        agent_long()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Marginalia 10→15
    for (ti, ur, sn) in parse_marginalia(&body).into_iter().take(15) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(400).collect(),
            source: "marginalia".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Marginalia({})", n));
    }
}

/// 37) Bing-Sosyal — aynı parse_bing_html yeniden kullanılır (sosyal sorgu).
pub(crate) fn src_bing_sosyal(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let sosyal = format!(
        "{} site:linkedin.com OR site:instagram.com OR site:facebook.com OR site:youtube.com OR site:x.com",
        query
    );
    let url = format!(
        "https://www.bing.com/search?q={}&adlt=off&mkt=tr-TR&setlang=tr",
        enc(&sosyal)
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    if !body.contains("b_algo") {
        return;
    }
    let mut n = 0;
    // BAD_EXT/host filtresi parse_bing_html içindedir — kopyala-yapıştır yok.
    // limit artışı: Bing-Sosyal 6→10
    for (ti, ur, sn) in parse_bing_html(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(400).collect(),
            source: "bing-sosyal".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Bing-Sosyal({})", n));
    }
}

/// 38) Yahoo arama (anahtarsız HTML, tarayıcı UA).
pub(crate) fn src_yahoo(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        "https://search.yahoo.com/search?p={}&vc=tr&guccounter=1",
        enc(query)
    );
    // 1. adım: 307 bekçisinden çerezleri topla (takip ETME — ara çerezler kaybolur).
    // ureq yönlendirmeyi hataya çevirir ama başlıklar okunur.
    let step1 = agent_noredir()
        .get(&url)
        .set("User-Agent", ua_rot())
        .set("Accept", "text/html")
        .call();
    match &step1 {
        Ok(r) => jar_store(&url, r),
        Err(ureq::Error::Status(_, r)) => jar_store(&url, r),
        _ => {}
    }
    // 2. adım: kavanozluyla normal çek (çerezli 200 döner).
    let Some(body) = with_retry(|| {
        jar_request(&url)
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| {
        jar_store(&url, &r);
        r.into_string().ok()
    })
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Yahoo 10→20
    for (ti, ur, sn) in parse_yahoo(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(400).collect(),
            source: "yahoo".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Yahoo({})", n));
    }
}

/// 39) Ecosia arama (anahtarsız HTML, tutmazsa sessiz).
pub(crate) fn src_ecosia(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = with_retry(|| {
        agent()
            .get(&format!("https://www.ecosia.org/search?q={}", enc(query)))
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Ecosia 8→20
    for (ti, ur, sn) in parse_ecosia(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "ecosia".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Ecosia({})", n));
    }
}

/// 40) Brave web taraması (anahtarsız HTML + gömülü JSON, API anahtarı istemez).
pub(crate) fn src_braveweb(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = with_retry(|| {
        agent()
            .get(&format!(
                "https://search.brave.com/search?q={}&source=web",
                enc(query)
            ))
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: BraveWeb 10→20
    for (ti, ur, sn) in parse_braveweb(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "braveweb".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("BraveWeb({})", n));
    }
}

/// 41) Yandex arama (anahtarsız HTML, captcha/boşsa sessiz).
pub(crate) fn src_yandex(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = with_retry(|| {
        agent()
            .get(&format!("https://yandex.com.tr/search/?text={}", enc(query)))
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Yandex 8→20
    for (ti, ur, sn) in parse_yandex(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "yandex".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Yandex({})", n));
    }
}

/// 43) Qwant arama (anahtarsız JSON, qwant header şart).
///     Qwant tek atış (kavanozlu): datadome çerezi saklanır.
pub(crate) fn qwant_once(url: &str) -> Option<String> {
    with_retry(|| {
        jar_request(url)
            .set("Accept", "application/json")
            .set("Referer", "https://www.qwant.com/")
            .set("Origin", "https://www.qwant.com/")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| {
        jar_store(url, &r);
        r.into_string().ok()
    })
}

pub(crate) fn src_qwant(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        // limit artışı: Qwant 8→20
        "https://api.qwant.com/v3/search/web?q={}&count=20&locale=tr_TR&offset=0&device=desktop&safesearch=1",
        enc(query)
    );
    // 2 atış: ilki datadome çerezini pişirir, boşsa kavanozluyla tekrar dene.
    let body = match qwant_once(&url) {
        Some(b) if !parse_qwant(&b).is_empty() => Some(b),
        _ => qwant_once(&url),
    };
    let Some(body) = body else {
        return;
    };
    let mut n = 0;
    // limit artışı: Qwant 8→20
    for (ti, ur, sn) in parse_qwant(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "qwant".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Qwant({})", n));
    }
}

/// 78) Seznam organik sonuçlar (gömülü yük, kırılgan — tutmazsa sessiz).
pub(crate) fn src_seznam(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!("https://search.seznam.cz/?q={}", enc(query))) else {
        return;
    };
    // Yapı tutmazsa sessiz dönülür.
    if !body.contains("data-search-page-payload") {
        return;
    }
    let mut n = 0;
    for (ti, ur, sn) in parse_seznam(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "seznam".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Seznam({})", n));
    }
}

/// 79) Mwmbl bağımsız indeks (sonda slash + s parametresi ŞART, ?q= 422 verir).
pub(crate) fn src_mwmbl(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!("https://api.mwmbl.org/search/?s={}", enc(query))) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_mwmbl(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "mwmbl".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Mwmbl({})", n));
    }
}
