//! Sayfa çekimi, karakter kodlama çözümü ve bağlantı/meta çıkarımı.

use super::http::{agent_fast, ua_rot, validate_public_url, with_retry};
use super::parsers::BAD_EXT;
use super::{decode_entity, extract_page_text, host_of, strip_tags, tag_at};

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
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut o = String::with_capacity(n);
    let mut i = 0;
    while i < n {
        if bytes[i] == b'&' {
            if let Some((ch, len)) = decode_entity(&bytes[i..]) {
                o.push(ch);
                i += len;
                continue;
            }
        }
        if bytes[i] < 0x80 {
            o.push(bytes[i] as char);
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap_or(' ');
            o.push(ch);
            i += ch.len_utf8().max(1);
        }
    }
    o
}

/// `</head>` kapanışına kadar olan dilimi döndür (büyük/küçük harf duyarsız); yoksa tüm gövde.
fn head_slice(body: &str) -> &str {
    let b = body.as_bytes();
    if b.len() < 7 {
        return body;
    }
    let mut i = 0;
    while let Some(rel) = body[i..].find('<') {
        let p = i + rel;
        if p + 7 <= b.len() && b[p..p + 7].eq_ignore_ascii_case(b"</head>") {
            return &body[..p];
        }
        i = p + 1;
    }
    body
}

/// ASCII büyük/küçük harf duyarsız alt dizi arama (tahsisatsız).
fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let first_lo = needle[0].to_ascii_lowercase();
    let first_hi = needle[0].to_ascii_uppercase();
    let limit = haystack.len() - needle.len();
    let mut i = 0;
    while i <= limit {
        let b = haystack[i];
        if (b == first_lo || b == first_hi)
            && haystack[i..i + needle.len()].eq_ignore_ascii_case(needle)
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    find_ascii_ci(haystack, needle).is_some()
}

