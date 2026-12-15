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

const SKIP_BLOCKS: [&str; 5] = ["script", "style", "nav", "footer", "header"];

/// 7 temel HTML entity'sini tek geçişte bayt düzeyinde çöz (tahsisatsız).
fn decode_entity(b: &[u8]) -> Option<(char, usize)> {
    if b.starts_with(b"&amp;") {
        Some(('&', 5))
    } else if b.starts_with(b"&quot;") {
        Some(('"', 6))
    } else if b.starts_with(b"&#x27;") {
        Some(('\'', 6))
    } else if b.starts_with(b"&#39;") {
        Some(('\'', 5))
    } else if b.starts_with(b"&lt;") {
        Some(('<', 4))
    } else if b.starts_with(b"&gt;") {
        Some(('>', 4))
    } else if b.starts_with(b"&nbsp;") {
        Some((' ', 6))
    } else {
        None
    }
}

/// Tek geçişli akış HTML temizleyici: isteğe bağlı blok atlama (`script`/`style`/`nav`/`footer`/`header`),
/// etiket soyma, kontrol karakteri temizleme, boşluk daraltma, entity çözme ve karakter sınırı (`max_chars`).
fn clean_html_stream(html: &str, skip_blocks: bool, max_chars: usize) -> String {
    if max_chars == 0 || html.is_empty() {
        return String::new();
    }
    let bytes = html.as_bytes();
    let n = bytes.len();
    let cap = if max_chars == usize::MAX {
        n.min(4096)
    } else {
        max_chars.min(n).saturating_mul(2).min(4096)
    };
    let mut out = String::with_capacity(cap);
    let mut char_count: usize = 0;
    let mut pending_space = false;
    let mut i = 0;

    while i < n && char_count < max_chars {
        let b = bytes[i];
        if b == b'<' {
            let mut skipped = false;
            if skip_blocks && i + 1 < n && bytes[i + 1] != b'/' {
                for tag in SKIP_BLOCKS {
                    let tl = tag.len();
                    if i + 1 + tl <= n
                        && tag_at(bytes, i + 1, tag)
                        && (i + 1 + tl >= n || !bytes[i + 1 + tl].is_ascii_alphanumeric())
                    {
                        // kapanışı ara; kapanmamışsa EOF'a güvenle atla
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
                        pending_space = true;
                        skipped = true;
                        break;
                    }
                }
            }
            if !skipped {
                i += 1;
                while i < n && bytes[i] != b'>' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
                pending_space = true;
            }
            continue;
        }

        if b == b'&' {
            if let Some((decoded, len)) = decode_entity(&bytes[i..]) {
                i += len;
                if decoded == ' ' {
                    pending_space = true;
                    continue;
                }
                if pending_space {
                    pending_space = false;
                    if !out.is_empty() {
                        out.push(' ');
                        char_count += 1;
                        if char_count >= max_chars {
                            break;
                        }
                    }
                }
                out.push(decoded);
                char_count += 1;
                continue;
            }
            if pending_space {
                pending_space = false;
                if !out.is_empty() {
                    out.push(' ');
                    char_count += 1;
                    if char_count >= max_chars {
                        break;
                    }
                }
            }
            out.push('&');
            char_count += 1;
            i += 1;
            continue;
        }

        if b < 0x80 {
            i += 1;
            if b.is_ascii_whitespace() {
                pending_space = true;
            } else if !b.is_ascii_control() {
                if pending_space {
                    pending_space = false;
                    if !out.is_empty() {
                        out.push(' ');
                        char_count += 1;
                        if char_count >= max_chars {
                            break;
                        }
                    }
                }
                out.push(b as char);
                char_count += 1;
            }
        } else {
            let ch = html[i..].chars().next().unwrap_or(' ');
            i += ch.len_utf8().max(1);
            if ch.is_whitespace() {
                pending_space = true;
            } else if !ch.is_control() {
                if pending_space {
                    pending_space = false;
                    if !out.is_empty() {
                        out.push(' ');
                        char_count += 1;
                        if char_count >= max_chars {
                            break;
                        }
                    }
                }
                out.push(ch);
                char_count += 1;
            }
        }
    }
    out
}

fn strip_tags(s: &str) -> String {
    clean_html_stream(s, false, usize::MAX)
}

