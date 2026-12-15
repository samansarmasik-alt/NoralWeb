//! Canlı aday toplayıcı — API anahtarsız, resmi uçlar + derin tarama.
//!
//! 1. halka (arama): DDG Instant Answer, Wikipedia (opensearch + fulltext),
//!    GitHub repo arama, Brave (exe yanında brave-key.txt varsa), DDG HTML (yedek).
//! 2. halka (derin): ilk halkanın sayfaları çekilir, sayfa metni adaya işlenir,
//!    sayfadaki dış linkler yeni aday olur (kaynak: "derin").
//!
//! Not: DDG/Ecosia/Mojeek HTML taraması bot engeline takılıyor; o yüzden
//! resmi JSON API'ler birincil kaynaktır.

mod http;
mod page;
mod parsers;
mod sources;
#[cfg(test)]
mod tests;

use crate::research::Candidate;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[allow(unused_imports)] // Desktop (src/main.rs) tarafından kullanılır.
pub use http::validate_public_url;
#[allow(unused_imports)] // PageData ve apinex_contents desktop (src/main.rs) tarafından kullanılır.
pub use page::{fetch_page, PageData};
#[allow(unused_imports)] // Desktop (src/main.rs) tarafından kullanılır.
pub use sources::paid::apinex_contents;

use sources::*;

/// Apinex harcaması (mikro-dolar, arama başına sıfırlanır).
static API_COST_MICRO: AtomicU64 = AtomicU64::new(0);

fn add_cost_usd(v: &serde_json::Value, fallback: f64) {
    let usd = v
        .get("usage")
        .and_then(|u| u.get("cost_usd"))
        .and_then(|c| c.as_f64())
        .unwrap_or(fallback);
    API_COST_MICRO.fetch_add((usd * 1_000_000.0) as u64, Ordering::Relaxed);
}

/// Arama sonunda çağrılır: biriken maliyeti alır ve sıfırlar.
pub fn take_cost_usd() -> f64 {
    API_COST_MICRO.swap(0, Ordering::SeqCst) as f64 / 1_000_000.0
}

/// En küçük percent-encode (sorgu için yeterli).
pub fn enc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else if b == b' ' {
            o.push('+');
        } else {
            o.push_str(&format!("%{:02X}", b));
        }
    }
    o
}

fn dec(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                o.push((h * 16 + l) as char);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            o.push(' ');
        } else {
            o.push(b[i] as char);
        }
        i += 1;
    }
    o
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// `<tag ...>...</tag>` bloklarını at — büyük/küçük harf duyarsız, byte-güvenli.
/// (to_lowercase ile indekslemek Türkçe karakterde patlar, o yüzden elle tara.)
/// Bayt-düzeyinde etiket eşleşmesi — dilimleme yok, asla panik yapmaz.
fn tag_at(bytes: &[u8], pos: usize, tag: &str) -> bool {
    let t = tag.as_bytes();
    pos + t.len() <= bytes.len() && bytes[pos..pos + t.len()].eq_ignore_ascii_case(t)
}

fn cut_blocks(html: &str, tag: &str) -> String {
    let bytes = html.as_bytes();
    let n = bytes.len();
    let tl = tag.len();
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    while i < n {
        let is_open = i + 1 + tl <= n
            && bytes[i] == b'<'
            && bytes[i + 1] != b'/'
            && tag_at(bytes, i + 1, tag)
            && (i + 1 + tl >= n || !bytes[i + 1 + tl].is_ascii_alphanumeric());
        if is_open {
            // kapanışı ara
            let mut j = i + 1 + tl;
            let mut end = n;
            while j + 3 + tl <= n {
                if bytes[j] == b'<'
                    && bytes[j + 1] == b'/'
                    && tag_at(bytes, j + 2, tag)
                    && (j + 2 + tl >= n || !bytes[j + 2 + tl].is_ascii_alphanumeric())
                {
                    let mut k = j + 2 + tl;
                    while k < n && bytes[k] != b'>' {
                        k += 1;
                    }
                    end = (k + 1).min(n);
                    break;
                }
                j += 1;
            }
            i = end;
            out.push(' ');
        } else {
            let ch = html[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8().max(1);
        }
    }
    out
}

fn strip_tags(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                o.push(' ');
            }
            _ if !in_tag => {
                if ch.is_whitespace() {
                    o.push(' ');
                } else if !ch.is_control() {
                    o.push(ch);
                }
            }
            _ => {}
        }
    }
    let mut o: String = o.split_whitespace().collect::<Vec<_>>().join(" ");
    for (a, b) in [
        ("&amp;", "&"),
        ("&quot;", "\""),
        ("&#x27;", "'"),
        ("&#39;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
    ] {
        o = o.replace(a, b);
    }
    o.trim().to_string()
}

