//! Sayfa çekimi, karakter kodlama çözümü ve bağlantı/meta çıkarımı.

use super::http::{agent_fast, ua_rot, validate_public_url, with_retry};
use super::parsers::BAD_EXT;
use super::{cut_blocks, host_of, strip_tags};

/// Sayfa çek: başlık + metin + dış linkler + meta. Yoksa None.
pub struct PageData {
    pub title: String,
    pub text: String,
    pub links: Vec<(String, String)>, // (anchor, url)
    #[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
    pub meta_desc: String,
    #[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
    pub og_image: String,
}

/// Yönlendirme-hub domainleri (ajan şikayeti #3): bir katman daha takip edilir.
pub(crate) const HUBS: [&str; 10] = [
    "linktr.ee", "linktree", "about.me", "beacons.ai", "carrd.co", "bio.link", "lnk.bio",
    "allmylinks.", "solo.to", "taplink.",
];

/// windows-1254 (Türkçe) bayt → char. Bozuk kodlamalı TR sayfalar için.
pub(crate) fn win1254_byte(b: u8) -> char {
    match b {
        0x80 => '€', 0x82 => '‚', 0x83 => 'ƒ', 0x84 => '„', 0x85 => '…',
        0x86 => '†', 0x87 => '‡', 0x88 => 'ˆ', 0x89 => '‰', 0x8A => 'Š',
        0x8B => '‹', 0x8C => 'Œ', 0x8E => 'Ž', 0x91 => '\'', 0x92 => '\'',
        0x93 => '"', 0x94 => '"', 0x95 => '•', 0x96 => '–', 0x97 => '—',
        0x98 => '˜', 0x99 => '™', 0x9A => 'š', 0x9B => '›', 0x9C => 'œ',
        0x9E => 'ž', 0x9F => 'Ÿ', 0xD0 => 'Ğ', 0xDD => 'İ', 0xDE => 'Ş',
        0xF0 => 'ğ', 0xFD => 'ı', 0xFE => 'ş',
        0x00..=0x7F | 0xA0..=0xCF | 0xD1..=0xDC | 0xDF..=0xEF | 0xF1..=0xFC | 0xFF => {
            b as char
        }
        _ => '�',
    }
}

/// Ham bayt → metin: önce UTF-8, olmazsa windows-1254 (ajan şikayeti #6).
pub(crate) fn decode_body(raw: Vec<u8>) -> String {
    match String::from_utf8(raw) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| win1254_byte(b)).collect(),
    }
}

pub(crate) fn html_unescape(s: &str) -> String {
    let mut o = s.to_string();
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
    o
}

/// <meta attr="val" content="..."> değerini al (sıra bağımsız, bayt-güvenli).
pub(crate) fn meta_content(body: &str, attr: &str, val: &str) -> String {
    let mut pos = 0;
    while pos + 6 < body.len() {
        let s = match body.get(pos..).and_then(|r| r.find("<meta")) {
            Some(i) => pos + i,
            None => break,
        };
        // Sabit bayt ofseti Türkçe sınırını kesmesin — güvenli sınıra indir.
        let ham = body[s..].find('>').map(|k| s + k).unwrap_or((s + 600).min(body.len()));
        let e = body.floor_char_boundary(ham);
        let son = body.floor_char_boundary((s + 800).min(body.len()).min(e));
        let tag = body.get(s..son).unwrap_or("");
        let low = tag.to_lowercase();
        if low.contains(attr) && low.contains(val) {
            for q in ["content=\"", "content='"] {
                if let Some(c) = tag.find(q) {
                    let a = c + q.len();
                    let qc = if q.ends_with('"') { '"' } else { '\'' };
                    if let Some(z) = tag[a..].find(qc) {
                        return html_unescape(tag[a..a + z].trim());
                    }
                }
            }
        }
        pos = s + 5;
    }
    String::new()
}

