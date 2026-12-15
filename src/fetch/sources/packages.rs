//! packages kaynak toplayıcıları.

use crate::research::Candidate;
use std::sync::OnceLock;
use super::super::{enc, strip_tags};
use super::super::http::{agent, get_text, ua_rot, with_retry};
use super::super::parsers::*;

/// 4) GitHub repo + kullanıcı arama (anahtarsız, dakikada 10 istek).
///    Hiçbir şey bulunamazsa bitişik yazımı da dener (HasanHaydarHizli gibi).
pub(crate) fn src_github_with_base(
    query: &str,
    api_base: &str,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) {
    fn gh_get(url: &str) -> Option<serde_json::Value> {
        with_retry(|| {
            agent()
                .get(url)
                .set("User-Agent", ua_rot())
                .set("Accept", "application/vnd.github+json")
                .set("Accept-Charset", "utf-8")
                .call().map_err(Box::new)
        })
        .ok()
        .and_then(|r| r.into_string().ok())
        .and_then(|b| serde_json::from_str(&b).ok())
    }
    fn harvest_repos(v: &serde_json::Value, out: &mut Vec<Candidate>, cap: usize) -> usize {
        let mut n = 0;
        if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
            for it in arr.iter().take(cap) {
                let (name, url, desc, stars) = (
                    it.get("full_name").and_then(|x| x.as_str()).unwrap_or(""),
                    it.get("html_url").and_then(|x| x.as_str()).unwrap_or(""),
                    it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
                    it.get("stargazers_count").and_then(|x| x.as_u64()).unwrap_or(0),
                );
                if name.is_empty() || url.is_empty() {
                    continue;
                }
                out.push(Candidate {
                    title: name.to_string(),
                    url: url.to_string(),
                    snippet: if desc.is_empty() {
                        format!("GitHub reposu · ★ {}", stars)
                    } else {
                        format!("{} · ★ {}", desc, stars)
                    },
                    source: "github".into(),
                    depth: 0,
                    page: String::new(),
                });
                n += 1;
            }
        }
        n
    }
    fn harvest_users(v: &serde_json::Value, out: &mut Vec<Candidate>, cap: usize) -> usize {
        let mut n = 0;
        if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
            for it in arr.iter().take(cap) {
                let (login, url) = (
                    it.get("login").and_then(|x| x.as_str()).unwrap_or(""),
                    it.get("html_url").and_then(|x| x.as_str()).unwrap_or(""),
                );
                if login.is_empty() || url.is_empty() {
                    continue;
                }
                out.push(Candidate {
                    title: format!("{} (GitHub profili)", login),
                    url: url.to_string(),
                    snippet: "GitHub kullanıcı profili".to_string(),
                    source: "github".into(),
                    depth: 0,
                    page: String::new(),
                });
                n += 1;
            }
        }
        n
    }
    let mut n = 0;
    let q1 = enc(query);
    let base = api_base.trim_end_matches('/');
    let repos_url = format!("{}/search/repositories?q={}&per_page=5", base, q1);
    let users_url = format!("{}/search/users?q={}&per_page=5", base, q1);
    let (repos_val, users_val) = std::thread::scope(|s| {
        let r = s.spawn(|| gh_get(&repos_url));
        let u = s.spawn(|| gh_get(&users_url));
        (r.join().ok().flatten(), u.join().ok().flatten())
    });
    if let Some(v) = repos_val {
        n += harvest_repos(&v, out, 5);
    }
    if let Some(v) = users_val {
        n += harvest_users(&v, out, 5);
    }
    // Sıfır çekildiyse bitişik yazımı dene (kullanıcı adları için).
    if n == 0 {
        let squished: String = query.chars().filter(|c| c.is_alphanumeric()).collect();
        if squished.chars().count() >= 3 {
            let q2 = enc(&squished);
            if let Some(v) = gh_get(&format!("{}/search/users?q={}&per_page=3", base, q2)) {
                n += harvest_users(&v, out, 3);
            }
        }
    }
    if n > 0 {
        sources.push(format!("GitHub({})", n));
    }
}

pub(crate) fn src_github(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_github_with_base(query, "https://api.github.com", out, sources);
}

