//! knowledge ayrıştırıcıları.

use super::search_engines::BAD_EXT;
use super::super::{enc, strip_tags};

/// GNews RSS gövdesinden (başlık, url, kaynak-adı) çıkarır — <item> yoksa boş döner.
pub(crate) fn parse_gnews(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("<item") {
        return Vec::new();
    }
    // CDATA sarmalını çöz (strip_tags öncesi, yoksa başlık yutulur).
    let coz = |ham: &str| ham.replace("<![CDATA[", "").replace("]]>", "");
    // Blok içi `<etiket ...>...</etiket>` metni (nitelikli açılışa dayanıklı).
    let alan = |blok: &str, etiket: &str| -> String {
        let acilis = format!("<{}", etiket);
        let kapanis = format!("</{}>", etiket);
        let a = match blok.find(&acilis) {
            Some(i) => i,
            None => return String::new(),
        };
        let gt = match blok[a..].find('>') {
            Some(i) => a + i + 1,
            None => return String::new(),
        };
        let son = match blok[gt..].find(&kapanis) {
            Some(i) => gt + i,
            None => return String::new(),
        };
        strip_tags(&coz(&blok[gt..son])).trim().to_string()
    };
    let mut out = Vec::new();
    let mut pos = 0;
    // limit artışı: GNews 10→20
    while out.len() < 20 {
        let a = match body[pos..].find("<item") {
            Some(i) => pos + i,
            None => break,
        };
        let gt = match body[a..].find('>') {
            Some(i) => a + i + 1,
            None => break,
        };
        let son = match body[gt..].find("</item>") {
            Some(i) => gt + i,
            None => break,
        };
        let blok = &body[gt..son];
        pos = son + 7;
        let baslik = alan(blok, "title");
        // Link şifreli redirect'tir — OLDUĞU GİBİ alınır, çözülmez.
        let baglanti = alan(blok, "link");
        if baslik.is_empty() || baglanti.is_empty() {
            continue;
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let kaynak = alan(blok, "source");
        out.push((baslik, baglanti, kaynak));
    }
    out
}

/// SemScholar gövdesinden (başlık, url, özet) çıkarır — data yoksa boş döner.
pub(crate) fn parse_semscholar(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: SemScholar 10→15
    for it in arr.iter().take(15) {
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let mut baglanti = it.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if baglanti.is_empty() {
            // URL yoksa makale kimliğinden kur (resmi şema: paperId).
            if let Some(kimlik) = it.get("paperId").and_then(|x| x.as_str()) {
                if !kimlik.is_empty() {
                    baglanti = format!("https://www.semanticscholar.org/paper/{}", kimlik);
                }
            }
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let ozet = it.get("abstract").and_then(|x| x.as_str()).unwrap_or("");
        let yil = it.get("year").and_then(|x| x.as_i64()).unwrap_or(0);
        let parca: String = if ozet.is_empty() {
            if yil > 0 {
                format!("Semantic Scholar makalesi · {}", yil)
            } else {
                "Semantic Scholar makalesi".to_string()
            }
        } else {
            ozet.chars().take(300).collect()
        };
        out.push((baslik.to_string(), baglanti, parca));
    }
    out
}

/// Crossref gövdesinden (başlık, url, yazar+yıl) çıkarır — items yoksa boş döner.
pub(crate) fn parse_crossref(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("message")
        .and_then(|m| m.get("items"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    // Yayın yılını basılı/çevrimiçi/karma tarih alanından çeker.
    let yil_al = |it: &serde_json::Value| -> String {
        for anahtar in ["published", "published-print", "published-online", "created"] {
            if let Some(yil) = it
                .get(anahtar)
                .and_then(|p| p.get("date-parts"))
                .and_then(|d| d.as_array())
                .and_then(|a| a.first())
                .and_then(|i| i.as_array())
                .and_then(|a| a.first())
                .and_then(|y| y.as_i64())
            {
                if yil > 0 {
                    return yil.to_string();
                }
            }
        }
        String::new()
    };
    let mut out = Vec::new();
    // limit artışı: Crossref 8→15
    for it in arr.iter().take(15) {
        let baslik = it
            .get("title")
            .and_then(|t| t.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let mut baglanti = it.get("URL").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if baglanti.is_empty() {
            // URL yoksa DOI'dan kur (resmi şema).
            if let Some(doi) = it.get("DOI").and_then(|x| x.as_str()) {
                if !doi.is_empty() {
                    baglanti = format!("https://doi.org/{}", doi);
                }
            }
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let yazarlar: Vec<String> = it
            .get("author")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|y| {
                        let ad = y.get("given").and_then(|x| x.as_str()).unwrap_or("");
                        let soyad = y.get("family").and_then(|x| x.as_str()).unwrap_or("");
                        let tam = format!("{} {}", ad, soyad).trim().to_string();
                        if tam.is_empty() { None } else { Some(tam) }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let yil = yil_al(it);
        let parca = match (yazarlar.is_empty(), yil.is_empty()) {
            (true, true) => "Crossref kaydı".to_string(),
            (true, false) => yil,
            (false, true) => yazarlar.join(", "),
            (false, false) => format!("{} · {}", yazarlar.join(", "), yil),
        };
        out.push((baslik.to_string(), baglanti, parca));
    }
    out
}

/// ORCID gövdesinden (ad-soyad, profil-url, profil-notu) çıkarır.
pub(crate) fn parse_orcid(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("expanded-result").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: ORCID 5→8
    for it in arr.iter().take(8) {
        let kimlik = it.get("orcid-id").and_then(|x| x.as_str()).unwrap_or("");
        if kimlik.is_empty() {
            continue;
        }
        let ad = it.get("given-names").and_then(|x| x.as_str()).unwrap_or("");
        let soyad = it.get("family-names").and_then(|x| x.as_str()).unwrap_or("");
        let tam = format!("{} {}", ad, soyad).trim().to_string();
        if tam.is_empty() {
            continue;
        }
        out.push((
            tam,
            format!("https://orcid.org/{}", kimlik),
            "ORCID araştırmacı profili".to_string(),
        ));
    }
    out
}

/// GDELT gövdesinden (başlık, url, domain+tarih) çıkarır — articles yoksa boş döner.
pub(crate) fn parse_gdelt(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("articles").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: GDELT 10→20
    for it in arr.iter().take(20) {
        let (baslik, baglanti) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if baslik.trim().is_empty() || baglanti.is_empty() {
            continue;
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let (alan_adi, tarih) = (
            it.get("domain").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("seendate").and_then(|x| x.as_str()).unwrap_or(""),
        );
        let parca = match (alan_adi.is_empty(), tarih.is_empty()) {
            (true, true) => "GDELT haberi".to_string(),
            (true, false) => tarih.to_string(),
            (false, true) => alan_adi.to_string(),
            (false, false) => format!("{} · {}", alan_adi, tarih),
        };
        out.push((baslik.to_string(), baglanti.to_string(), parca));
    }
    out
}

/// Open Library gövdesinden (kitap-başlığı, eser-url, yazar+yıl) çıkarır.
pub(crate) fn parse_openlib(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("docs").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: OpenLib 8→15
    for it in arr.iter().take(15) {
        let (anahtar, baslik) = (
            it.get("key").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if anahtar.is_empty() || baslik.trim().is_empty() {
            continue;
        }
        let yazarlar: Vec<String> = it
            .get("author_name")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|y| y.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let yil = it.get("first_publish_year").and_then(|x| x.as_i64()).unwrap_or(0);
        let parca = match (yazarlar.is_empty(), yil > 0) {
            (true, false) => "Open Library kitabı".to_string(),
            (true, true) => format!("ilk baskı {}", yil),
            (false, false) => yazarlar.join(", "),
            (false, true) => format!("{} · ilk baskı {}", yazarlar.join(", "), yil),
        };
        out.push((
            baslik.to_string(),
            format!("https://openlibrary.org{}", anahtar),
            parca,
        ));
    }
    out
}

/// WikiAra gövdesinden (başlık, curid-url, açıklama) çıkarır — snipetteki vurgu temizlenir.
pub(crate) fn parse_wikiara(body: &str, dil: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: WikiAra 6→10
    for it in arr.iter().take(10) {
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let kimlik = it.get("pageid").and_then(|x| x.as_u64()).unwrap_or(0);
        if kimlik == 0 {
            continue;
        }
        let ham = it.get("snippet").and_then(|x| x.as_str()).unwrap_or("");
        let ozet: String = strip_tags(ham).chars().take(400).collect();
        out.push((
            baslik.to_string(),
            format!("https://{}.wikipedia.org/?curid={}", dil, kimlik),
            ozet,
        ));
        // limit artışı: WikiAra 6→10
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// Nominatim gövdesinden (yer-adı, osm-url, enlem+boylam) çıkarır — dizi yoksa boş.
pub(crate) fn parse_nominatim(body: &str, sorgu: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: Nominatim 5→8
    for it in arr.iter().take(8) {
        let ad = it.get("display_name").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() {
            continue;
        }
        let enlem = it
            .get("lat")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .or_else(|| it.get("lat").and_then(|x| x.as_f64()).map(|n| n.to_string()))
            .unwrap_or_default();
        let boylam = it
            .get("lon")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .or_else(|| it.get("lon").and_then(|x| x.as_f64()).map(|n| n.to_string()))
            .unwrap_or_default();
        if enlem.is_empty() || boylam.is_empty() {
            continue;
        }
        out.push((
            ad.to_string(),
            format!("https://www.openstreetmap.org/search?query={}", enc(sorgu)),
            format!("{}, {}", enlem, boylam),
        ));
        // limit artışı: Nominatim 5→8
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 48) Google Books — kitap araması (anahtarsız).
pub(crate) fn parse_gbooks(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("items").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let vi = it.get("volumeInfo").unwrap_or(it);
        let baslik = vi.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let baglanti = vi.get("infoLink").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() || baglanti.is_empty() {
            continue;
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let yazarlar: Vec<String> = vi
            .get("authors")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|y| y.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let aciklama = vi.get("description").and_then(|x| x.as_str()).unwrap_or("");
        let kisalt: String = aciklama.chars().take(300).collect();
        let parca = match (yazarlar.is_empty(), kisalt.is_empty()) {
            (true, true) => "Google Books kitabı".to_string(),
            (true, false) => kisalt,
            (false, true) => yazarlar.join(", "),
            (false, false) => format!("{} · {}", yazarlar.join(", "), kisalt),
        };
        out.push((baslik.to_string(), baglanti.to_string(), parca));
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// 49) Europe PMC — biyomedikal makaleler (anahtarsız).
pub(crate) fn parse_europepmc(body: &str, sorgu: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("resultList")
        .and_then(|r| r.get("result"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let doi = it.get("doi").and_then(|x| x.as_str()).unwrap_or("").trim();
        let baglanti = if doi.is_empty() {
            format!("https://europepmc.org/search?query={}", enc(sorgu))
        } else {
            let temiz = doi
                .trim_start_matches("https://doi.org/")
                .trim_start_matches("http://doi.org/")
                .trim_start_matches("doi:");
            format!("https://doi.org/{}", temiz)
        };
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let yazar = it.get("authorString").and_then(|x| x.as_str()).unwrap_or("");
        let parca = if yazar.trim().is_empty() {
            "Europe PMC makalesi".to_string()
        } else {
            yazar.chars().take(300).collect()
        };
        out.push((baslik.to_string(), baglanti, parca));
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// PubMed esearch gövdesinden PMID listesini çıkarır — idlist yoksa boş döner.
pub(crate) fn parse_pubmed_ids(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("esearchresult")
        .and_then(|r| r.get("idlist"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for x in arr.iter().take(8) {
        if let Some(s) = x.as_str() {
            if s.trim().is_empty() {
                continue;
            }
            out.push(s.to_string());
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

/// PubMed esummary gövdesinden (başlık, pubmed-url, dergi+tarih) çıkarır.
pub(crate) fn parse_pubmed_summary(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(obj) = v.get("result").and_then(|x| x.as_object()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (kimlik, it) in obj.iter() {
        if kimlik == "uids" {
            continue;
        }
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let baglanti = format!("https://pubmed.ncbi.nlm.nih.gov/{}/", kimlik);
        let dergi = it.get("fulljournalname").and_then(|x| x.as_str()).unwrap_or("");
        let tarih = it.get("pubdate").and_then(|x| x.as_str()).unwrap_or("");
        let parca = match (dergi.trim().is_empty(), tarih.trim().is_empty()) {
            (true, true) => "PubMed kaydı".to_string(),
            (true, false) => tarih.to_string(),
            (false, true) => dergi.to_string(),
            (false, false) => format!("{} · {}", dergi, tarih),
        };
        out.push((baslik.to_string(), baglanti, parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// Sözlük gövdesinden (kelime, tanım-url, ilk-2-tanım) çıkarır — dizi yoksa boş döner.
pub(crate) fn parse_dictionary(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(3) {
        let kelime = it.get("word").and_then(|x| x.as_str()).unwrap_or("");
        if kelime.trim().is_empty() {
            continue;
        }
        let mut tanimlar: Vec<String> = Vec::new();
        if let Some(anlamlar) = it.get("meanings").and_then(|x| x.as_array()) {
            for anlam in anlamlar.iter() {
                if let Some(tanim_dizisi) = anlam.get("definitions").and_then(|x| x.as_array()) {
                    for t in tanim_dizisi.iter() {
                        if let Some(cumle) = t.get("definition").and_then(|x| x.as_str()) {
                            if cumle.trim().is_empty() {
                                continue;
                            }
                            tanimlar.push(cumle.trim().to_string());
                            if tanimlar.len() >= 2 {
                                break;
                            }
                        }
                    }
                }
                if tanimlar.len() >= 2 {
                    break;
                }
            }
        }
        if tanimlar.is_empty() {
            continue;
        }
        out.push((
            kelime.to_string(),
            format!("https://en.wiktionary.org/wiki/{}", enc(kelime)),
            tanimlar.join(" · ").chars().take(300).collect(),
        ));
        if out.len() >= 3 {
            break;
        }
    }
    out
}

/// Commons gövdesinden (başlık, curid-url, açıklama) çıkarır — WikiAra ile aynı şema.
pub(crate) fn parse_commons(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let kimlik = it.get("pageid").and_then(|x| x.as_u64()).unwrap_or(0);
        if kimlik == 0 {
            continue;
        }
        let ham = it.get("snippet").and_then(|x| x.as_str()).unwrap_or("");
        let ozet: String = strip_tags(ham).chars().take(400).collect();
        out.push((baslik.to_string(), format!("https://commons.wikimedia.org/?curid={}", kimlik), ozet));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// Fandom gövdesinden (etiketli-başlık, curid-url, açıklama) çıkarır.
pub(crate) fn parse_fandom(body: &str, wiki: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(3) {
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if baslik.trim().is_empty() {
            continue;
        }
        let kimlik = it.get("pageid").and_then(|x| x.as_u64()).unwrap_or(0);
        if kimlik == 0 {
            continue;
        }
        let ham = it.get("snippet").and_then(|x| x.as_str()).unwrap_or("");
        let ozet: String = strip_tags(ham).chars().take(400).collect();
        out.push((
            format!("[{}] {}", wiki, baslik),
            format!("https://{}.fandom.com/?curid={}", wiki, kimlik),
            ozet,
        ));
        if out.len() >= 3 {
            break;
        }
    }
    out
}

/// Arşiv gövdesinden (başlık, detay-url, tür+a açıklama) çıkarır.
pub(crate) fn parse_intarchive(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("response")
        .and_then(|r| r.get("docs"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let (kimlik, baslik) = (
            it.get("identifier").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if kimlik.trim().is_empty() || baslik.trim().is_empty() {
            continue;
        }
        let (tur, acik) = (
            it.get("mediatype").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        let parca = match (tur.trim().is_empty(), acik.trim().is_empty()) {
            (true, true) => "Internet Archive kaydı".to_string(),
            (true, false) => acik.chars().take(300).collect(),
            (false, true) => tur.to_string(),
            (false, false) => format!("{} · {}", tur, acik.chars().take(280).collect::<String>()),
        };
        out.push((baslik.to_string(), format!("https://archive.org/details/{}", kimlik), parca));
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// Gutendex gövdesinden (kitap-başlığı, gutenberg-url, yazarlar) çıkarır — results yoksa boş döner.
pub(crate) fn parse_gutendex(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let kimlik = it
            .get("id")
            .and_then(|x| x.as_u64())
            .map(|n| n.to_string())
            .or_else(|| it.get("id").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        if kimlik.trim().is_empty() || baslik.trim().is_empty() {
            continue;
        }
        let yazarlar: Vec<String> = it
            .get("authors")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|y| y.get("name").and_then(|x| x.as_str()))
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let parca = if yazarlar.is_empty() {
            "Gutendex kitabı".to_string()
        } else {
            yazarlar.join(", ")
        };
        out.push((
            baslik.to_string(),
            format!("https://www.gutenberg.org/ebooks/{}", kimlik),
            parca,
        ));
        if out.len() >= 8 {
            break;
        }
    }
    out
}
