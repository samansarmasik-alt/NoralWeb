//! media ayrıştırıcıları.

use super::search_engines::BAD_EXT;
use super::super::strip_tags;

/// ytInitialData JSON bloğunu dengeli-süslü taramayla çıkarır (dize-duyarlı).
pub(crate) fn yt_json_al(body: &str) -> Option<serde_json::Value> {
    let anahtar = body.find("ytInitialData")?;
    let bas = body[anahtar..].find('{').map(|i| anahtar + i)?;
    let b = body.as_bytes();
    let mut derinlik: i32 = 0;
    let mut dize = false;
    let mut kacis = false;
    let mut i = bas;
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
                let dilim = body.get(bas..=i)?;
                return serde_json::from_str(dilim).ok();
            }
        }
        i += 1;
    }
    None
}

/// videoRenderer düğümlerini özyineli tara (başlık, url, kanal).
pub(crate) fn yt_gezin(v: &serde_json::Value, out: &mut Vec<(String, String, String)>) {
    // limit artışı: YouTube 8→16
    if out.len() >= 16 {
        return;
    }
    match v {
        serde_json::Value::Array(a) => {
            for x in a {
                if out.len() >= 16 {
                    break;
                }
                yt_gezin(x, out);
            }
        }
        serde_json::Value::Object(m) => {
            if let Some(vr) = m.get("videoRenderer") {
                if let Some(o) = vr.as_object() {
                    let kimlik = o.get("videoId").and_then(|x| x.as_str()).unwrap_or("");
                    let baslik = o
                        .get("title")
                        .and_then(|t| {
                            t.get("runs")
                                .and_then(|r| r.as_array())
                                .and_then(|a| a.first())
                                .and_then(|r| r.get("text"))
                                .and_then(|x| x.as_str())
                                .map(|s| s.to_string())
                                .or_else(|| {
                                    t.get("simpleText").and_then(|x| x.as_str()).map(|s| s.to_string())
                                })
                                .or_else(|| {
                                    t.get("accessibility")
                                        .and_then(|a| a.get("accessibilityData"))
                                        .and_then(|d| d.get("label"))
                                        .and_then(|x| x.as_str())
                                        .map(|s| s.to_string())
                                })
                        })
                        .unwrap_or_default();
                    if !kimlik.is_empty() && !baslik.trim().is_empty() {
                        let kanal = o
                            .get("ownerText")
                            .and_then(|t| t.get("runs"))
                            .and_then(|r| r.as_array())
                            .and_then(|a| a.first())
                            .and_then(|r| r.get("text"))
                            .and_then(|x| x.as_str())
                            .or_else(|| {
                                o.get("longBylineText")
                                    .and_then(|t| t.get("runs"))
                                    .and_then(|r| r.as_array())
                                    .and_then(|a| a.first())
                                    .and_then(|r| r.get("text"))
                                    .and_then(|x| x.as_str())
                            })
                            .unwrap_or("YouTube videosu")
                            .to_string();
                        out.push((
                            baslik.trim().to_string(),
                            format!("https://www.youtube.com/watch?v={}", kimlik),
                            kanal,
                        ));
                    }
                }
            }
            // limit artışı: YouTube 8→16
            if out.len() >= 16 {
                return;
            }
            for (_, x) in m.iter() {
                if out.len() >= 16 {
                    break;
                }
                yt_gezin(x, out);
            }
        }
        _ => {}
    }
}