/// Metin-içi çıplak URL'leri topla (ajan şikayeti #3).
pub(crate) fn bare_urls(body: &str, base_host: &str) -> Vec<String> {
    let b = body.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 < n && out.len() < 10 {
        let rest = &body[i..];
        let adv = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            0
        };
        if adv == 0 {
            let ch = rest.chars().next().unwrap_or(' ');
            i += ch.len_utf8().max(1);
            continue;
        }
        let mut j = i + adv;
        while j < n && !b" \t\n\r\"'<>".contains(&b[j]) {
            j += 1;
        }
        let url = body[i..j].to_string();
        i = j;
        if url.len() > 14 && url.contains('.') && host_of(&url) != base_host {
            let low = url.to_lowercase();
            if !BAD_EXT.iter().any(|e| low.contains(e)) && !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

const MAX_FETCH_REDIRECTS: usize = 5;

/// Yönlendirme `Location` başlığını mevcut URL'ye göre mutlak URL'ye çevirir.
pub(crate) fn resolve_redirect_url(base: &str, location: &str) -> Option<String> {
    let loc = location.trim();
    if loc.is_empty() || loc.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace()) {
        return None;
    }
    let sep = base.find("://")?;
    let scheme = &base[..sep];
    let after_scheme = &base[sep + 3..];
    let auth_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    let authority = &after_scheme[..auth_end];
    if authority.is_empty() {
        return None;
    }
    if (loc.len() >= 7 && loc[..7].eq_ignore_ascii_case("http://"))
        || (loc.len() >= 8 && loc[..8].eq_ignore_ascii_case("https://"))
    {
        return Some(loc.to_string());
    }
    if loc.starts_with("//") {
        return Some(format!("{scheme}:{loc}"));
    }
    if loc.starts_with('/') {
        return Some(format!("{scheme}://{authority}{loc}"));
    }
    if loc.starts_with('?') {
        let base_no_q = base.split(['?', '#']).next().unwrap_or(base);
        return Some(format!("{base_no_q}{loc}"));
    }
    if loc.starts_with('#') {
        let base_no_frag = base.split('#').next().unwrap_or(base);
        return Some(format!("{base_no_frag}{loc}"));
    }
    // Başka bir şema (file:, ftp:, javascript:, data: vb.) varsa doğrudan döndür; validate_public_url reddeder.
    let first_delim = loc.find(['/', '?', '#']).unwrap_or(loc.len());
    if loc[..first_delim].contains(':') {
        return Some(loc.to_string());
    }
    let base_no_q = base.split(['?', '#']).next().unwrap_or(base);
    let prefix_len = sep + 3 + authority.len();
    let dir = if base_no_q.len() > prefix_len {
        match base_no_q[prefix_len..].rfind('/') {
            Some(idx) => &base_no_q[..prefix_len + idx + 1],
            None => &base_no_q[..prefix_len],
        }
    } else {
        base_no_q
    };
    if dir.ends_with('/') {
        Some(format!("{dir}{loc}"))
    } else {
        Some(format!("{dir}/{loc}"))
    }
}

/// Sınırlı manuel yönlendirme döngüsü (en fazla 5 sıçrama); her adımda hedef URL doğrulanır.
pub(crate) fn fetch_page_response_with<F>(
    agent: &ureq::Agent,
    url: &str,
    mut validate_hop: F,
) -> Option<(ureq::Response, String)>
where
    F: FnMut(usize, &str) -> Result<(), String>,
{
    let mut current = url.to_string();
    for hop in 0..=MAX_FETCH_REDIRECTS {
        if validate_hop(hop, &current).is_err() {
            return None;
        }
        let low = current.to_lowercase();
        if BAD_EXT.iter().any(|e| low.contains(e)) {
            return None;
        }
        let resp = with_retry(|| {
            agent
                .get(&current)
                .set("User-Agent", ua_rot())
                .set("Accept", "text/html")
                .set("Accept-Charset", "utf-8")
                .call()
                .map_err(Box::new)
        })
        .ok()?;
        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_FETCH_REDIRECTS {
                return None;
            }
            let location = resp.header("location")?;
            current = resolve_redirect_url(&current, location)?;
            continue;
        }
        return Some((resp, current));
    }
    None
}

pub fn fetch_page(url: &str) -> Option<PageData> {
    if validate_public_url(url).is_err() {
        return None;
    }
    fetch_page_inner(url, true)
}

pub(crate) fn fetch_page_inner(url: &str, follow_hubs: bool) -> Option<PageData> {
    fetch_page_inner_with(url, follow_hubs, &HUBS, agent_fast(), validate_public_url)
}