fn extract_meta_tag_content(tag: &str) -> Option<String> {
    let tb = tag.as_bytes();
    for (q, qc) in [(b"content=\"" as &[u8], '"'), (b"content='", '\'')] {
        if let Some(c) = find_ascii_ci(tb, q) {
            let a = c + q.len();
            if let Some(z) = tag[a..].find(qc) {
                return Some(html_unescape(tag[a..a + z].trim()));
            }
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct HeadMeta {
    pub(crate) desc: String,
    pub(crate) og_desc: String,
    pub(crate) og_title: String,
    pub(crate) og_image: String,
}

/// `<head>` içinden description, og:description, og:title ve og:image değerlerini tek geçişte oku.
pub(crate) fn extract_head_meta(body: &str) -> HeadMeta {
    let head = head_slice(body);
    let hb = head.as_bytes();
    let mut out = HeadMeta::default();
    let mut pos = 0;
    while pos + 6 < head.len() {
        let Some(rel) = head[pos..].find('<') else {
            break;
        };
        let s = pos + rel;
        if !tag_at(hb, s + 1, "meta") {
            pos = s + 1;
            continue;
        }
        let ham = head[s..].find('>').map(|k| s + k).unwrap_or((s + 600).min(head.len()));
        let e = head.floor_char_boundary(ham);
        let son = head.floor_char_boundary((s + 800).min(head.len()).min(e));
        let tag = head.get(s..son).unwrap_or("");
        let tb = tag.as_bytes();

        if out.desc.is_empty()
            && contains_ascii_ci(tb, b"name")
            && contains_ascii_ci(tb, b"description")
        {
            if let Some(v) = extract_meta_tag_content(tag) {
                out.desc = v;
            }
        }
        if out.og_desc.is_empty()
            && contains_ascii_ci(tb, b"property")
            && contains_ascii_ci(tb, b"og:description")
        {
            if let Some(v) = extract_meta_tag_content(tag) {
                out.og_desc = v;
            }
        }
        if out.og_title.is_empty()
            && contains_ascii_ci(tb, b"property")
            && contains_ascii_ci(tb, b"og:title")
        {
            if let Some(v) = extract_meta_tag_content(tag) {
                out.og_title = v;
            }
        }
        if out.og_image.is_empty()
            && contains_ascii_ci(tb, b"property")
            && contains_ascii_ci(tb, b"og:image")
        {
            if let Some(v) = extract_meta_tag_content(tag) {
                out.og_image = v;
            }
        }
        if !out.desc.is_empty()
            && !out.og_desc.is_empty()
            && !out.og_title.is_empty()
            && !out.og_image.is_empty()
        {
            break;
        }
        pos = s + 5;
    }
    out
}

/// <meta attr="val" content="..."> değerini al (sıra bağımsız, bayt-güvenli, `<head>` ile sınırlı).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn meta_content(body: &str, attr: &str, val: &str) -> String {
    let head = head_slice(body);
    let hb = head.as_bytes();
    let attr_b = attr.as_bytes();
    let val_b = val.as_bytes();
    let mut pos = 0;
    while pos + 6 < head.len() {
        let Some(rel) = head[pos..].find('<') else {
            break;
        };
        let s = pos + rel;
        if !tag_at(hb, s + 1, "meta") {
            pos = s + 1;
            continue;
        }
        // Sabit bayt ofseti Türkçe sınırını kesmesin — güvenli sınıra indir.
        let ham = head[s..].find('>').map(|k| s + k).unwrap_or((s + 600).min(head.len()));
        let e = head.floor_char_boundary(ham);
        let son = head.floor_char_boundary((s + 800).min(head.len()).min(e));
        let tag = head.get(s..son).unwrap_or("");
        let tb = tag.as_bytes();
        if contains_ascii_ci(tb, attr_b) && contains_ascii_ci(tb, val_b) {
            if let Some(v) = extract_meta_tag_content(tag) {
                return v;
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
        let Some(rel) = body[i..].find("http") else {
            break;
        };
        i += rel;
        if i + 8 >= n {
            break;
        }
        let rest = &body[i..];
        let adv = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            i += 4;
            continue;
        };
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
    if validate_public_url(url).is_err() {
        return None;
    }
    let agent = agent_fast();
    let (resp, final_url) =
        fetch_page_response_with(agent, url, |_hop, target| validate_public_url(target))?;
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
    // Hub alt-sayfalarında yalnızca `links` kullanılır; başlık, meta ve metin temizlemeyi atla.
    if !follow_hubs {
        return Some(PageData {
            title: String::new(),
            text: String::new(),
            links,
            meta_desc: String::new(),
            og_image: String::new(),
        });
    }
    // <title> + meta/og (ajan şikayeti #7) — tek <head> geçişi
    let head = head_slice(&body);
    let title = head
        .find("<title>")
        .and_then(|s| {
            head[s + 7..]
                .find("</title>")
                .map(|e| strip_tags(&head[s + 7..s + 7 + e]))
        })
        .map(|t| t.chars().take(200).collect::<String>())
        .unwrap_or_default();
    let hm = extract_head_meta(&body);
    let meta_desc: String = if hm.desc.is_empty() {
        hm.og_desc
    } else {
        hm.desc
    }
    .chars()
    .take(400)
    .collect();
    let og_title = hm.og_title;
    let og_image = hm.og_image;
    let title = if title.is_empty() && !og_title.is_empty() {
        og_title.chars().take(200).collect()
    } else {
        title
    };
    // hub takibi: linktree/about.me vb. bir katman daha açılır
    let hubs: Vec<String> = links
        .iter()
        .filter(|(_, u)| HUBS.iter().any(|h| host_of(u).contains(h)))
        .take(3)
        .map(|(_, u)| u.clone())
        .collect();
    for h in hubs {
        if validate_public_url(&h).is_err() {
            continue;
        }
        if let Some(sub) = fetch_page_inner(&h, false) {
            for (a, u) in sub.links.into_iter().take(6) {
                if links.len() >= 22 {
                    break;
                }
                if !links.iter().any(|(_, x)| x == &u) {
                    links.push((format!("hub: {}", a.chars().take(100).collect::<String>()), u));
                }
            }
        }
        if links.len() >= 22 {
            break;
        }
    }
    // sayfa metni: tek geçişli akış temizleyici (1500 karakterde durur)
    let text = extract_page_text(&body, &meta_desc);
    Some(PageData { title, text, links, meta_desc, og_image })
}
