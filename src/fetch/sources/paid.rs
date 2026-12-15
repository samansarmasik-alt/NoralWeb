//! paid kaynak toplayıcıları.

use crate::research::Candidate;
use super::super::{add_cost_usd, enc};
use super::super::http::{agent, ua_rot, validate_public_url, with_retry};

/// 5) Brave Search — exe yanı öncelikli, yedek appdata (ücretsiz anahtar).
pub(crate) fn src_brave(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(p) = anahtar_yolu("brave-key.txt") else {
        return;
    };
    let Ok(key) = std::fs::read_to_string(p) else {
        return;
    };
    let key = key.trim().to_string();
    if key.is_empty() {
        return;
    }
    let Some(body) = with_retry(|| {
        agent()
            .get(&format!(
                "https://api.search.brave.com/res/v1/web/search?q={}&count=10&text_decorations=false",
                enc(query)
            ))
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json")
            .set("Accept-Charset", "utf-8")
            .set("X-Subscription-Token", &key)
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(|r| r.as_array())
    else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(10) {
        let (ti, ur, de) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: ti.to_string(),
            url: ur.to_string(),
            snippet: de.to_string(),
            source: "brave".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Brave({})", n));
    }
}

/// Anahtar yolu: önce exe yanı, yoksa %APPDATA%/NoralWeb (OneDrive senkron derdine çare).
pub(crate) fn anahtar_yolu(dosya: &str) -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            let p = d.join(dosya);
            if p.exists() {
                return Some(p);
            }
        }
    }
    crate::nim::appdata_dir().map(|d| d.join(dosya))
}

/// Apinex anahtarı (exe yanı öncelikli, yedek appdata).
pub(crate) fn apinex_key() -> Option<String> {
    let k = std::fs::read_to_string(anahtar_yolu("apinex-key.txt")?).ok()?;
    let k = k.trim().to_string();
    if k.is_empty() {
        None
    } else {
        Some(k)
    }
}

pub(crate) fn apinex_post(path: &str, body: &serde_json::Value, fallback_usd: f64) -> Option<serde_json::Value> {
    let key = apinex_key()?;
    let body_s = serde_json::to_string(body).ok()?;
    let url = format!("https://apinex.bond{}", path);
    let txt = with_retry(|| {
        agent()
            .post(&url)
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .set("Accept-Charset", "utf-8")
            .send_string(&body_s).map_err(Box::new)
    })
    .ok()?
    .into_string()
    .ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    add_cost_usd(&v, fallback_usd);
    Some(v)
}

pub(crate) fn apinex_get(path: &str, fallback_usd: f64) -> Option<serde_json::Value> {
    let key = apinex_key()?;
    let url = format!("https://apinex.bond{}", path);
    let txt = with_retry(|| {
        agent()
            .get(&url)
            .set("Authorization", &format!("Bearer {}", key))
            .set("Accept-Charset", "utf-8")
            .call().map_err(Box::new)
    })
    .ok()?
    .into_string()
    .ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    add_cost_usd(&v, fallback_usd);
    Some(v)
}