fn host_of(url: &str) -> String {
    let u = url.split("://").nth(1).unwrap_or(url);
    u.split('/').next().unwrap_or(u).to_lowercase()
}

fn norm_url(url: &str) -> String {
    let mut u = url.trim().to_lowercase();
    while u.ends_with('/') {
        u.pop();
    }
    u
}

/// Validates that a URL is a well-formed `http://` or `https://` URL with a
/// non-empty host and no ASCII control characters, returning the normalized URL.
#[allow(dead_code)] // CLI (cli/src/main.rs) tarafından kullanılır.
pub fn validate_http_url(raw: &str) -> Result<String, &'static str> {
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("URL contains control characters");
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL is empty");
    }
    let rest = if trimmed.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        &trimmed[8..]
    } else if trimmed.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        &trimmed[7..]
    } else {
        return Err("only http and https URLs are allowed");
    };
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') {
        return Err("URL must have a non-empty host");
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "invalid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("only http and https URLs are allowed");
    }
    match parsed.host_str() {
        Some(h) if !h.is_empty() => Ok(parsed.into()),
        _ => Err("URL must have a non-empty host"),
    }
}

/// Yalnızca geçerli http:// veya https:// URL'lerini kabul eder (kontrol karakterleri ve güvensiz şemalar reddedilir).
pub fn is_http_url(u: &str) -> bool {
    validate_http_url(u).is_ok()
}

/// Aday listesinden http(s) olmayan URL'leri eler ve aynı URL'leri tekiller.
pub(crate) fn filter_and_dedup_candidates(
    out: &mut Vec<Candidate>,
) -> std::collections::HashSet<String> {
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| is_http_url(&c.url) && seen.insert(norm_url(&c.url)));
    seen
}

/// Aşama zaman sınırları — yavaş/asılı kaynaklar aramayı kilitlemesin.
const PHASE1_DEADLINE: Duration = Duration::from_secs(8);
const PHASE2_APINEX_DEADLINE: Duration = Duration::from_secs(6);
const RING2_DEADLINE: Duration = Duration::from_secs(6);

type SourceFn = fn(&str, &mut Vec<Candidate>, &mut Vec<String>);

/// Kanaldan en fazla `expected` sonucu `deadline` dolana kadar toplar.
/// `on_item` false dönerse toplamayı erken keser. Geciken thread'ler kanal
/// düştüğünde paniklemeden çıkar.
pub(crate) fn collect_with_deadline<T>(
    rx: mpsc::Receiver<T>,
    expected: usize,
    deadline: Instant,
    mut on_item: impl FnMut(T) -> bool,
) {
    for _ in 0..expected {
        let now = Instant::now();
        let item = if let Some(rem) = deadline.checked_duration_since(now) {
            match rx.recv_timeout(rem) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
            }
        } else {
            match rx.try_recv() {
                Ok(v) => v,
                Err(_) => break,
            }
        };
        if !on_item(item) {
            break;
        }
    }
}