/// 8) StackOverflow — teknik sorularda altın değerinde.
pub(crate) fn src_stack(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://api.stackexchange.com/2.3/search/advanced?order=desc&sort=relevance&q={}&site=stackoverflow&pagesize=6",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("items").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(6) {
        let (ti, ur, sc, an) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("link").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("score").and_then(|x| x.as_i64()).unwrap_or(0),
            it.get("answer_count").and_then(|x| x.as_i64()).unwrap_or(0),
        );
        if ti.is_empty() || ur.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: strip_tags(ti),
            url: ur.to_string(),
            snippet: format!("StackOverflow · ▲{} · {} yanıt", sc, an),
            source: "stack".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Stack({})", n));
    }
}

/// 9) Hacker News (Algolia) — teknoloji gündemi.
pub(crate) fn src_hn(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://hn.algolia.com/api/v1/search?query={}&tags=story",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("hits").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(6) {
        let (ti, pts, com, oid) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("points").and_then(|x| x.as_i64()).unwrap_or(0),
            it.get("num_comments").and_then(|x| x.as_i64()).unwrap_or(0),
            it.get("objectID").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() {
            continue;
        }
        let url = it
            .get("url")
            .and_then(|x| x.as_str())
            .filter(|u| !u.is_empty())
            .map(|u| u.to_string())
            .unwrap_or_else(|| format!("https://news.ycombinator.com/item?id={}", oid));
        out.push(Candidate {
            title: ti.to_string(),
            url,
            snippet: format!("Hacker News · ▲{} · {} yorum", pts, com),
            source: "hackernews".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("HN({})", n));
    }
}

/// 11) npm paketleri.
pub(crate) fn src_npm(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: npm 5→8
        "https://registry.npmjs.org/-/v1/search?text={}&size=8",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("objects").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    // limit artışı: npm 5→8
    for it in arr.iter().take(8) {
        let Some(p) = it.get("package") else { continue };
        let (name, ver, desc) = (
            p.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            p.get("version").and_then(|x| x.as_str()).unwrap_or(""),
            p.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if name.is_empty() {
            continue;
        }
        let url = p
            .get("links")
            .and_then(|l| l.get("npm"))
            .and_then(|x| x.as_str())
            .map(|u| u.to_string())
            .unwrap_or_else(|| format!("https://www.npmjs.com/package/{}", name));
        out.push(Candidate {
            title: format!("{} {}", name, ver),
            url,
            snippet: if desc.is_empty() {
                "npm paketi".to_string()
            } else {
                desc.to_string()
            },
            source: "npm".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("npm({})", n));
    }
}

/// 12) crates.io (Rust paketleri).
pub(crate) fn src_crates(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: crates 5→8
        "https://crates.io/api/v1/crates?q={}&per_page=8",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("crates").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    // limit artışı: crates 5→8
    for it in arr.iter().take(8) {
        let (name, desc, dl) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("downloads").and_then(|x| x.as_u64()).unwrap_or(0),
        );
        if name.is_empty() {
            continue;
        }
        let url = it
            .get("repository")
            .and_then(|x| x.as_str())
            .filter(|u| u.starts_with("http"))
            .map(|u| u.to_string())
            .unwrap_or_else(|| format!("https://crates.io/crates/{}", name));
        out.push(Candidate {
            title: format!("{} (crate)", name),
            url,
            snippet: format!(
                "{} · {} indirme",
                if desc.is_empty() { "Rust paketi" } else { desc },
                dl
            ),
            source: "crates".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("crates({})", n));
    }
}

/// 16) StackOverflow kullanıcı arama.
pub(crate) fn src_so_users(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://api.stackexchange.com/2.3/users?inname={}&site=stackoverflow&pagesize=5",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("items").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(5) {
        let (name, link, rep) = (
            it.get("display_name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("link").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("reputation").and_then(|x| x.as_i64()).unwrap_or(0),
        );
        if name.is_empty() || link.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: format!("{} (StackOverflow)", name),
            url: link.to_string(),
            snippet: format!("StackOverflow profili · {} repütasyon", rep),
            source: "stack".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("SO-kullanıcı({})", n));
    }
}

/// 51) GitLab (anahtarsız JSON).
pub(crate) fn src_gitlab(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://gitlab.com/api/v4/projects?search={}&per_page=8",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_gitlab(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "gitlab".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("GitLab({})", n));
    }
}

/// 52) Docker Hub (anahtarsız JSON).
pub(crate) fn src_dockerhub(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://hub.docker.com/v2/search/repositories/?query={}&page_size=8",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_dockerhub(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "dockerhub".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("DockerHub({})", n));
    }
}

