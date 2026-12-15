//! packages ayrıştırıcıları.

use super::search_engines::BAD_EXT;
/// 51) GitLab — proje araması (anahtarsız, çıplak dizi).
pub(crate) fn parse_gitlab(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let (ad, bag, acik) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("web_url").and_then(|x| x.as_str()).unwrap_or(""),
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
        let parca = if acik.trim().is_empty() {
            "GitLab projesi".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        out.push((ad.to_string(), bag.to_string(), parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 52) Docker Hub — imaj araması (anahtarsız).
pub(crate) fn parse_dockerhub(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let ad = it.get("repo_name").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() {
            continue;
        }
        let acik = it
            .get("short_description")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let parca = if acik.trim().is_empty() {
            "Docker Hub imajı".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        out.push((
            ad.to_string(),
            format!("https://hub.docker.com/r/{}", ad),
            parca,
        ));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 53) Hugging Face — model + veri seti gövdesinden (kimlik, beğeni, etiket) çıkarır.
pub(crate) fn parse_hf(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let kimlik = it.get("id").and_then(|x| x.as_str()).unwrap_or("");
        if kimlik.trim().is_empty() {
            continue;
        }
        let begeni = it.get("likes").and_then(|x| x.as_u64()).unwrap_or(0);
        let etiketler: Vec<String> = it
            .get("tags")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|t| t.as_str())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        let parca = match (etiketler.is_empty(), begeni == 0) {
            (true, true) => "Hugging Face kaydı".to_string(),
            (true, false) => format!("♥ {} beğeni", begeni),
            (false, true) => etiketler.join(", "),
            (false, false) => format!("♥ {} · {}", begeni, etiketler.join(", ")),
        };
        out.push((
            kimlik.to_string(),
            format!("https://huggingface.co/{}", kimlik),
            parca,
        ));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// 54) Codeberg — repo araması (sarmalayıcılı data, anahtarsız).
pub(crate) fn parse_codeberg(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let (ad, bag, acik) = (
            it.get("full_name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("html_url").and_then(|x| x.as_str()).unwrap_or(""),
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
        let parca = if acik.trim().is_empty() {
            "Codeberg reposu".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        out.push((ad.to_string(), bag.to_string(), parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 55) Maven Central — Java paketi araması (anahtarsız).
pub(crate) fn parse_maven(body: &str) -> Vec<(String, String, String)> {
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
    for it in arr.iter().take(8) {
        let (g, a) = (
            it.get("g").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("a").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if g.trim().is_empty() || a.trim().is_empty() {
            continue;
        }
        let surum = it
            .get("latestVersion")
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let baglanti = if surum.is_empty() {
            format!("https://central.sonatype.com/artifact/{}/{}", g, a)
        } else {
            format!("https://central.sonatype.com/artifact/{}/{}/{}", g, a, surum)
        };
        let parca = if surum.is_empty() {
            "Maven paketi".to_string()
        } else {
            format!("Maven · {}", surum)
        };
        out.push((format!("{}:{}", g, a), baglanti, parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 56) RubyGems — gem araması (anahtarsız, çıplak dizi).
pub(crate) fn parse_rubygems(body: &str) -> Vec<(String, String, String)> {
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
        let surum = it.get("version").and_then(|x| x.as_str()).unwrap_or("");
        let ham = it.get("project_uri").and_then(|x| x.as_str()).unwrap_or("");
        let baglanti = if ham.starts_with("http://") || ham.starts_with("https://") {
            ham.to_string()
        } else {
            format!("https://rubygems.org/gems/{}", ad)
        };
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let bilgi = it.get("info").and_then(|x| x.as_str()).unwrap_or("");
        let parca = if bilgi.trim().is_empty() {
            "Ruby gemi".to_string()
        } else {
            bilgi.chars().take(300).collect()
        };
        let baslik = if surum.is_empty() {
            ad.to_string()
        } else {
            format!("{} {}", ad, surum)
        };
        out.push((baslik, baglanti, parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 57) Packagist — PHP paketi araması (anahtarsız).
pub(crate) fn parse_packagist(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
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
        let parca = if acik.trim().is_empty() {
            "Packagist paketi".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        out.push((ad.to_string(), bag.to_string(), parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 58) Hex — Elixir paketi araması (anahtarsız, çıplak dizi).
pub(crate) fn parse_hex(body: &str) -> Vec<(String, String, String)> {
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
        let acik = it
            .get("meta")
            .and_then(|m| m.get("description"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let parca = if acik.trim().is_empty() {
            "Hex paketi".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        out.push((
            ad.to_string(),
            format!("https://hex.pm/packages/{}", ad),
            parca,
        ));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// NuGet index gövdesinden sorgu adresini çözer — bulamazsa None döner.
pub(crate) fn parse_nuget_index(body: &str) -> Option<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return None;
    };
    let arr = v.get("resources").and_then(|x| x.as_array())?;
    for it in arr.iter() {
        let eslesme = match it.get("@type") {
            Some(serde_json::Value::String(s)) => s == "SearchQueryService",
            Some(serde_json::Value::Array(a)) => a.iter().any(|x| x.as_str() == Some("SearchQueryService")),
            _ => false,
        };
        if eslesme {
            if let Some(adres) = it.get("@id").and_then(|x| x.as_str()) {
                if !adres.trim().is_empty() {
                    return Some(adres.to_string());
                }
            }
        }
    }
    None
}

/// NuGet sorgu gövdesinden (paket-adı, url, açıklama) çıkarır — data yoksa boş döner.
pub(crate) fn parse_nuget(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let ad = it.get("id").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() {
            continue;
        }
        let surum = it.get("version").and_then(|x| x.as_str()).unwrap_or("");
        let ham = it.get("projectUrl").and_then(|x| x.as_str()).unwrap_or("");
        let baglanti = if ham.starts_with("http://") || ham.starts_with("https://") {
            ham.to_string()
        } else {
            format!("https://www.nuget.org/packages/{}", ad)
        };
        let dusuk = baglanti.to_lowercase();
        if BAD_EXT.iter().any(|e| dusuk.contains(e)) {
            continue;
        }
        let acik = it.get("description").and_then(|x| x.as_str()).unwrap_or("");
        let parca = if acik.trim().is_empty() {
            "NuGet paketi".to_string()
        } else {
            acik.chars().take(300).collect()
        };
        let baslik = if surum.trim().is_empty() {
            ad.to_string()
        } else {
            format!("{} {}", ad, surum)
        };
        out.push((baslik, baglanti, parca));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// PubDev arama gövdesinden ilk 5 paket adını çıkarır.
pub(crate) fn parse_pubdev_search(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("packages").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(5) {
        let ad = it.get("package").and_then(|x| x.as_str()).unwrap_or("");
        if ad.trim().is_empty() {
            continue;
        }
        out.push(ad.to_string());
        if out.len() >= 5 {
            break;
        }
    }
    out
}

/// PubDev paket detayından (sürüm, açıklama) çıkarır — latest yoksa boş döner.
pub(crate) fn parse_pubdev_detail(body: &str) -> (String, String) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return (String::new(), String::new());
    };
    let Some(son) = v.get("latest") else {
        return (String::new(), String::new());
    };
    let surum = son.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let acik = son
        .get("pubspec")
        .and_then(|p| p.get("description"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    (surum, acik)
}

/// CoinGecko gövdesinden (para-adı, coin-url, sembol) çıkarır — coins yoksa boş döner.
pub(crate) fn parse_coingecko(body: &str) -> Vec<(String, String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(arr) = v.get("coins").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter().take(8) {
        let (ad, simge, kimlik) = (
            it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("symbol").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("id").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if ad.trim().is_empty() || kimlik.trim().is_empty() {
            continue;
        }
        let baslik = if simge.trim().is_empty() {
            ad.to_string()
        } else {
            format!("{} ({})", ad, simge.to_uppercase())
        };
        out.push((
            baslik,
            format!("https://www.coingecko.com/en/coins/{}", kimlik),
            if simge.trim().is_empty() {
                "CoinGecko kripto kaydı".to_string()
            } else {
                format!("CoinGecko · {}", simge.to_uppercase())
            },
        ));
        if out.len() >= 8 {
            break;
        }
    }
    out
}