fn spawn_source_jobs(
    query: &str,
    fns: &[SourceFn],
    tx: &mpsc::Sender<(Vec<Candidate>, Vec<String>)>,
) -> usize {
    for &f in fns {
        let qq = query.to_string();
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut o = Vec::new();
            let mut s = Vec::new();
            f(&qq, &mut o, &mut s);
            let _ = tx.send((o, s));
        });
    }
    fns.len()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_search_pipeline(
    query: &str,
    deep: bool,
    apx: u8,
    has_apx: bool,
    phase1_fns: &[SourceFn],
    apinex_fns: &[SourceFn],
    page_fetcher: fn(&str) -> Option<PageData>,
    phase1_deadline: Duration,
    phase2_deadline: Duration,
    ring2_deadline: Duration,
) -> (Vec<Candidate>, Vec<String>, Vec<String>, f64) {
    // 1. faz: ücretsiz kaynaklar (hep paralel, zaman sınırlı).
    // apx == 2 ise Apinex 2. faz işleri 1. faz ile birlikte paralel başlar.
    let (tx, rx) = mpsc::channel::<(Vec<Candidate>, Vec<String>)>();
    let mut expected = spawn_source_jobs(query, phase1_fns, &tx);
    if has_apx && apx == 2 {
        expected += spawn_source_jobs(query, apinex_fns, &tx);
    }
    drop(tx);

    let mut out: Vec<Candidate> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    collect_with_deadline(rx, expected, Instant::now() + phase1_deadline, |(mut o, mut s)| {
        out.append(&mut o);
        sources.append(&mut s);
        true
    });

    // 2. faz: apx == 1 (zayıfken <10 aday) — 1. faz biter bitmez veya zaman aşımında kontrol edilir.
    if has_apx && apx == 1 && out.len() < 10 && !apinex_fns.is_empty() {
        let (ptx, prx) = mpsc::channel::<(Vec<Candidate>, Vec<String>)>();
        let p_expected = spawn_source_jobs(query, apinex_fns, &ptx);
        drop(ptx);
        collect_with_deadline(prx, p_expected, Instant::now() + phase2_deadline, |(mut o, mut s)| {
            out.append(&mut o);
            sources.append(&mut s);
            true
        });
    }

    // Suskun kaynaklar (UI'da gri görünür).
    // Google-H: gizli hasat yedeği (main.rs rank öncesi ekler).
    const BEKLENEN: [&str; 80] = [
        "DuckDuckGo", "Wikipedia-tr", "Wikipedia-en", "WikiTam-tr", "WikiTam-en",
        "Wikidata", "DBpedia", "GitHub", "Stack", "SO-kullanıcı", "HN", "Akademik", "npm",
        "crates", "arXiv", "DDG-Web", "Wiby", "SearXNG", "CC", "Exa", "Tavily", "LangSearch",
        "Bing", "Google", "Google-H", "Marginalia", "GNews", "YouTube", "SemScholar", "Crossref",
        "ORCID", "GDELT", "OpenLib", "Bing-Sosyal",
        "Yahoo", "Ecosia", "BraveWeb", "Yandex", "Qwant", "Reddit",
        "WikiAra-tr", "WikiAra-en", "Deezer", "Nominatim", "Yandex-H", "Ecosia-H",
        "GBooks", "EuroPMC", "GitLab", "DockerHub", "HuggingFace",
        "Codeberg", "Maven", "RubyGems", "Packagist", "Hex", "iTunes",
        "PubMed", "NuGet", "PubDev", "MusicBrainz", "TVMaze", "Dailymotion", "PeerTube",
        "Dictionary", "Commons", "Fandom", "IntArchive", "Medium", "Substack", "CoinGecko",
        "Odysee", "Mixcloud", "Radio", "Gutendex", "Seznam", "Mwmbl",
        "Qwant-H", "Startpage-H", "Mojeek-H",
    ];
    let mut silent: Vec<String> = Vec::new();
    for b in BEKLENEN {
        if !sources.iter().any(|s| s.starts_with(b)) {
            silent.push(b.to_string());
        }
    }
    // Brave anahtarsızsa suskun sayılır (API etiketi "Brave(" — BraveWeb'e dokunmaz).
    if !sources.iter().any(|s| s.starts_with("Brave(")) {
        silent.push("Brave(anahtar yok)".to_string());
    }
    // Mastodon/Bluesky/Twitter/Apinex/Serper suskunları da ekle.
    for b in ["Mastodon", "Bluesky", "Twitter", "Apinex", "ApinexDerin", "Serper"] {
        if !sources.iter().any(|s| s.starts_with(b)) {
            silent.push(b.to_string());
        }
    }

    // Yalnızca geçerli http/https URL'leri kalsın ve tekille: aynı URL bir kez.
    let mut seen = filter_and_dedup_candidates(&mut out);

    // 2. halka: akıllı tohum — önce yüksek sinyalli kaynaklar, alaka kapılı, zaman sınırlı.
    if deep && !out.is_empty() {
        fn seed_rank(c: &Candidate) -> u8 {
            match c.source.as_str() {
                "github" => 0,
                "wikidata" => 1,
                "stack" => 2,
                "brave" => 3,
                "ddg-özet" => 4,
                "ddg-web" => 5,
                "hackernews" => 6,
                "mastodon" => 7,
                "bluesky" => 7,
                "wikipedia" => 8,
                "ddg" => 9,
                _ => 10,
            }
        }
        let mut idx: Vec<usize> = (0..out.len()).collect();
        idx.sort_by_key(|&i| seed_rank(&out[i]));
        let seeds: Vec<String> = idx
            .into_iter()
            .filter(|&i| overlap(query, &out[i].title, &out[i].snippet) >= 0.34)
            .take(8)
            .map(|i| out[i].url.clone())
            .collect();
        let seed_count = seeds.len();
        let (rtx, rrx) = mpsc::channel::<(String, Option<PageData>)>();
        for url in seeds {
            let rtx = rtx.clone();
            std::thread::spawn(move || {
                let page = page_fetcher(&url);
                let _ = rtx.send((url, page));
            });
        }
        drop(rtx);
        let mut ring2: Vec<Candidate> = Vec::new();
        collect_with_deadline(rrx, seed_count, Instant::now() + ring2_deadline, |(url, page)| {
            let Some(p) = page else {
                return true;
            };
            // sayfa metnini tohum adaya işle
            if let Some(seed) = out.iter_mut().find(|c| c.url == url) {
                if !p.title.is_empty() && seed.title.len() < 8 {
                    seed.title = p.title.clone();
                }
                seed.page = p.text.clone();
            }
            for (anchor, link) in p.links.into_iter().take(8) {
                if !is_http_url(&link) {
                    continue;
                }
                let nu = norm_url(&link);
                if seen.contains(&nu) {
                    continue;
                }
                seen.insert(nu);
                ring2.push(Candidate {
                    title: anchor.clone(),
                    url: link,
                    snippet: format!("Bağlantı metni: {}", anchor),
                    source: "derin".into(),
                    depth: 1,
                    page: String::new(),
                });
                // derin halka cap artışı: 24→32 (tohum sayısı değişmedi)
                if ring2.len() >= 32 {
                    break;
                }
            }
            ring2.len() < 32
        });
        if !ring2.is_empty() {
            sources.push(format!("DerinHalka(+{})", ring2.len()));
            out.extend(ring2);
        }
    }

    (out, sources, silent, take_cost_usd())
}