/// 53) Hugging Face model + veri seti (iki istek tek fns, anahtarsız).
pub(crate) fn src_huggingface(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let mut n = 0;
    if let Some(body) = get_text(&format!(
        "https://huggingface.co/api/models?search={}&limit=5",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_hf(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "huggingface".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if let Some(body) = get_text(&format!(
        "https://huggingface.co/api/datasets?search={}&limit=5",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_hf(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "huggingface".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if n > 0 {
        sources.push(format!("HuggingFace({})", n));
    }
}

/// 54) Codeberg (anahtarsız JSON).
pub(crate) fn src_codeberg(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://codeberg.org/api/v1/repos/search?q={}&limit=8",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_codeberg(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "codeberg".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Codeberg({})", n));
    }
}

/// 55) Maven (anahtarsız JSON).
pub(crate) fn src_maven(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://search.maven.org/solrsearch/select?q={}&rows=8&wt=json",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_maven(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "maven".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Maven({})", n));
    }
}

/// 56) RubyGems (anahtarsız JSON).
pub(crate) fn src_rubygems(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://rubygems.org/api/v1/search.json?query={}",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_rubygems(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "rubygems".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("RubyGems({})", n));
    }
}

/// 57) Packagist (anahtarsız JSON).
pub(crate) fn src_packagist(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://packagist.org/search.json?q={}&per_page=8",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_packagist(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "packagist".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Packagist({})", n));
    }
}

/// 58) Hex (anahtarsız JSON).
pub(crate) fn src_hex(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://hex.pm/api/packages?search={}",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_hex(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "hex".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Hex({})", n));
    }
}

/// NuGet sorgu uç noktası önbelleği (süreç ömründe en fazla bir kez index.json okunur).
static NUGET_QUERY_URL: OnceLock<String> = OnceLock::new();

pub(crate) fn src_nuget_with_cache(
    query: &str,
    index_url: &str,
    cache: &OnceLock<String>,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) {
    // Sorgu adresini süreç boyunca bir kez çöz, bulunamazsa yedek adrese düş.
    let adres = cache.get_or_init(|| {
        get_text(index_url)
            .and_then(|b| parse_nuget_index(&b))
            .unwrap_or_else(|| "https://azuresearch-usnc.nuget.org/query".to_string())
    });
    let Some(body) = get_text(&format!("{}?q={}&take=8", adres.trim_end_matches('/'), enc(query)))
    else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_nuget(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "nuget".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("NuGet({})", n));
    }
}

/// 61) NuGet — önbellekli index→sorgu, anahtarsız.
pub(crate) fn src_nuget(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_nuget_with_cache(
        query,
        "https://api.nuget.org/v3/index.json",
        &NUGET_QUERY_URL,
        out,
        sources,
    );
}

/// 62) PubDev — 2 aşamalı (arama→en fazla 5 paralel detay), anahtarsız.
pub(crate) fn src_pubdev_with_base(
    query: &str,
    base: &str,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) {
    let base = base.trim_end_matches('/');
    let Some(body) = get_text(&format!("{}/api/search?q={}", base, enc(query))) else {
        return;
    };
    let paketler: Vec<String> = parse_pubdev_search(&body).into_iter().take(5).collect();
    if paketler.is_empty() {
        return;
    }
    let details: Vec<(String, Option<String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = paketler
            .iter()
            .map(|paket| {
                let url = format!("{}/api/packages/{}", base, paket);
                s.spawn(move || (paket.clone(), get_text(&url)))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect()
    });
    let mut n = 0;
    for (paket, maybe_dbody) in details {
        let Some(dbody) = maybe_dbody else {
            continue;
        };
        let (surum, acik) = parse_pubdev_detail(&dbody);
        out.push(Candidate {
            title: if surum.trim().is_empty() {
                paket.clone()
            } else {
                format!("{} {}", paket, surum)
            },
            url: format!("https://pub.dev/packages/{}", paket),
            snippet: if acik.trim().is_empty() {
                "PubDev paketi".to_string()
            } else {
                acik.chars().take(300).collect()
            },
            source: "pubdev".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("PubDev({})", n));
    }
}

pub(crate) fn src_pubdev(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_pubdev_with_base(query, "https://pub.dev", out, sources);
}

/// 73) CoinGecko para araması (tek atış, kota dostu — retry yok).
pub(crate) fn src_coingecko(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!("https://api.coingecko.com/api/v3/search?query={}", enc(query));
    // Tek deneme — kota çabuk tükenir, tekrar denenmez.
    let Some(body) = agent()
        .get(&url)
        .set("User-Agent", ua_rot())
        .set("Accept", "application/json")
        .call()
        .ok()
        .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_coingecko(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "coingecko".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("CoinGecko({})", n));
    }
}