pub(crate) fn fetch_page_inner_with(
    url: &str,
    follow_hubs: bool,
    hub_domains: &[&str],
    agent: &ureq::Agent,
    validate_url: fn(&str) -> Result<(), String>,
) -> Option<PageData> {
    if validate_url(url).is_err() {
        return None;
    }
    let (resp, final_url) =
        fetch_page_response_with(agent, url, |_hop, target| validate_url(target))?;
    let ct = resp.header("content-type").unwrap_or("").to_lowercase();
    if !ct.is_empty() && !ct.contains("html") && !ct.contains("text") {
        return None;
    }
    if let Some(len) = resp.header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        if len > 800_000 {
            return None;
        }
    }
    let mut raw: Vec<u8> = Vec::new();
    use std::io::Read;
    resp.into_reader().take(800_001).read_to_end(&mut raw).ok()?;
    if raw.len() > 800_000 || raw.len() < 200 {
        return None;
    }
    let body = decode_body(raw);
    if body.len() < 200 {
        return None;
    }
    // <title> + meta/og (ajan şikayeti #7)
    let title = body
        .find("<title>")
        .and_then(|s| {
            body[s + 7..]
                .find("</title>")
                .map(|e| strip_tags(&body[s + 7..s + 7 + e]))
        })
        .map(|t| t.chars().take(200).collect::<String>())
        .unwrap_or_default();
    let meta_desc = {
        let d = meta_content(&body, "name", "description");
        if d.is_empty() {
            meta_content(&body, "property", "og:description")
        } else {
            d
        }
        .chars()
        .take(400)
        .collect::<String>()
    };
    let og_title = meta_content(&body, "property", "og:title");
    let og_image = meta_content(&body, "property", "og:image");
    let title = if title.is_empty() && !og_title.is_empty() {
        og_title.chars().take(200).collect()
    } else {
        title
    };
    // linkler
    let base_host = host_of(&final_url);
    let base_proto = if final_url.starts_with("https") { "https" } else { "http" };
    let mut links: Vec<(String, String)> = Vec::new();
    let mut pos = 0;
    while links.len() < 12 {
        let a = match body[pos..].find("<a ") {
            Some(i) => pos + i,
            None => break,
        };
        let tag_e = match body[a..].find('>') {
            Some(i) => a + i,
            None => {
                pos = a + 3;
                continue;
            }
        };
        let tag = &body[a..tag_e];
        let href = if let Some(h) = tag.find("href=\"") {
            let s = h + 6;
            tag[s..].find('"').map(|e| tag[s..s + e].to_string())
        } else if let Some(h) = tag.find("href='") {
            let s = h + 6;
            tag[s..].find('\'').map(|e| tag[s..s + e].to_string())
        } else {
            None
        };
        let close = body[tag_e..].find("</a>").map(|i| tag_e + i).unwrap_or(tag_e);
        // kapanış yoksa veya etiketin önündeyse: güvenli atla
        if close <= tag_e + 1 {
            pos = tag_e + 1;
            continue;
        }
        // anchor: önce sınır-güvenli ham dilim, uzunluk kısaltması karakterle
        let anchor_raw = &body[tag_e + 1..close];
        let anchor_full = strip_tags(anchor_raw);
        let anchor: String = anchor_full.chars().take(140).collect();
        pos = close + 4;
        let Some(mut href) = href else { continue };
        href = href.replace("&amp;", "&");
        if href.starts_with("//") {
            href = format!("{}:{}", base_proto, href);
        } else if href.starts_with('/') {
            href = format!("{}://{}{}", base_proto, base_host, href);
        } else if !(href.starts_with("http://") || href.starts_with("https://")) {
            continue; // göreli karmaşık linkleri atla
        }
        let low = href.to_lowercase();
        if BAD_EXT.iter().any(|e| low.contains(e)) {
            continue;
        }
        if host_of(&href) == base_host {
            continue; // site-içi linkleri atla, dışarı açıl
        }
        if anchor.chars().count() < 3 || anchor.chars().count() > 140 {
            continue;
        }
        links.push((anchor, href));
    }
    // metin-içi çıplak URL'ler
    for u in bare_urls(&body, &base_host) {
        if links.len() >= 16 {
            break;
        }
        if !links.iter().any(|(_, x)| x == &u) {
            links.push(("(metin içi)".to_string(), u));
        }
    }
    // hub takibi: linktree/about.me vb. bir katman daha paralel açılır
    if follow_hubs {
        let hubs: Vec<String> = links
            .iter()
            .filter(|(_, u)| hub_domains.iter().any(|h| host_of(u).contains(h)))
            .take(3)
            .map(|(_, u)| u.clone())
            .filter(|u| validate_url(u).is_ok())
            .collect();
        if !hubs.is_empty() {
            let sub_pages: Vec<Option<PageData>> = std::thread::scope(|s| {
                let handles: Vec<_> = hubs
                    .iter()
                    .map(|h| {
                        s.spawn(move || {
                            fetch_page_inner_with(h, false, hub_domains, agent, validate_url)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().ok().flatten())
                    .collect()
            });
            for sub in sub_pages.into_iter().flatten() {
                for (a, u) in sub.links.into_iter().take(6) {
                    if links.len() >= 22 {
                        break;
                    }
                    if !links.iter().any(|(_, x)| x == &u) {
                        links.push((format!("hub: {}", a.chars().take(100).collect::<String>()), u));
                    }
                }
                if links.len() >= 22 {
                    break;
                }
            }
        }
    }
    // sayfa metni: script/style/nav/footer/header bloklarını bayt-güvenli at
    let mut clean = body.clone();
    for tag in ["script", "style", "nav", "footer", "header"] {
        clean = cut_blocks(&clean, tag);
        if clean.len() < 200 {
            break;
        }
    }
    let mut text = strip_tags(&clean);
    if text.chars().count() < 50 && !meta_desc.is_empty() {
        text = meta_desc.clone(); // metinsiz sayfada meta açıklama
    }
    let text: String = text.chars().take(1500).collect();
    Some(PageData { title, text, links, meta_desc, og_image })
}