/// Ana giriş: deep=true ise 2. halka taraması da yapılır.
/// 1. halka kaynakları paralel çalışır ve aşama zaman sınırlarıyla toplanır.
pub fn live_search(query: &str, deep: bool, apx: u8) -> (Vec<Candidate>, Vec<String>, Vec<String>, f64) {
    let mut phase1: Vec<SourceFn> = vec![
        src_ddg_ia,
        src_wiki_os,
        src_wiki_combined,
        src_wikidata,
        src_dbpedia,
        src_github,
        src_stack,
        src_so_users,
        src_hn,
        src_openalex,
        src_npm,
        src_crates,
        src_arxiv,
        src_mastodon,
        src_bsky,
        src_brave,
        src_wiby,
        src_searxng,
        src_cc,
        src_exa,
        src_tavily,
        src_serper,
        src_langsearch,
        src_ddg_html,
        src_bing,
        src_google,
        src_marginalia,
        src_gnews,
        src_youtube,
        src_semscholar,
        src_crossref,
        src_orcid,
        src_gdelt,
        src_openlib,
        src_bing_sosyal,
        src_yahoo,
        src_ecosia,
        src_braveweb,
        src_yandex,
        src_qwant,
        src_reddit,
        src_deezer,
        src_nominatim,
        src_gbooks,
        src_europepmc,
        src_gitlab,
        src_dockerhub,
        src_huggingface,
        src_codeberg,
        src_maven,
        src_rubygems,
        src_packagist,
        src_hex,
        src_itunes,
        src_pubmed,
        src_nuget,
        src_pubdev,
        src_musicbrainz,
        src_tvmaze,
        src_dailymotion,
        src_peertube,
        src_dictionary,
        src_commons,
        src_fandom,
        src_intarchive,
        src_medium,
        src_substack,
        src_coingecko,
        src_odysee,
        src_mixcloud,
        src_radio,
        src_gutendex,
        src_seznam,
        src_mwmbl,
    ];
    // Derin modda SearXNG/Google/Bing 2. sayfalar da paralel koşar.
    if deep {
        phase1.push(src_searxng_p2);
        phase1.push(src_google_p2);
        phase1.push(src_bing_p2);
    }
    let mut apinex: Vec<SourceFn> =
        vec![src_apinex, src_apinex_twitter];
    if deep {
        apinex.push(src_apinex_research);
    }
    run_search_pipeline(
        query,
        deep,
        apx,
        apinex_key().is_some(),
        &phase1,
        &apinex,
        fetch_page,
        PHASE1_DEADLINE,
        PHASE2_APINEX_DEADLINE,
        RING2_DEADLINE,
    )
}

/// Sorgu terimlerinin başlık+a açıklamada bulunma oranı (derin tohum kapısı).
fn overlap(query: &str, title: &str, snippet: &str) -> f64 {
    // Körüksüz katlamalı (typo/körüklü Türkçe derin kapıdan geçsin).
    let terms: Vec<String> = crate::research::fold_tr(query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.chars().count() > 2)
        .map(|s| s.to_string())
        .collect();
    if terms.is_empty() {
        return 0.0;
    }
    let hay = format!(
        "{} {}",
        crate::research::fold_tr(title),
        crate::research::fold_tr(snippet)
    );
    // tam sorgu geçiyorsa direkt 1.0
    if hay.contains(&crate::research::fold_tr(query)) {
        return 1.0;
    }
    terms.iter().filter(|t| hay.contains(t.as_str())).count() as f64 / terms.len() as f64
}
