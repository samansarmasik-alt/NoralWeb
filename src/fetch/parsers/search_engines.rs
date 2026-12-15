//! search_engines ayrıştırıcıları.

use super::super::{dec, is_http_url, norm_url, strip_tags};

/// SearXNG JSON gövdesinden (title, url, content) çıkarır — katı şema yok, ekstra alanlar olabilir.
pub(crate) fn parse_searxng(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter() {
        let (ti, ur, sn) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("content").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ti.is_empty() || !is_http_url(ur) {
            continue;
        }
        out.push((ti.to_string(), ur.to_string(), sn.to_string()));
    }
    out
}

/// DDG HTML yedek — engel yenirse sessizce boş döner.
/// DDG-lite gövdesinden (başlık, url, snippet) çıkarır — html ucu challenge yiyince yedek.
/// lite örüntüsü: <a ... href='...' class='result-link'>Başlık</a> (+ result-snippet hücresi).
pub(crate) fn parse_ddg_lite(body: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while out.len() < 20 {
        let a = match body[pos..].find("result-link") {
            Some(i) => pos + i,
            None => break,
        };
        // Enclosing <a ...>: geriye doğru tara.
        let tag_s = match body[..a].rfind("<a ") {
            Some(i) => i,
            None => {
                pos = a + 11;
                continue;
            }
        };
        // href= sonrası tırnak tipini (tek/çift) otomatik al.
        let h = match body[tag_s..a].find("href=") {
            Some(i) => tag_s + i + 5,
            None => {
                pos = a + 11;
                continue;
            }
        };
        let q = body[h..].chars().next().unwrap_or('"');
        if q != '"' && q != '\'' {
            pos = a + 11;
            continue;
        }
        let hs = h + 1;
        let he = match body[hs..].find(q) {
            Some(i) => hs + i,
            None => {
                pos = a + 11;
                continue;
            }
        };
        let mut href = body[hs..he].replace("&amp;", "&");
        if let Some(u) = href.find("uddg=").map(|i| href[i + 5..].to_string()) {
            let end = u.find('&').unwrap_or(u.len());
            href = dec(&u[..end]);
        }
        if href.starts_with("//") {
            href = format!("https:{}", href);
        }
        let title_s = match body[he..].find('>') {
            Some(i) => he + i + 1,
            None => {
                pos = he;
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
        // Snippet: sonraki result-snippet hücresi (yoksa boş).
        let mut snippet = String::new();
        let mut snippet_end = (title_e + 4000).min(body.len());
        while snippet_end > title_e && !body.is_char_boundary(snippet_end) {
            snippet_end -= 1;
        }
        if let Some(s) = body[title_e..snippet_end].find("result-snippet") {
            let sp = title_e + s;
            if let (Some(gt), Some(e)) = (body[sp..].find('>'), body[sp..].find("</td>")) {
                if gt < e {
                    snippet = strip_tags(&body[sp + gt + 1..sp + e]).chars().take(400).collect();
                }
            }
        }
        pos = title_e + 4;
        if title.is_empty() || !(href.starts_with("http://") || href.starts_with("https://")) {
            continue;
        }
        if href.contains("duckduckgo.com") {
            continue;
        }
        out.push((title, href, snippet));
    }
    out
}

pub(crate) const BAD_EXT: [&str; 14] = [
    ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".css", ".js", ".pdf", ".zip",
    ".mp4", ".mp3", ".ico", ".woff",
];

/// base64url harf değeri (Bing /ck/a çözümü için).
pub(crate) fn b64_val(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

/// Minik base64url çözücü (crate yok) — padding'i kendisi tamamlar.
/// Çözüm http(s) değilse ya da alfabe bozuksa None döner.
pub(crate) fn b64url_decode(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.len() > 4096 {
        return None;
    }
    let mut clean = s.to_string();
    let rem = clean.len() % 4;
    if rem == 1 {
        return None;
    }
    for _ in 0..((4 - rem) % 4) {
        clean.push('=');
    }
    let b = clean.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len() / 4 * 3);
    let mut i = 0;
    while i < b.len() {
        let mut vals = [0u8; 4];
        let mut pad = 0;
        for k in 0..4 {
            if b[i + k] == b'=' {
                pad += 1;
            } else {
                vals[k] = b64_val(b[i + k])?;
            }
        }
        if pad > 2 {
            return None;
        }
        let n = ((vals[0] as u32) << 18) | ((vals[1] as u32) << 12) | ((vals[2] as u32) << 6) | (vals[3] as u32);
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad == 0 {
            out.push(n as u8);
        }
        i += 4;
    }
    let s = String::from_utf8(out).ok()?;
    if !(s.starts_with("http://") || s.starts_with("https://")) {
        return None;
    }
    Some(s)
}

/// Bing gizli linkini çöz — direkt URL ise aynen, /ck/a ise a1 sonrası çözülür.
/// Çözülemezse None (çağıran atlar).
pub(crate) fn bing_href_coz(href: &str) -> Option<String> {
    let h = href.replace("&amp;", "&");
    if h.contains("/ck/a") {
        let p = h.find("u=a1")?;
        let art = &h[p + 4..];
        let son = art.find('&').unwrap_or(art.len());
        let kod = &art[..son];
        if kod.is_empty() {
            return None;
        }
        return b64url_decode(kod);
    }
    Some(h)
}

/// Bing gövdesinden (başlık, url, açıklama) çıkarır — b_algo yoksa boş döner.
pub(crate) fn parse_bing_html(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("b_algo") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0;
    // limit artışı: Bing 10→20
    while out.len() < 20 {
        let a = match body[pos..].find("b_algo") {
            Some(i) => pos + i,
            None => break,
        };
        let h2 = match body[a..].find("<h2") {
            Some(i) => a + i,
            None => {
                pos = a + 6;
                continue;
            }
        };
        // bu sonucun sonu = sonraki b_algo (taşmayı önler)
        let blok_son = body[h2..].find("b_algo").map(|i| h2 + i).unwrap_or(body.len());
        let href_i = match body[h2..blok_son].find("href=\"") {
            Some(i) => h2 + i + 6,
            None => {
                pos = h2 + 3;
                continue;
            }
        };
        let href_e = match body[href_i..].find('"') {
            Some(i) => href_i + i,
            None => {
                pos = href_i;
                continue;
            }
        };
        let ham = body[href_i..href_e].replace("&amp;", "&");
        let Some(url) = bing_href_coz(&ham) else {
            pos = href_e + 1;
            continue;
        };
        let gt = match body[href_e..].find('>') {
            Some(i) => href_e + i + 1,
            None => {
                pos = href_e + 1;
                continue;
            }
        };
        let baslik_son = match body[gt..blok_son].find("</a>") {
            Some(i) => gt + i,
            None => {
                pos = gt;
                continue;
            }
        };
        let baslik = strip_tags(&body[gt..baslik_son]);
        if baslik.is_empty() {
            pos = baslik_son + 4;
            continue;
        }
        // açıklama: sonraki ilk <p> (yoksa boş)
        let mut ozet = String::new();
        if let Some(p_rel) = body[baslik_son..blok_son].find("<p") {
            let p_abs = baslik_son + p_rel;
            if let Some(gt2) = body[p_abs..blok_son].find('>') {
                let ic_bas = p_abs + gt2 + 1;
                if let Some(p_son) = body[ic_bas..blok_son].find("</p>") {
                    ozet = strip_tags(&body[ic_bas..ic_bas + p_son]);
                }
            }
        }
        pos = baslik_son + 4;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dusuk = url.to_lowercase();
        if dusuk.contains("bing.com") || dusuk.contains("microsoft.com") {
            continue;
        }
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        out.push((baslik, url, ozet));
    }
    out
}

/// Google gövdesinden (başlık, url, açıklama) çıkarır — duvar/duvarsız kontrol dahil.
pub(crate) fn parse_google_html(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("/url?q=") {
        return Vec::new();
    }
    let dusuk = body.to_lowercase();
    if dusuk.contains("sorry") || dusuk.contains("captcha") || dusuk.contains("consent.google") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0;
    // limit artışı: Google-ureq 10→20
    while out.len() < 20 {
        let a = match body[pos..].find("/url?q=") {
            Some(i) => pos + i + 7,
            None => break,
        };
        let son = body[a..]
            .find('&')
            .map(|i| a + i)
            .unwrap_or_else(|| body[a..].find('"').map(|i| a + i).unwrap_or(body.len()));
        if son <= a {
            pos = a + 1;
            continue;
        }
        let url = dec(&body[a..son]);
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            pos = son + 1;
            continue;
        }
        let dl = url.to_lowercase();
        if dl.contains("google.com") {
            pos = son + 1;
            continue;
        }
        if BAD_EXT.iter().any(|e| dl.contains(e)) {
            pos = son + 1;
            continue;
        }
        // başlık: sonraki <h3> (800 karakter içindeyse)
        let h3_rel = match body[son..].find("<h3") {
            Some(i) => i,
            None => {
                pos = son + 1;
                continue;
            }
        };
        if h3_rel > 800 {
            pos = son + 1;
            continue;
        }
        let h3 = son + h3_rel;
        let ic_bas = match body[h3..].find('>') {
            Some(i) => h3 + i + 1,
            None => {
                pos = h3 + 3;
                continue;
            }
        };
        let h3_son = match body[ic_bas..].find("</h3>") {
            Some(i) => ic_bas + i,
            None => {
                pos = ic_bas;
                continue;
            }
        };
        let baslik = strip_tags(&body[ic_bas..h3_son]);
        if baslik.is_empty() {
            pos = h3_son + 5;
            continue;
        }
        // açıklama: sonraki ilk <div> metni (yoksa boş)
        let mut ozet = String::new();
        if let Some(d_rel) = body[h3_son..].find("<div") {
            let d_abs = h3_son + d_rel;
            if let Some(gt) = body[d_abs..].find('>') {
                let div_bas = d_abs + gt + 1;
                if let Some(d_son) = body[div_bas..].find("</div>") {
                    ozet = strip_tags(&body[div_bas..div_bas + d_son]).chars().take(400).collect();
                }
            }
        }
        pos = h3_son + 5;
        out.push((baslik, url, ozet));
    }
    out
}

/// Marginalia JSON gövdesinden (başlık, url, açıklama) çıkarır.
pub(crate) fn parse_marginalia(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: Marginalia 10→15
    for it in arr.iter().take(15) {
        let (ur, ti, de) = (
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ur.is_empty() || ti.is_empty() {
            continue;
        }
        out.push((ti.to_string(), ur.to_string(), de.to_string()));
    }
    out
}

/// Yahoo gövdesinden (başlık, url, açıklama) çıkarır — algo-sr yoksa boş döner.
/// RU= şifreli link dec() ile çözülür, /RK veya /RS öncesi kesilir.
pub(crate) fn parse_yahoo(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("algo-sr") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0;
    // limit artışı: Yahoo 10→20
    while out.len() < 20 {
        let a = match body[pos..].find("algo-sr") {
            Some(i) => pos + i,
            None => break,
        };
        let blok_son = body[a + 7..]
            .find("algo-sr")
            .map(|i| a + 7 + i)
            .unwrap_or(body.len());
        let blok = &body[a..blok_son];
        pos = a + 7;
        // compTitle içindeki a href
        let ct = match blok.find("compTitle") {
            Some(i) => i,
            None => continue,
        };
        let href_i = match blok[ct..].find("href=\"") {
            Some(i) => ct + i + 6,
            None => continue,
        };
        let href_e = match blok[href_i..].find('"') {
            Some(i) => href_i + i,
            None => continue,
        };
        let ham = blok[href_i..href_e].replace("&amp;", "&");
        let url: String;
        if let Some(ru) = ham.find("RU=") {
            let art = &ham[ru + 3..];
            let mut son = art.len();
            for isaret in ["/RK=", "/RS="] {
                if let Some(k) = art.find(isaret) {
                    if k < son {
                        son = k;
                    }
                }
            }
            url = dec(&art[..son]);
        } else if ham.starts_with("http://") || ham.starts_with("https://") {
            url = ham;
        } else {
            continue;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dusuk = url.to_lowercase();
        if dusuk.contains("yahoo.com") {
            continue;
        }
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        // başlık: önce aria-label, yoksa a/h3 metni
        let mut baslik = String::new();
        if let Some(al) = blok[ct..].find("aria-label=\"") {
            let s = ct + al + 12;
            if let Some(e) = blok[s..].find('"') {
                baslik = strip_tags(&blok[s..s + e]);
            }
        }
        if baslik.is_empty() {
            let gt = match blok[href_e..].find('>') {
                Some(i) => href_e + i + 1,
                None => continue,
            };
            let kapan = match blok[gt..].find("</a>") {
                Some(i) => gt + i,
                None => continue,
            };
            if kapan > blok.len() {
                continue;
            }
            baslik = strip_tags(&blok[gt..kapan]);
        }
        if baslik.is_empty() {
            continue;
        }
        // açıklama: compText div metni
        let mut ozet = String::new();
        if let Some(c) = blok.find("compText") {
            if let Some(gt) = blok[c..].find('>') {
                let bas = c + gt + 1;
                if let Some(son) = blok[bas..].find("</div>") {
                    ozet = strip_tags(&blok[bas..bas + son]).chars().take(400).collect();
                }
            }
        }
        out.push((baslik, url, ozet));
    }
    out
}

/// Ecosia gövdesinden (başlık, url, açıklama) çıkarır — class yok, kırılgan yapı.
/// href="http ile başlayanlar alınır, ecosia iç + /images + reklam elenir.
pub(crate) fn parse_ecosia(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("href=\"http") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut gorulen = std::collections::HashSet::new();
    let mut pos = 0;
    // limit artışı: Ecosia 8→20
    while out.len() < 20 {
        let a = match body[pos..].find("href=\"http") {
            Some(i) => pos + i + 6,
            None => break,
        };
        let son = match body[a..].find('"') {
            Some(i) => a + i,
            None => {
                pos = a + 1;
                continue;
            }
        };
        let url = body[a..son].replace("&amp;", "&");
        pos = son + 1;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dusuk = url.to_lowercase();
        // iç arama + görsel + reklam elenir
        if dusuk.contains("ecosia.org/search") {
            continue;
        }
        if dusuk.contains("ecosia.org") {
            continue;
        }
        if dusuk.contains("/images") {
            continue;
        }
        if dusuk.contains("googleadservices") || dusuk.contains("sponsored") {
            continue;
        }
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        // en yakın h2/p metni (sonraki href'e taşmadan)
        let ileri_son = body.floor_char_boundary((son + 2000).min(body.len()));
        let ileri = &body[son..ileri_son];
        let pencere = ileri
            .find("href=\"http")
            .map(|i| &ileri[..i])
            .unwrap_or(ileri);
        let mut baslik = String::new();
        if let Some(h2) = pencere.find("<h2") {
            if let Some(gt) = pencere[h2..].find('>') {
                let bas = h2 + gt + 1;
                if let Some(kapan) = pencere[bas..].find("</h2>") {
                    baslik = strip_tags(&pencere[bas..bas + kapan]);
                }
            }
        }
        if baslik.is_empty() {
            // çapa metni yedeği
            if let Some(gt) = pencere.find('>') {
                if let Some(kapan) = pencere[gt + 1..].find("</a>") {
                    let ham = strip_tags(&pencere[gt + 1..gt + 1 + kapan]);
                    if ham.chars().count() >= 3 {
                        baslik = ham;
                    }
                }
            }
        }
        if baslik.is_empty() {
            continue;
        }
        let mut ozet = String::new();
        if let Some(p) = pencere.find("<p") {
            if let Some(gt) = pencere[p..].find('>') {
                let bas = p + gt + 1;
                if let Some(kapan) = pencere[bas..].find("</p>") {
                    ozet = strip_tags(&pencere[bas..bas + kapan]).chars().take(400).collect();
                }
            }
        }
        if !gorulen.insert(norm_url(&url)) {
            continue;
        }
        out.push((baslik, url, ozet));
    }
    out
}

/// SvelteKit gömülü JSON içinde brave sonuç dizisini bulur (özyineli).
pub(crate) fn brave_sonuclar(v: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(web) = m.get("web") {
                if let Some(arr) = web.get("results").and_then(|x| x.as_array()) {
                    return Some(arr);
                }
                if let Some(r) = brave_sonuclar(web) {
                    return Some(r);
                }
            }
            if let Some(resp) = m.get("response") {
                if let Some(r) = brave_sonuclar(resp) {
                    return Some(r);
                }
            }
            if let Some(kok) = m.get("body") {
                if let Some(r) = brave_sonuclar(kok) {
                    return Some(r);
                }
            }
            if let Some(arr) = m.get("results").and_then(|x| x.as_array()) {
                if arr.first().and_then(|e| e.get("url")).is_some() {
                    return Some(arr);
                }
            }
            for (_, x) in m.iter() {
                if let Some(r) = brave_sonuclar(x) {
                    return Some(r);
                }
            }
            None
        }
        serde_json::Value::Array(a) => {
            for x in a {
                if let Some(r) = brave_sonuclar(x) {
                    return Some(r);
                }
            }
            None
        }
        _ => None,
    }
}

/// Brave gövdesinden (başlık, url, açıklama) çıkarır — önce gömülü JSON blob,
/// yoksa data-type="web" yedeği. Düz regex yetmez, gerçek JSON parse şart.
pub(crate) fn parse_braveweb(body: &str) -> Vec<(String, String, String)> {
    // 1) gömülü SvelteKit JSON blobu
    let mut pos = 0;
    while pos < body.len() {
        let rel = match body[pos..].find("\"response\"") {
            Some(i) => pos + i,
            None => break,
        };
        // geriye en yakın '{' (en fazla 600 bayt geri)
        let mut bas = rel;
        let geri = rel.saturating_sub(600);
        while bas > geri && body.get(bas..bas + 1) != Some("{") {
            bas -= 1;
            while bas > geri && !body.is_char_boundary(bas) {
                bas -= 1;
            }
        }
        if body.get(bas..bas + 1) != Some("{") {
            pos = rel + 10;
            continue;
        }
        // dengeli süslü tara (dize-duyarlı)
        let b = body.as_bytes();
        let mut derinlik: i32 = 0;
        let mut dize = false;
        let mut kacis = false;
        let mut i = bas;
        let mut son: Option<usize> = None;
        while i < b.len() {
            let c = b[i];
            if kacis {
                kacis = false;
                i += 1;
                continue;
            }
            if c == b'\\' && dize {
                kacis = true;
                i += 1;
                continue;
            }
            if c == b'"' {
                dize = !dize;
                i += 1;
                continue;
            }
            if dize {
                i += 1;
                continue;
            }
            if c == b'{' {
                derinlik += 1;
            } else if c == b'}' {
                derinlik -= 1;
                if derinlik == 0 {
                    son = Some(i);
                    break;
                }
            }
            i += 1;
            if i - bas > 200_000 {
                break;
            }
        }
        let Some(son) = son else {
            pos = rel + 10;
            continue;
        };
        let dilim = body.get(bas..=son).unwrap_or("");
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(dilim) {
            if let Some(arr) = brave_sonuclar(&v) {
                let mut out = Vec::new();
                // limit artışı: BraveWeb 10→20
                for it in arr.iter().take(20) {
                    let (ti, ur, de) = (
                        it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                        it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
                        it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
                    );
                    if ti.is_empty() || ur.is_empty() {
                        continue;
                    }
                    if !(ur.starts_with("http://") || ur.starts_with("https://")) {
                        continue;
                    }
                    let dl = ur.to_lowercase();
                    if dl.contains("brave.com") {
                        continue;
                    }
                    if BAD_EXT.iter().any(|e| dl.contains(e)) {
                        continue;
                    }
                    out.push((ti.to_string(), ur.to_string(), de.chars().take(400).collect()));
                    // limit artışı: BraveWeb 10→20
                    if out.len() >= 20 {
                        break;
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
        pos = rel + 10;
    }
    // 2) yedek: data-type="web" bloklarındaki a href
    if !body.contains("data-type") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut p = 0;
    // limit artışı: BraveWeb 10→20
    while out.len() < 20 {
        let a = match body[p..].find("data-type") {
            Some(i) => p + i,
            None => break,
        };
        let pencere_son = body.floor_char_boundary((a + 4000).min(body.len()));
        let pencere = &body[a..pencere_son];
        p = a + 9;
        // web bloğu değilse atla
        if !pencere.contains("web") {
            continue;
        }
        let href_i = match pencere.find("href=\"") {
            Some(i) => i + 6,
            None => continue,
        };
        let href_e = match pencere[href_i..].find('"') {
            Some(i) => href_i + i,
            None => continue,
        };
        let url = pencere[href_i..href_e].replace("&amp;", "&");
        let gt = match pencere[href_e..].find('>') {
            Some(i) => href_e + i + 1,
            None => continue,
        };
        let kapan = match pencere[gt..].find("</a>") {
            Some(i) => gt + i,
            None => continue,
        };
        let baslik = strip_tags(&pencere[gt..kapan]);
        if baslik.is_empty() {
            continue;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dl = url.to_lowercase();
        if dl.contains("brave.com") {
            continue;
        }
        if BAD_EXT.iter().any(|e| dl.contains(e)) {
            continue;
        }
        let mut ozet = String::new();
        if let Some(pr) = pencere[kapan..].find("<p") {
            let pa = kapan + pr;
            if let Some(g2) = pencere[pa..].find('>') {
                let ic = pa + g2 + 1;
                if let Some(ps) = pencere[ic..].find("</p>") {
                    ozet = strip_tags(&pencere[ic..ic + ps]).chars().take(400).collect();
                }
            }
        }
        out.push((baslik, url, ozet));
    }
    out
}

/// Yandex gövdesinden (başlık, url, açıklama) çıkarır — serp-item yoksa boş.
/// data-type=ads elenir, /r?u= yönlendirmesi dec() ile çözülür, captcha sessiz.
pub(crate) fn parse_yandex(body: &str) -> Vec<(String, String, String)> {
    let dus = body.to_lowercase();
    if dus.contains("captcha") || dus.contains("showcaptcha") {
        return Vec::new();
    }
    if !body.contains("serp-item") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0;
    // limit artışı: Yandex 8→20
    while out.len() < 20 {
        let a = match body[pos..].find("serp-item") {
            Some(i) => pos + i,
            None => break,
        };
        let blok_son = body[a + 9..]
            .find("serp-item")
            .map(|i| a + 9 + i)
            .unwrap_or(body.len());
        let blok = &body[a..blok_son];
        pos = a + 9;
        // reklam bloğu ele
        if blok.contains("data-type=\"ads\"") || blok.contains("data-type='ads'") {
            continue;
        }
        let bag = match blok.find("OrganicTitle-Link") {
            Some(i) => i,
            None => continue,
        };
        let href_i = match blok[bag..].find("href=\"") {
            Some(i) => bag + i + 6,
            None => continue,
        };
        let href_e = match blok[href_i..].find('"') {
            Some(i) => href_i + i,
            None => continue,
        };
        let ham = blok[href_i..href_e].replace("&amp;", "&");
        let url: String;
        if let Some(u) = ham.find("u=") {
            let art = &ham[u + 2..];
            let son = art.find('&').unwrap_or(art.len());
            url = dec(&art[..son]);
        } else if ham.starts_with("http://") || ham.starts_with("https://") {
            url = ham;
        } else {
            continue;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dl = url.to_lowercase();
        if dl.contains("yandex.") {
            continue;
        }
        if BAD_EXT.iter().any(|e| dl.contains(e)) {
            continue;
        }
        let gt = match blok[href_e..].find('>') {
            Some(i) => href_e + i + 1,
            None => continue,
        };
        let kapan = match blok[gt..].find("</a>") {
            Some(i) => gt + i,
            None => continue,
        };
        if kapan > blok.len() {
            continue;
        }
        let baslik = strip_tags(&blok[gt..kapan]);
        if baslik.is_empty() {
            continue;
        }
        let mut ozet = String::new();
        if let Some(d) = blok[kapan..].find("<div") {
            let da = kapan + d;
            if let Some(g2) = blok[da..].find('>') {
                let ic = da + g2 + 1;
                if let Some(ds) = blok[ic..].find("</div>") {
                    ozet = strip_tags(&blok[ic..ic + ds]).chars().take(400).collect();
                }
            }
        }
        out.push((baslik, url, ozet));
    }
    out
}

/// Qwant gövdesinden (başlık, url, açıklama) çıkarır — mainline içinde type==web.
/// error_*/captcha/403 durumunda sessiz boş döner (alan adı desc!).
pub(crate) fn parse_qwant(body: &str) -> Vec<(String, String, String)> {
    if body.to_lowercase().contains("captcha") {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    if v.get("status").and_then(|x| x.as_str()) == Some("error") {
        return Vec::new();
    }
    if let Some(kod) = v.get("error_code").and_then(|x| x.as_i64()) {
        if kod != 0 {
            return Vec::new();
        }
    }
    let Some(hat) = v
        .get("data")
        .and_then(|d| d.get("result"))
        .and_then(|r| r.get("items"))
        .and_then(|i| i.get("mainline"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for grup in hat {
        if grup.get("type").and_then(|x| x.as_str()) != Some("web") {
            continue;
        }
        let Some(arr) = grup.get("items").and_then(|x| x.as_array()) else {
            continue;
        };
        for it in arr.iter() {
            // limit artışı: Qwant 8→20
            if out.len() >= 20 {
                break;
            }
            let (ti, ur, de) = (
                it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("desc").and_then(|x| x.as_str()).unwrap_or(""),
            );
            if ti.is_empty() || ur.is_empty() {
                continue;
            }
            if !(ur.starts_with("http://") || ur.starts_with("https://")) {
                continue;
            }
            let dl = ur.to_lowercase();
            if BAD_EXT.iter().any(|e| dl.contains(e)) {
                continue;
            }
            out.push((ti.to_string(), ur.to_string(), de.chars().take(400).collect()));
        }
        // limit artışı: Qwant 8→20
        if out.len() >= 20 {
            break;
        }
    }
    out
}

/// Seznam gömülü yükünü bulur — data-search-page-payload JSON bloğu, tutmazsa None.
pub(crate) fn seznam_yuku(body: &str) -> Option<serde_json::Value> {
    let isaret = body.find("data-search-page-payload")?;
    let sonrasi = &body[isaret..];
    let bas = sonrasi.find('{').map(|i| isaret + i)?;
    let b = body.as_bytes();
    let mut derinlik: i32 = 0;
    let mut dize = false;
    let mut kacis = false;
    let mut i = bas;
    let mut son: Option<usize> = None;
    while i < b.len() {
        let c = b[i];
        if kacis {
            kacis = false;
            i += 1;
            continue;
        }
        if c == b'\\' && dize {
            kacis = true;
            i += 1;
            continue;
        }
        if c == b'"' {
            dize = !dize;
            i += 1;
            continue;
        }
        if dize {
            i += 1;
            continue;
        }
        if c == b'{' {
            derinlik += 1;
        } else if c == b'}' {
            derinlik -= 1;
            if derinlik == 0 {
                son = Some(i);
                break;
            }
        }
        i += 1;
        if i - bas > 500_000 {
            break;
        }
    }
    let son = son?;
    let dilim = body.get(bas..=son)?;
    serde_json::from_str(dilim).ok()
}

/// Seznam yükünde ftxt-organic düğümlerini özyineli toplar.
pub(crate) fn seznam_gezin(v: &serde_json::Value, out: &mut Vec<(String, String, String)>) {
    if out.len() >= 10 {
        return;
    }
    match v {
        serde_json::Value::Array(a) => {
            for x in a {
                if out.len() >= 10 {
                    break;
                }
                seznam_gezin(x, out);
            }
        }
        serde_json::Value::Object(m) => {
            if m.get("service").and_then(|x| x.as_str()) == Some("ftxt-organic") {
                if let Some(parca) = m.get("data").and_then(|d| d.get("snippet")) {
                    let (bag, baslik, acik) = (
                        parca.get("url").and_then(|x| x.as_str()).unwrap_or(""),
                        parca.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                        parca.get("description").and_then(|x| x.as_str()).unwrap_or(""),
                    );
                    if !baslik.trim().is_empty()
                        && (bag.starts_with("http://") || bag.starts_with("https://"))
                    {
                        let dusuk = bag.to_lowercase();
                        if !BAD_EXT.iter().any(|e| dusuk.contains(e)) {
                            out.push((
                                strip_tags(baslik),
                                bag.to_string(),
                                strip_tags(acik).chars().take(300).collect(),
                            ));
                            if out.len() >= 10 {
                                return;
                            }
                        }
                    }
                }
            }
            for (_, x) in m.iter() {
                if out.len() >= 10 {
                    break;
                }
                seznam_gezin(x, out);
            }
        }
        _ => {}
    }
}

/// Seznam gövdesinden (başlık, url, açıklama) çıkarır — yük tutmazsa boş döner.
pub(crate) fn parse_seznam(body: &str) -> Vec<(String, String, String)> {
    let Some(kok) = seznam_yuku(body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    seznam_gezin(&kok, &mut out);
    out
}

/// Mwmbl gövdesinden (başlık, url, ilk-özet) çıkarır — dizi yoksa boş döner.
pub(crate) fn parse_mwmbl(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let bag = it.get("url").and_then(|x| x.as_str()).unwrap_or("");
        if bag.is_empty() || !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let dusuk = bag.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        // Başlık: title[]:{value} parçaları birleşir.
        let baslik = it
            .get("title")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        if let Some(s) = e.as_str() {
                            let s = s.trim();
                            if s.is_empty() { None } else { Some(s.to_string()) }
                        } else {
                            e.get("value").and_then(|x| x.as_str()).map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        if baslik.trim().is_empty() {
            continue;
        }
        // Özet: ilk extract (dize ya da {value}).
        let ozet = it
            .get("extract")
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
            .map(|e| {
                if let Some(s) = e.as_str() {
                    s.to_string()
                } else {
                    e.get("value").and_then(|x| x.as_str()).unwrap_or("").to_string()
                }
            })
            .unwrap_or_default();
        let parca: String = if ozet.trim().is_empty() {
            "Mwmbl sonucu".to_string()
        } else {
            ozet.chars().take(300).collect()
        };
        out.push((baslik, bag.to_string(), parca));
        if out.len() >= 10 {
            break;
        }
    }
    out
}