/// YouTube gövdesinden video adayları — ytInitialData yoksa boş döner.
pub(crate) fn parse_youtube(body: &str) -> Vec<(String, String, String)> {
    if !body.contains("ytInitialData") {
        return Vec::new();
    }
    let Some(kok) = yt_json_al(body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    yt_gezin(&kok, &mut out);
    out
}

/// Reddit gövdesinden (başlık, url, alt-bilgi) çıkarır — children yoksa boş.
/// self-post ise permalinkten kurulur, yoksa url aynen alınır.
pub(crate) fn parse_reddit(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("data")
        .and_then(|d| d.get("children"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: Reddit 8→12
    for cocuk in arr.iter().take(12) {
        let it = cocuk.get("data").unwrap_or(cocuk);
        let (baslik, oz, bag, alt) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("selftext").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("subreddit").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if baslik.trim().is_empty() {
            continue;
        }
        let kalici = it.get("permalink").and_then(|x| x.as_str()).unwrap_or("");
        let kendine = it.get("is_self").and_then(|x| x.as_bool()).unwrap_or(false);
        let mut url = bag.to_string();
        if kendine || url.is_empty() {
            if kalici.is_empty() {
                continue;
            }
            url = format!("https://www.reddit.com{}", kalici);
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let dl = url.to_lowercase();
        if BAD_EXT.iter().any(|e| dl.contains(e)) {
            continue;
        }
        let parca = if oz.trim().is_empty() {
            if alt.is_empty() {
                "Reddit gönderisi".to_string()
            } else {
                format!("r/{} · Reddit", alt)
            }
        } else {
            let kisalt: String = strip_tags(oz).chars().take(300).collect();
            if alt.is_empty() {
                kisalt
            } else {
                format!("{} · r/{}", kisalt, alt)
            }
        };
        out.push((strip_tags(baslik), url, parca));
        // limit artışı: Reddit 8→12
        if out.len() >= 12 {
            break;
        }
    }
    out
}

/// Deezer gövdesinden (şarkı-başlığı, link, tür+sanatçı) çıkarır — data yoksa boş.
pub(crate) fn parse_deezer(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // limit artışı: Deezer 5→8
    for it in arr.iter().take(8) {
        let (baslik, bag, tur) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("link").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("type").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if baslik.is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let sanatci = it
            .get("artist")
            .and_then(|a| a.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let tam = if sanatci.is_empty() {
            baslik.to_string()
        } else {
            format!("{} – {}", baslik, sanatci)
        };
        let parca = if sanatci.is_empty() && tur.is_empty() {
            "Deezer kaydı".to_string()
        } else if tur.is_empty() {
            sanatci.to_string()
        } else if sanatci.is_empty() {
            format!("Deezer {}", tur)
        } else {
            format!("Deezer {} · {}", tur, sanatci)
        };
        out.push((tam, bag.to_string(), parca));
        // limit artışı: Deezer 5→8
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 59) iTunes — podcast + müzik gövdesinden (parça, sanatçı, bağlantı) çıkarır.
pub(crate) fn parse_itunes(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let parca_adi = it.get("trackName").and_then(|x| x.as_str()).unwrap_or("");
        let derleme = it
            .get("collectionName")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let sanatci = it.get("artistName").and_then(|x| x.as_str()).unwrap_or("");
        let baglanti = it
            .get("trackViewUrl")
            .and_then(|x| x.as_str())
            .or_else(|| it.get("collectionViewUrl").and_then(|x| x.as_str()))
            .unwrap_or("");
        if baglanti.is_empty() {
            continue;
        }
        if !(baglanti.starts_with("http://") || baglanti.starts_with("https://")) {
            continue;
        }
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        // Parça adı yoksa derleme adına düş — ikisi de yoksa atla.
        let baslik = if parca_adi.trim().is_empty() {
            if derleme.trim().is_empty() {
                continue;
            }
            if sanatci.trim().is_empty() {
                derleme.to_string()
            } else {
                format!("{} – {}", derleme, sanatci)
            }
        } else if sanatci.trim().is_empty() {
            parca_adi.to_string()
        } else {
            format!("{} – {}", parca_adi, sanatci)
        };
        let parca = if derleme.trim().is_empty() {
            if sanatci.trim().is_empty() {
                "iTunes kaydı".to_string()
            } else {
                sanatci.to_string()
            }
        } else {
            derleme.chars().take(300).collect()
        };
        out.push((baslik, baglanti.to_string(), parca));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// MusicBrainz gövdesinden (sanatçı-adı, detay-url, not) çıkarır — artists yoksa boş döner.
pub(crate) fn parse_musicbrainz(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("artists").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let ad = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let kimlik = it.get("id").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() || kimlik.trim().is_empty() {
            continue;
        }
        let ulke = it.get("country").and_then(|x| x.as_str()).unwrap_or("");
        let baslik = if ulke.trim().is_empty() {
            ad.to_string()
        } else {
            format!("{} ({})", ad, ulke)
        };
        let not = it.get("disambiguation").and_then(|x| x.as_str()).unwrap_or("");
        let parca = if not.trim().is_empty() {
            "MusicBrainz sanatçısı".to_string()
        } else {
            not.chars().take(300).collect()
        };
        out.push((baslik, format!("https://musicbrainz.org/artist/{}", kimlik), parca));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// TVMaze kişi gövdesinden (ad, url, doğum-tarihi) çıkarır.
pub(crate) fn parse_tvmaze_people(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let kisi = it.get("person").unwrap_or(it);
        let (ad, bag) = (
            kisi.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            kisi.get("url").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let dusuk = bag.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let dogum = kisi.get("birthday").and_then(|x| x.as_str()).unwrap_or("");
        let parca = if dogum.trim().is_empty() {
            "TVMaze kişisi".to_string()
        } else {
            format!("TVMaze kişisi · {}", dogum)
        };
        out.push((ad.to_string(), bag.to_string(), parca));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// TVMaze dizi gövdesinden (ad, url, özet) çıkarır — summary HTML'i temizlenir.
pub(crate) fn parse_tvmaze_shows(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let dizi = it.get("show").unwrap_or(it);
        let (ad, bag, ozet) = (
            dizi.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            dizi.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            dizi.get("summary").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let dusuk = bag.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let parca = strip_tags(ozet).chars().take(300).collect::<String>();
        out.push((
            ad.to_string(),
            bag.to_string(),
            if parca.trim().is_empty() {
                "TVMaze dizisi".to_string()
            } else {
                parca
            },
        ));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// Dailymotion gövdesinden (başlık, url, açıklama) çıkarır — list yoksa boş döner.
pub(crate) fn parse_dailymotion(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("list").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let (baslik, bag, acik) = (
            it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if baslik.trim().is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let dusuk = bag.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        out.push((
            baslik.to_string(),
            bag.to_string(),
            if acik.trim().is_empty() {
                "Dailymotion videosu".to_string()
            } else {
                acik.chars().take(300).collect()
            },
        ));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// PeerTube (SepiaSearch) gövdesinden (ad, url, açıklama) çıkarır.
pub(crate) fn parse_peertube(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let (ad, bag, acik) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let dusuk = bag.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        out.push((
            ad.to_string(),
            bag.to_string(),
            if acik.trim().is_empty() {
                "PeerTube videosu".to_string()
            } else {
                acik.chars().take(300).collect()
            },
        ));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// Medium etiket RSS gövdesinden (başlık, url, açıklama) çıkarır — <item> yoksa boş döner.
pub(crate) fn parse_medium(body: &str) -> Vec<(String, String, String)> {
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
    while out.len() < 8 {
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
        let acik = alan(blok, "description");
        out.push((
            baslik,
            baglanti,
            if acik.trim().is_empty() {
                "Medium yazısı".to_string()
            } else {
                acik.chars().take(300).collect()
            },
        ));
    }
    out
}

/// Substack gövdesinden (yayın-adı, alt-url, açıklama) çıkarır — iki şemayı da dener.
pub(crate) fn parse_substack(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v
        .get("publications")
        .and_then(|x| x.as_array())
        .or_else(|| v.get("results").and_then(|x| x.as_array()))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let (ad, alt) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("subdomain").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || alt.trim().is_empty() {
            continue;
        }
        let acik = it.get("description").and_then(|x| x.as_str()).unwrap_or("");
        out.push((
            ad.to_string(),
            format!("https://{}.substack.com", alt),
            if acik.trim().is_empty() {
                "Substack yayını".to_string()
            } else {
                acik.chars().take(300).collect()
            },
        ));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// Odysee gövdesinden (başlık, odysee-url, kanal+a açıklama) çıkarır — dizi yoksa boş döner.
pub(crate) fn parse_odysee(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(10) {
        let ad = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let kimlik = it
            .get("claimId")
            .and_then(|x| x.as_str())
            .or_else(|| it.get("claim_id").and_then(|x| x.as_str()))
            .unwrap_or("");
        if ad.trim().is_empty() || kimlik.trim().is_empty() {
            continue;
        }
        let baslik = it.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let baslik = if baslik.trim().is_empty() { ad } else { baslik };
        if baslik.trim().is_empty() {
            continue;
        }
        let kanal = it.get("channel").and_then(|x| x.as_str()).unwrap_or("");
        let acik = it.get("description").and_then(|x| x.as_str()).unwrap_or("");
        let parca = match (kanal.trim().is_empty(), acik.trim().is_empty()) {
            (true, true) => "Odysee videosu".to_string(),
            (true, false) => acik.chars().take(300).collect(),
            (false, true) => kanal.to_string(),
            (false, false) => format!("{} · {}", kanal, acik.chars().take(280).collect::<String>()),
        };
        out.push((
            baslik.to_string(),
            format!("https://odysee.com/{}:{}", ad, kimlik),
            parca,
        ));
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// Mixcloud gövdesinden (etiketli-ad, url, tür-notu) çıkarır — data yoksa boş döner.
pub(crate) fn parse_mixcloud(body: &str, etiket: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let (ad, bag) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || bag.is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let parca = if etiket == "kullanıcı" {
            "Mixcloud kullanıcısı".to_string()
        } else {
            "Mixcloud yayını".to_string()
        };
        out.push((format!("[{}] {}", etiket, ad), bag.to_string(), parca));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// Radio gövdesinden (istasyon-adı, stream-url, etiket+ülke) çıkarır — dizi yoksa boş döner.
pub(crate) fn parse_radio(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let ad = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() {
            continue;
        }
        let coz = it.get("url_resolved").and_then(|x| x.as_str()).unwrap_or("");
        let ana = it.get("homepage").and_then(|x| x.as_str()).unwrap_or("");
        // Akış boşsa ana sayfaya düş — ikisi de boşsa atla.
        let bag = if coz.trim().is_empty() { ana } else { coz };
        if bag.trim().is_empty() {
            continue;
        }
        if !(bag.starts_with("http://") || bag.starts_with("https://")) {
            continue;
        }
        let etiket = it.get("tags").and_then(|x| x.as_str()).unwrap_or("");
        let ulke = it.get("country").and_then(|x| x.as_str()).unwrap_or("");
        let parca = match (etiket.trim().is_empty(), ulke.trim().is_empty()) {
            (true, true) => "Radyo istasyonu".to_string(),
            (true, false) => ulke.to_string(),
            (false, true) => etiket.chars().take(300).collect(),
            (false, false) => format!("{} · {}", etiket.chars().take(280).collect::<String>(), ulke),
        };
        out.push((ad.to_string(), bag.to_string(), parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}