/// Sayfa gövdesinden en fazla 1500 karakterlik temiz metin çıkar (50 karakter altında `meta_desc` yedeği).
fn extract_page_text(body: &str, meta_desc: &str) -> String {
    let text = clean_html_stream(body, true, 1500);
    if text.chars().count() < 50 && !meta_desc.is_empty() {
        meta_desc.chars().take(1500).collect()
    } else {
        text
    }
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

/// Ana giriş: deep=true ise 2. halka taraması da yapılır.
/// 1. halka kaynakları paralel çalışır (toplam süre ~en yavaş kaynak).
pub fn live_search(query: &str, deep: bool, apx: u8) -> (Vec<Candidate>, Vec<String>, Vec<String>, f64) {
    let q = query.to_string();
    let mk = |f: fn(&str, &mut Vec<Candidate>, &mut Vec<String>)| {
        let qq = q.clone();
        std::thread::spawn(move || {
            let mut o = Vec::new();
            let mut s = Vec::new();
            f(&qq, &mut o, &mut s);
            (o, s)
        })
    };
    // 1. faz: ücretsiz kaynaklar (hep paralel).
    let mut free_jobs = vec![
        mk(src_ddg_ia),
        mk(src_wiki_os),
        mk(src_wiki_full),
        mk(src_wikidata),
        mk(src_dbpedia),
        mk(src_github),
        mk(src_stack),
        mk(src_so_users),
        mk(src_hn),
        mk(src_openalex),
        mk(src_npm),
        mk(src_crates),
        mk(src_arxiv),
        mk(src_mastodon),
        mk(src_bsky),
        mk(src_brave),
        mk(src_wiby),
        mk(src_searxng),
        mk(src_cc),
        mk(src_exa),
        mk(src_tavily),
        mk(src_serper),
        mk(src_langsearch),
        mk(src_ddg_html),
        mk(src_bing),
        mk(src_google),
        mk(src_marginalia),
        mk(src_gnews),
        mk(src_youtube),
        mk(src_semscholar),
        mk(src_crossref),
        mk(src_orcid),
        mk(src_gdelt),
        mk(src_openlib),
        mk(src_bing_sosyal),
        mk(src_yahoo),
        mk(src_ecosia),
        mk(src_braveweb),
        mk(src_yandex),
        mk(src_qwant),
        mk(src_reddit),
        mk(src_wikiara),
        mk(src_deezer),
        mk(src_nominatim),
        mk(src_gbooks),
        mk(src_europepmc),
        mk(src_gitlab),
        mk(src_dockerhub),
        mk(src_huggingface),
        mk(src_codeberg),
        mk(src_maven),
        mk(src_rubygems),
        mk(src_packagist),
        mk(src_hex),
        mk(src_itunes),
        mk(src_pubmed),
        mk(src_nuget),
        mk(src_pubdev),
        mk(src_musicbrainz),
        mk(src_tvmaze),
        mk(src_dailymotion),
        mk(src_peertube),
        mk(src_dictionary),
        mk(src_commons),
        mk(src_fandom),
        mk(src_intarchive),
        mk(src_medium),
        mk(src_substack),
        mk(src_coingecko),
        mk(src_odysee),
        mk(src_mixcloud),
        mk(src_radio),
        mk(src_gutendex),
        mk(src_seznam),
        mk(src_mwmbl),
    ];
    // Derin modda SearXNG 2. sayfa da paralel koşar.
    if deep {
        free_jobs.push(mk(src_searxng_p2));
        free_jobs.push(mk(src_google_p2));
        free_jobs.push(mk(src_bing_p2));
    }
    let mut out: Vec<Candidate> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    for j in free_jobs {
        if let Ok((mut o, mut s)) = j.join() {
            out.append(&mut o);
            sources.append(&mut s);
        }
    }
    // 2. faz: Apinex — apx: 0=kapalı, 1=zayıfken (<10 aday), 2=her zaman.
    let use_apx = apinex_key().is_some() && (apx == 2 || (apx == 1 && out.len() < 10));
    if use_apx {
        let mut paid = vec![mk(src_apinex), mk(src_apinex_twitter)];
        if deep {
            paid.push(mk(src_apinex_research));
        }
        for j in paid {
            if let Ok((mut o, mut s)) = j.join() {
                out.append(&mut o);
                sources.append(&mut s);
            }
        }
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

    // 2. halka: akıllı tohum — önce yüksek sinyalli kaynaklar, alaka kapılı.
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
        let mut handles = Vec::new();
        for url in seeds {
            handles.push(std::thread::spawn(move || (url.clone(), fetch_page(&url))));
        }
        let mut ring2: Vec<Candidate> = Vec::new();
        for h in handles {
            let Ok((url, page)) = h.join() else { continue };
            let Some(p) = page else { continue };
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
            // derin halka cap artışı: 24→32
            if ring2.len() >= 32 {
                break;
            }
        }
        if !ring2.is_empty() {
            sources.push(format!("DerinHalka(+{})", ring2.len()));
            out.extend(ring2);
        }
    }

    (out, sources, silent, take_cost_usd())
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