/// 17) Apinex web arama — gerçek web indeksi (anahtarlı).
pub(crate) fn src_apinex(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(v) = apinex_post(
        "/v1/tools/web/search",
        &serde_json::json!({"query": query, "count": 10}),
        0.0002,
    ) else {
        return;
    };
    let Some(arr) = v
        .get("results")
        .and_then(|r| r.get("web"))
        .and_then(|w| w.as_array())
    else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(10) {
        let (url, title, desc) = (
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if url.is_empty() || title.is_empty() {
            continue;
        }
        let mut snip = desc.to_string();
        if let Some(ss) = it.get("snippets").and_then(|x| x.as_array()) {
            for s in ss.iter().take(2) {
                if let Some(t) = s.as_str() {
                    if !t.is_empty() {
                        if !snip.is_empty() {
                            snip.push(' ');
                        }
                        snip.push_str(t);
                    }
                }
            }
        }
        out.push(Candidate {
            title: title.to_string(),
            url: url.to_string(),
            snippet: snip.chars().take(400).collect(),
            source: "apinex".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Apinex({})", n));
    }
}

/// 18) Apinex derin araştırma — sadece Derin modda (kaynakçalı).
pub(crate) fn src_apinex_research(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(v) = apinex_post(
        "/v1/tools/web/research",
        &serde_json::json!({"query": query, "count": 5}),
        0.005,
    ) else {
        return;
    };
    let Some(o) = v.get("output") else { return };
    let brief = o.get("content").and_then(|x| x.as_str()).unwrap_or("");
    let Some(arr) = o.get("sources").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    let mut first_url = String::new();
    for it in arr.iter().take(8) {
        let (url, title) = (
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if url.is_empty() || title.is_empty() {
            continue;
        }
        if first_url.is_empty() {
            first_url = url.to_string();
        }
        let mut snip = String::new();
        if let Some(ss) = it.get("snippets").and_then(|x| x.as_array()) {
            for s in ss.iter().take(2) {
                if let Some(t) = s.as_str() {
                    if !t.is_empty() {
                        if !snip.is_empty() {
                            snip.push(' ');
                        }
                        snip.push_str(t);
                    }
                }
            }
        }
        out.push(Candidate {
            title: title.to_string(),
            url: url.to_string(),
            snippet: snip.chars().take(400).collect(),
            source: "apinex-derin".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    // AI özeti de aday olur (ilk kaynağa bağlı).
    if !brief.is_empty() && !first_url.is_empty() {
        out.push(Candidate {
            title: format!("{} — araştırma özeti", query),
            url: first_url,
            snippet: brief.chars().take(500).collect(),
            source: "apinex-derin".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("ApinexDerin({})", n));
    }
}

/// 19) Apinex Twitter/X kişi arama — kısa sorgularda (isim avı).
pub(crate) fn src_apinex_twitter(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // Uzun cümlelerde kişi aramanın anlamı yok + para yazar.
    if query.split_whitespace().count() > 5 {
        return;
    }
    let Some(v) = apinex_get(
        &format!("/v1/tools/twitter/user/search?query={}", enc(query)),
        0.0008,
    ) else {
        return;
    };
    let Some(arr) = v.get("users").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(6) {
        let (handle, name, desc, fol) = (
            it.get("screen_name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("followers_count").and_then(|x| x.as_u64()).unwrap_or(0),
        );
        let handle = if handle.is_empty() {
            it.get("username").and_then(|x| x.as_str()).unwrap_or("")
        } else {
            handle
        };
        if handle.is_empty() {
            continue;
        }
        let title = if name.is_empty() {
            format!("@{} (X)", handle)
        } else {
            format!("{} · @{} (X)", name, handle)
        };
        out.push(Candidate {
            title,
            url: format!("https://x.com/{}", handle),
            snippet: format!(
                "{} · {} takipçi",
                desc.chars().take(180).collect::<String>(),
                fol
            ),
            source: "twitter".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Twitter({})", n));
    }
}

/// Anahtarlı sağlayıcı şablonu: exa / tavily / serper / langsearch (anahtar dosyası varsa).
pub(crate) fn provider_key(service: &str) -> Option<String> {
    let file = match service {
        "exa" => "exa-key.txt",
        "tavily" => "tavily-key.txt",
        "serper" => "serper-key.txt",
        "langsearch" => "langsearch-key.txt",
        _ => return None,
    };
    let p = anahtar_yolu(file)?;
    let k = std::fs::read_to_string(p).ok()?.trim().to_string();
    if k.is_empty() {
        None
    } else {
        Some(k)
    }
}

/// 23) Exa arama (anahtarlı).
pub(crate) fn src_exa(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(key) = provider_key("exa") else {
        return;
    };
    let body_s = serde_json::json!({"query": query, "numResults": 10}).to_string();
    let Some(txt) = with_retry(|| {
        agent()
            .post("https://api.exa.ai/search")
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .set("Accept-Charset", "utf-8")
            .send_string(&body_s).map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return;
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(10) {
        let (ti, ur, tx) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("text").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: ti.to_string(),
            url: ur.to_string(),
            snippet: tx.chars().take(350).collect(),
            source: "exa".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Exa({})", n));
    }
}

/// 24) Tavily arama (anahtarlı).
pub(crate) fn src_tavily(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(key) = provider_key("tavily") else {
        return;
    };
    let body_s = serde_json::json!({"query": query, "max_results": 10, "include_answer": false}).to_string();
    let Some(txt) = with_retry(|| {
        agent()
            .post("https://api.tavily.com/search")
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .set("Accept-Charset", "utf-8")
            .send_string(&body_s).map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return;
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(10) {
        let (ti, ur, tx) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("content").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: ti.to_string(),
            url: ur.to_string(),
            snippet: tx.chars().take(350).collect(),
            source: "tavily".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Tavily({})", n));
    }
}

/// 25) Serper (Google) arama (anahtarlı).
pub(crate) fn src_serper(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(key) = provider_key("serper") else {
        return;
    };
    let body_s = serde_json::json!({"q": query, "num": 10}).to_string();
    let Some(txt) = with_retry(|| {
        agent()
            .post("https://google.serper.dev/search")
            .set("X-API-KEY", &key)
            .set("Content-Type", "application/json")
            .set("Accept-Charset", "utf-8")
            .send_string(&body_s).map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return;
    };
    let Some(arr) = v.get("organic").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(10) {
        let (ti, ur, tx) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("link").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("snippet").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: ti.to_string(),
            url: ur.to_string(),
            snippet: tx.chars().take(350).collect(),
            source: "serper".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Serper({})", n));
    }
}

/// 26) LangSearch web arama (anahtarlı).
pub(crate) fn src_langsearch(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(key) = provider_key("langsearch") else {
        return;
    };
    // limit artışı: LangSearch 10→20
    let body_s = serde_json::json!({"query": query, "count": 20}).to_string();
    let Some(txt) = with_retry(|| {
        agent()
            .post("https://api.langsearch.com/v1/web-search")
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .set("Accept-Charset", "utf-8")
            .send_string(&body_s).map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return;
    };
    let Some(arr) = v
        .get("data")
        .and_then(|d| d.get("webPages"))
        .and_then(|w| w.get("value"))
        .and_then(|x| x.as_array())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: LangSearch 10→20
    for it in arr.iter().take(20) {
        let (ti, ur, tx) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("snippet").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: ti.to_string(),
            url: ur.to_string(),
            snippet: tx.chars().take(350).collect(),
            source: "langsearch".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("LangSearch({})", n));
    }
}

/// Apinex ile sayfa içeriği (bot duvarlı siteler için yedek — ajan şikayeti #1).
/// Maliyet $0.00005/sayfa, sayaça işlenir.
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
pub fn apinex_contents(url: &str) -> Option<(String, String)> {
    if validate_public_url(url).is_err() {
        return None;
    }
    let v = apinex_post(
        "/v1/tools/web/contents",
        &serde_json::json!({"urls": [url]}),
        0.00005,
    )?;
    let r = v.get("results")?.as_array()?.first()?;
    let title = r.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let md = r.get("markdown").and_then(|x| x.as_str()).unwrap_or("");
    if md.is_empty() {
        return None;
    }
    Some((title, md.chars().take(3000).collect()))
}
