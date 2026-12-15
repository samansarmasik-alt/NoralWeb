//! media kaynak toplayıcıları.

use crate::research::Candidate;
use super::super::{enc, strip_tags};
use super::super::http::{agent, get_text, jar_get, jar_store, ua_rot, with_retry};
use super::super::parsers::*;

/// 14) Mastodon kişi arama (anahtarsız, resmi API).
pub(crate) fn src_mastodon(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: Mastodon 5→10
        "https://mastodon.social/api/v2/search?q={}&resolve=false&limit=10",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("accounts").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    // limit artışı: Mastodon 5→10
    for it in arr.iter().take(10) {
        let (user, disp, url, note, fol) = (
            it.get("acct").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("display_name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("url").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("note").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("followers_count").and_then(|x| x.as_u64()).unwrap_or(0),
        );
        if user.is_empty() || url.is_empty() {
            continue;
        }
        let title = if disp.is_empty() {
            format!("@{} (Mastodon)", user)
        } else {
            format!("{} · @{} (Mastodon)", disp, user)
        };
        let bio = strip_tags(note);
        out.push(Candidate {
            title,
            url: url.to_string(),
            snippet: format!(
                "{} · {} takipçi",
                bio.chars().take(160).collect::<String>(),
                fol
            ),
            source: "mastodon".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Mastodon({})", n));
    }
}

/// 15) Bluesky kişi arama (anahtarsız, resmi API).
pub(crate) fn src_bsky(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: Bluesky 5→10
        "https://public.api.bsky.app/xrpc/app.bsky.actor.searchActors?q={}&limit=10",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("actors").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    // limit artışı: Bluesky 5→10
    for it in arr.iter().take(10) {
        let (handle, disp, desc) = (
            it.get("handle").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("displayName").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if handle.is_empty() {
            continue;
        }
        let title = if disp.is_empty() {
            format!("@{} (Bluesky)", handle)
        } else {
            format!("{} · @{} (Bluesky)", disp, handle)
        };
        out.push(Candidate {
            title,
            url: format!("https://bsky.app/profile/{}", handle),
            snippet: if desc.is_empty() {
                "Bluesky profili".to_string()
            } else {
                desc.chars().take(200).collect()
            },
            source: "bluesky".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Bluesky({})", n));
    }
}

/// 31) YouTube arama (anahtarsız HTML, ytInitialData taraması).
pub(crate) fn src_youtube(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!("https://www.youtube.com/results?search_query={}", enc(query));
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "text/html")
            .set("Accept-Language", "tr-TR,tr;q=0.9")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    if !body.contains("ytInitialData") {
        return;
    }
    let mut n = 0;
    // limit artışı: YouTube 8→16
    for (ti, ur, sn) in parse_youtube(&body).into_iter().take(16) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn.chars().take(200).collect(),
            source: "youtube".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("YouTube({})", n));
    }
}

/// 44) Reddit arama (old.reddit + kavanoz: login'sız JSON'un son şansı).
pub(crate) fn src_reddit(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        // limit artışı: Reddit 8→12
        "https://old.reddit.com/search.json?q={}&limit=12&sort=relevance&raw_json=1",
        enc(query)
    );
    let Some(body) = with_retry(|| {
        let b = agent()
            .get(&url)
            .set("User-Agent", "NoralWeb/1.0 (by /u/noral)")
            .set("Accept", "application/json");
        match jar_get(&url) {
            Some(c) => b.set("Cookie", &c).call(),
            None => b.call(),
        }
        .map_err(Box::new)
    })
    .ok()
    .and_then(|r| {
        jar_store(&url, &r);
        r.into_string().ok()
    })
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Reddit 8→12
    for (ti, ur, sn) in parse_reddit(&body).into_iter().take(12) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "reddit".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Reddit({})", n));
    }
}

/// 46) Deezer müzik araması (anahtarsız JSON).
pub(crate) fn src_deezer(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: Deezer 5→8
        "https://api.deezer.com/search?q={}&limit=8",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_deezer(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "deezer".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Deezer({})", n));
    }
}

/// 59) iTunes podcast + müzik (iki istek tek fns, anahtarsız).
pub(crate) fn src_itunes(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let mut n = 0;
    if let Some(body) = get_text(&format!(
        "https://itunes.apple.com/search?term={}&media=podcast&entity=podcast&limit=5&country=US",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_itunes(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "itunes".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if let Some(body) = get_text(&format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=5&country=US",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_itunes(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "itunes".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if n > 0 {
        sources.push(format!("iTunes({})", n));
    }
}

/// 63) MusicBrainz sanatçı araması (kibar UA + tek atış, retry yok).
pub(crate) fn src_musicbrainz(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        "https://musicbrainz.org/ws/2/artist/?query={}&fmt=json&limit=5",
        enc(query)
    );
    // ua_rot kullanılmaz + with_retry yok (1req/sn kuralı, ban yememek için).
    let Some(body) = agent()
        .get(&url)
        .set("User-Agent", "NoralWeb/0.34 (noralweb@example.com)")
        .set("Accept", "application/json")
        .call()
        .ok()
        .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_musicbrainz(&body).into_iter().take(5) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "musicbrainz".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("MusicBrainz({})", n));
    }
}

/// 64) TVMaze kişi+dizi (çift istek), anahtarsız.
pub(crate) fn src_tvmaze(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let mut n = 0;
    if let Some(body) = get_text(&format!("https://api.tvmaze.com/search/people?q={}", enc(query))) {
        for (ti, ur, sn) in parse_tvmaze_people(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "tvmaze".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if let Some(body) = get_text(&format!("https://api.tvmaze.com/search/shows?q={}", enc(query))) {
        for (ti, ur, sn) in parse_tvmaze_shows(&body).into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "tvmaze".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if n > 0 {
        sources.push(format!("TVMaze({})", n));
    }
}

/// 65) Dailymotion video araması (anahtarsız).
pub(crate) fn src_dailymotion(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://api.dailymotion.com/videos?search={}&limit=5&fields=id,title,url,description",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_dailymotion(&body).into_iter().take(5) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "dailymotion".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Dailymotion({})", n));
    }
}

/// 66) PeerTube video araması (SepiaSearch, anahtarsız).
pub(crate) fn src_peertube(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://sepiasearch.org/api/v1/search/videos?search={}&page=1",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_peertube(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "peertube".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("PeerTube({})", n));
    }
}

/// 71) Medium etiket akışı (anahtarsız RSS).
pub(crate) fn src_medium(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // Etiket: küçükharf + boşluklar tireye çevrilir.
    let etiket = query.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-");
    if etiket.trim().is_empty() {
        return;
    }
    let Some(body) = get_text(&format!("https://medium.com/feed/tag/{}", enc(&etiket))) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_medium(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "medium".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Medium({})", n));
    }
}

/// 72) Substack yayın araması (kırılgan, best-effort).
pub(crate) fn src_substack(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!("https://substack.com/api/v1/publication/search?query={}", enc(query));
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json")
            .set("Referer", "https://substack.com/")
            .set("Origin", "https://substack.com/")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    // Boşsa sessiz dönülür.
    if body.trim().is_empty() {
        return;
    }
    let mut n = 0;
    for (ti, ur, sn) in parse_substack(&body).into_iter().take(5) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "substack".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Substack({})", n));
    }
}

/// 74) Odysee video araması (lighthouse, anahtarsız).
pub(crate) fn src_odysee(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://lighthouse.odysee.tv/search?s={}&size=10&from=0&include=channel,title,description,duration&mediaType=video",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_odysee(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "odysee".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Odysee({})", n));
    }
}

/// 75) Mixcloud kullanıcı+yayın araması (çift istek, anahtarsız).
pub(crate) fn src_mixcloud(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let mut n = 0;
    if let Some(body) = get_text(&format!(
        "https://api.mixcloud.com/search/?q={}&type=user",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_mixcloud(&body, "kullanıcı").into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "mixcloud".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if let Some(body) = get_text(&format!(
        "https://api.mixcloud.com/search/?q={}&type=cloudcast",
        enc(query)
    )) {
        for (ti, ur, sn) in parse_mixcloud(&body, "yayın").into_iter().take(5) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "mixcloud".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if n > 0 {
        sources.push(format!("Mixcloud({})", n));
    }
}

/// 76) Radio-Browser istasyon araması (özel UA şart, anahtarsız).
pub(crate) fn src_radio(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        "https://de1.api.radio-browser.info/json/stations/search?name={}&limit=8&hidebroken=true",
        enc(query)
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", "NoralWeb/0.37 (noralweb@example.com)")
            .set("Accept", "application/json")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_radio(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "radio".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Radio({})", n));
    }
}
