//! knowledge kaynak toplayıcıları.

use crate::research::Candidate;
use super::super::{enc, strip_tags};
use super::super::http::{agent, agent_long, get_text, ua_rot, with_retry};
use super::super::parsers::*;

/// 2) Wikipedia opensearch (TR + EN).
pub(crate) fn src_wiki_os(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    for lang in ["tr", "en"] {
        let Some(body) = get_text(&format!(
            "https://{}.wikipedia.org/w/api.php?action=opensearch&search={}&limit=6&namespace=0&format=json",
            lang,
            enc(query)
        )) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
            continue;
        };
        let (Some(t), Some(d), Some(u)) = (
            v.get(1).and_then(|x| x.as_array()),
            v.get(2).and_then(|x| x.as_array()),
            v.get(3).and_then(|x| x.as_array()),
        ) else {
            continue;
        };
        // Uzak diziler farklı boyda olabilir — en kısa boya kırp, OOB panic imkansız olsun.
        let n = t.len().min(d.len()).min(u.len()).min(6);
        for i in 0..n {
            let (ti, de, ur) = (
                t[i].as_str().unwrap_or(""),
                d[i].as_str().unwrap_or(""),
                u[i].as_str().unwrap_or(""),
            );
            if ti.is_empty() || ur.is_empty() {
                continue;
            }
            out.push(Candidate {
                title: ti.to_string(),
                url: ur.to_string(),
                snippet: if de.is_empty() {
                    "Wikipedia maddesi".to_string()
                } else {
                    de.to_string()
                },
                source: "wikipedia".into(),
                depth: 0,
                page: String::new(),
            });
        }
        if n > 0 {
            sources.push(format!("Wikipedia-{}({})", lang, n));
        }
        if lang == "tr" && n > 0 {
            break;
        }
    }
}

/// Wikipedia tam-metin arama gövdelerini TR + EN paralel çeker (tek aramada en fazla 2 istek).
fn fetch_wiki_search_bodies_with<F>(query: &str, url_for_lang: F) -> [(&'static str, Option<String>); 2]
where
    F: Fn(&str, &str) -> String + Sync,
{
    let q_enc = enc(query);
    std::thread::scope(|s| {
        let tr = s.spawn(|| get_text(&url_for_lang("tr", &q_enc)));
        let en = s.spawn(|| get_text(&url_for_lang("en", &q_enc)));
        [("tr", tr.join().ok().flatten()), ("en", en.join().ok().flatten())]
    })
}

fn fetch_wiki_search_bodies(query: &str) -> [(&'static str, Option<String>); 2] {
    fetch_wiki_search_bodies_with(query, |lang, q_enc| {
        format!(
            "https://{}.wikipedia.org/w/api.php?action=query&list=search&srsearch={}&srlimit=10&srnamespace=0&format=json&utf8=",
            lang, q_enc
        )
    })
}

fn emit_wiki_full_from_bodies(
    bodies: &[(&'static str, Option<String>); 2],
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) {
    for (lang, maybe_body) in bodies {
        let Some(body) = maybe_body else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
            continue;
        };
        let Some(arr) = v
            .get("query")
            .and_then(|q| q.get("search"))
            .and_then(|s| s.as_array())
        else {
            continue;
        };
        let mut n = 0;
        for it in arr.iter().take(8) {
            let (ti, sn) = (
                it.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("snippet").and_then(|x| x.as_str()).unwrap_or(""),
            );
            if ti.is_empty() {
                continue;
            }
            out.push(Candidate {
                title: ti.to_string(),
                url: format!(
                    "https://{}.wikipedia.org/wiki/{}",
                    lang,
                    enc(&ti.replace(' ', "_"))
                ),
                snippet: strip_tags(sn),
                source: "wikipedia".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
        if n > 0 && !sources.iter().any(|s| s.starts_with(&format!("WikiTam-{}", lang))) {
            sources.push(format!("WikiTam-{}({})", lang, n));
        }
        if *lang == "tr" && n >= 3 {
            break;
        }
    }
}

/// 3) Wikipedia tam-metin arama (opensearch'in kaçırdıklarını yakalar).
#[allow(dead_code)]
pub(crate) fn src_wiki_full(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let bodies = fetch_wiki_search_bodies(query);
    emit_wiki_full_from_bodies(&bodies, out, sources);
}

/// WikiTam + WikiAra paylaşımlı arama: TR ve EN birer kez paralel çekilir (4→2 istek).
pub(crate) fn src_wiki_combined_with<F>(
    query: &str,
    url_for_lang: F,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) where
    F: Fn(&str, &str) -> String + Sync,
{
    let bodies = fetch_wiki_search_bodies_with(query, url_for_lang);
    emit_wiki_full_from_bodies(&bodies, out, sources);
    emit_wikiara_from_bodies(&bodies, out, sources);
}

pub(crate) fn src_wiki_combined(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_wiki_combined_with(
        query,
        |lang, q_enc| {
            format!(
                "https://{}.wikipedia.org/w/api.php?action=query&list=search&srsearch={}&srlimit=10&srnamespace=0&format=json&utf8=",
                lang, q_enc
            )
        },
        out,
        sources,
    );
}

/// 7) Wikidata varlık arama (TR + EN) — kavram/kişi tanımlarında güçlü.
pub(crate) fn src_wikidata(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let mut n = 0;
    for lang in ["tr", "en"] {
        let Some(body) = get_text(&format!(
            "https://www.wikidata.org/w/api.php?action=wbsearchentities&search={}&language={}&limit=5&format=json",
            enc(query),
            lang
        )) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
            continue;
        };
        let Some(arr) = v.get("search").and_then(|x| x.as_array()) else {
            continue;
        };
        for it in arr.iter().take(5) {
            let (id, label, desc) = (
                it.get("id").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("label").and_then(|x| x.as_str()).unwrap_or(""),
                it.get("description").and_then(|x| x.as_str()).unwrap_or(""),
            );
            if id.is_empty() || label.is_empty() {
                continue;
            }
            out.push(Candidate {
                title: label.to_string(),
                url: format!("https://www.wikidata.org/wiki/{}", id),
                snippet: if desc.is_empty() {
                    "Wikidata kaydı".to_string()
                } else {
                    desc.to_string()
                },
                source: "wikidata".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
        if n >= 4 {
            break;
        }
    }
    if n > 0 {
        sources.push(format!("Wikidata({})", n));
    }
}

/// 10) OpenAlex — akademik makaleler (anahtarsız).
pub(crate) fn src_openalex(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: OpenAlex 5→10
        "https://api.openalex.org/works?search={}&per-page=10&mailto=noral@example.com",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("results").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    // limit artışı: OpenAlex 5→10
    for it in arr.iter().take(10) {
        let (ti, doi, year, cited) = (
            it.get("display_name").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("doi").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("publication_year").and_then(|x| x.as_i64()).unwrap_or(0),
            it.get("cited_by_count").and_then(|x| x.as_i64()).unwrap_or(0),
        );
        if ti.is_empty() || ti == "Unknown" {
            continue;
        }
        let url = if doi.is_empty() {
            it.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string()
        } else {
            format!("https://doi.org/{}", doi.trim_start_matches("https://doi.org/"))
        };
        if url.is_empty() {
            continue;
        }
        let authors: Vec<String> = it
            .get("authorships")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .take(3)
                    .filter_map(|au| {
                        au.get("author")
                            .and_then(|x| x.get("display_name"))
                            .and_then(|x| x.as_str())
                    })
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        out.push(Candidate {
            title: ti.to_string(),
            url,
            snippet: format!(
                "{} · {} · {} atıf",
                if authors.is_empty() {
                    "makale".to_string()
                } else {
                    authors.join(", ")
                },
                if year > 0 { year.to_string() } else { "?".into() },
                cited
            ),
            source: "akademik".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Akademik({})", n));
    }
}

/// 13) arXiv (XML tarama).
pub(crate) fn src_arxiv(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: arXiv 4→10
        "https://export.arxiv.org/api/query?search_query=all:{}&max_results=10&sortBy=relevance",
        enc(query)
    )) else {
        return;
    };
    if !body.contains("<entry>") {
        return;
    }
    let mut n = 0;
    let mut pos = 0;
    while n < 10 {
        let s = match body[pos..].find("<entry>") {
            Some(i) => pos + i + 7,
            None => break,
        };
        let e = body[s..].find("</entry>").map(|i| s + i).unwrap_or(body.len());
        let block = &body[s..e];
        pos = e + 8;
        let field = |tag: &str| {
            let o = format!("<{}>", tag);
            let c = format!("</{}>", tag);
            block
                .find(&o)
                .and_then(|a| block[a + o.len()..].find(&c).map(|z| (a + o.len(), a + o.len() + z)))
                .map(|(a, b)| block[a..b].split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default()
        };
        let title = field("title");
        // <id> yazarlarda da geçer — entry bloğunun ilk link/id'si makalenindir
        let id = field("id");
        let summary = field("summary");
        if title.is_empty() || !id.starts_with("http") {
            continue;
        }
        out.push(Candidate {
            title,
            url: id,
            snippet: summary.chars().take(300).collect::<String>(),
            source: "arxiv".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("arXiv({})", n));
    }
}

/// 20) DBpedia varlık arama (anahtarsız) — kavram/kişi tanımlarında güçlü.
pub(crate) fn src_dbpedia(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://lookup.dbpedia.org/api/search?query={}&format=json&maxResults=5",
        enc(query)
    )) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return;
    };
    let Some(arr) = v.get("docs").and_then(|x| x.as_array()) else {
        return;
    };
    let mut n = 0;
    for it in arr.iter().take(5) {
        let (label, comment, uri) = (
            it.get("label").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("comment").and_then(|x| x.as_str()).unwrap_or(""),
            it.get("uri").and_then(|x| x.as_str()).unwrap_or(""),
        );
        if label.is_empty() || uri.is_empty() {
            continue;
        }
        out.push(Candidate {
            title: strip_tags(label),
            url: uri.to_string(),
            snippet: strip_tags(comment).chars().take(300).collect(),
            source: "dbpedia".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("DBpedia({})", n));
    }
}

/// 30) GNews (Google News RSS) — haber araması (anahtarsız RSS).
pub(crate) fn src_gnews(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://news.google.com/rss/search?q={}&hl=tr&gl=TR&ceid=TR:tr",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    // limit artışı: GNews 10→20
    for (ti, ur, kaynak) in parse_gnews(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: kaynak,
            source: "gnews".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("GNews({})", n));
    }
}

/// 32) Semantic Scholar — akademik makale araması (anahtarsız).
pub(crate) fn src_semscholar(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: SemScholar 10→15
        "https://api.semanticscholar.org/graph/v1/paper/search?query={}&limit=15&fields=title,url,abstract,year,authors",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_semscholar(&body).into_iter().take(15) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "semscholar".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("SemScholar({})", n));
    }
}

/// 33) Crossref — akademik meta-veri araması (anahtarsız, kibar mailto).
pub(crate) fn src_crossref(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        // limit artışı: Crossref 8→15
        "https://api.crossref.org/works?query={}&rows=15&select=DOI,title,URL,published,author&mailto=noralweb@example.com",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_crossref(&body).into_iter().take(15) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "crossref".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Crossref({})", n));
    }
}

/// 34) ORCID kişi araması (Accept: application/json ŞART).
pub(crate) fn src_orcid(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // limit artışı: ORCID 5→8
    let url = format!("https://pub.orcid.org/v3.0/expanded-search/?q={}&rows=8", enc(query));
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json")
            .set("Accept-Charset", "utf-8")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: ORCID 5→8
    for (ti, ur, sn) in parse_orcid(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "orcid".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("ORCID({})", n));
    }
}

/// 35) GDELT haber araması (anahtarsız DOC API).
pub(crate) fn src_gdelt(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://api.gdeltproject.org/api/v2/doc/doc?query={}&mode=artlist&format=json&maxrecords=50",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    // limit artışı: GDELT 10→20
    for (ti, ur, sn) in parse_gdelt(&body).into_iter().take(20) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "gdelt".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("GDELT({})", n));
    }
}

/// 36) Open Library kitap araması (anahtarsız).
pub(crate) fn src_openlib(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // Yavaş uç: 6sn yerine uzun ajan (12sn) — get_text'e dokunulmaz, o diğerlerinindir.
    let Some(body) = with_retry(|| {
        agent_long()
            .get(&format!(
                // limit artışı: OpenLib 8→15
                "https://openlibrary.org/search.json?q={}&fields=key,title,author_name,first_publish_year&limit=15",
                enc(query)
            ))
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json, text/html")
            .set("Accept-Charset", "utf-8")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_openlib(&body).into_iter().take(15) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "openlib".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("OpenLib({})", n));
    }
}

fn emit_wikiara_from_bodies(
    bodies: &[(&'static str, Option<String>); 2],
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) {
    for (dil, maybe_body) in bodies {
        let Some(body) = maybe_body else {
            continue;
        };
        let mut n = 0;
        for (ti, ur, sn) in parse_wikiara(body, dil).into_iter().take(10) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "wikibul".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
        if n > 0 {
            sources.push(format!("WikiAra-{}({})", dil, n));
        }
    }
}

/// 45) WikiAra tam-metin (TR + EN) — ?curid= bağlantılı, iki etiketli.
#[allow(dead_code)]
pub(crate) fn src_wikiara(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let bodies = fetch_wiki_search_bodies(query);
    emit_wikiara_from_bodies(&bodies, out, sources);
}

/// 47) Nominatim yer araması (anahtarsız JSON, özel UA + tek istek).
pub(crate) fn src_nominatim(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let url = format!(
        // limit artışı: Nominatim 5→8
        "https://nominatim.openstreetmap.org/search?q={}&format=jsonv2&limit=8&accept-language=tr&email=noralweb@example.com",
        enc(query)
    );
    let Some(body) = with_retry(|| {
        agent()
            .get(&url)
            .set("User-Agent", "NoralWeb/1.0 (noralweb@example.com)")
            .set("Accept", "application/json")
            .call().map_err(Box::new)
    })
    .ok()
    .and_then(|r| r.into_string().ok())
    else {
        return;
    };
    let mut n = 0;
    // limit artışı: Nominatim 5→8
    for (ti, ur, sn) in parse_nominatim(&body, query).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "nominatim".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Nominatim({})", n));
    }
}

/// 48) Google Books (anahtarsız JSON).
pub(crate) fn src_gbooks(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://www.googleapis.com/books/v1/volumes?q={}&maxResults=10",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_gbooks(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "gbooks".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("GBooks({})", n));
    }
}

/// 49) Europe PMC (anahtarsız JSON).
pub(crate) fn src_europepmc(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://www.ebi.ac.uk/europepmc/webservices/rest/search?query={}&format=json&resultType=lite&pageSize=10",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_europepmc(&body, query).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "europepmc".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("EuroPMC({})", n));
    }
}

/// 60) PubMed — 2 aşamalı (esearch→esummary), anahtarsız.
pub(crate) fn src_pubmed(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi?db=pubmed&term={}&retmode=json&retmax=8",
        enc(query)
    )) else {
        return;
    };
    let ids = parse_pubmed_ids(&body);
    // idlist boşsa 2. istek atılmaz.
    if ids.is_empty() {
        return;
    }
    let Some(body2) = get_text(&format!(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&id={}&retmode=json",
        ids.join(",")
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_pubmed_summary(&body2).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "pubmed".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("PubMed({})", n));
    }
}

/// 67) Sözlük tanım araması (anahtarsız, 404'te sessiz).
pub(crate) fn src_dictionary(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    // Çok kelimelide 404 döner — özel durum yazılmaz, sessiz boş dönülür.
    let Some(body) = get_text(&format!(
        "https://api.dictionaryapi.dev/api/v2/entries/en/{}",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_dictionary(&body).into_iter().take(3) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "dictionary".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Dictionary({})", n));
    }
}

/// 68) Commons dosya araması (anahtarsız).
pub(crate) fn src_commons(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://commons.wikimedia.org/w/api.php?action=query&list=search&srsearch={}&srlimit=8&format=json&utf8=",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_commons(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "commons".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Commons({})", n));
    }
}

/// 69) Fandom 3 wiki paralel araması (starwars+minecraft+marvel, anahtarsız).
pub(crate) fn src_fandom_with<F>(
    query: &str,
    url_for_wiki: F,
    out: &mut Vec<Candidate>,
    sources: &mut Vec<String>,
) where
    F: Fn(&str, &str) -> String + Sync,
{
    let q_enc = enc(query);
    let wikis = ["starwars", "minecraft", "marvel"];
    let results: Vec<(&str, Option<String>)> = std::thread::scope(|s| {
        let handles: Vec<_> = wikis
            .iter()
            .map(|&wiki| {
                let url = url_for_wiki(wiki, &q_enc);
                s.spawn(move || (wiki, get_text(&url)))
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut n = 0;
    for (wiki, maybe_body) in results {
        let Some(body) = maybe_body else {
            continue;
        };
        for (ti, ur, sn) in parse_fandom(&body, wiki).into_iter().take(3) {
            out.push(Candidate {
                title: ti,
                url: ur,
                snippet: sn,
                source: "fandom".into(),
                depth: 0,
                page: String::new(),
            });
            n += 1;
        }
    }
    if n > 0 {
        sources.push(format!("Fandom({})", n));
    }
}

pub(crate) fn src_fandom(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    src_fandom_with(
        query,
        |wiki, q_enc| {
            format!(
                "https://{}.fandom.com/api.php?action=query&list=search&srsearch={}&srlimit=3&format=json&utf8=",
                wiki, q_enc
            )
        },
        out,
        sources,
    );
}

/// 70) Internet Archive araması (output=json şart, anahtarsız).
pub(crate) fn src_intarchive(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!(
        "https://archive.org/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=description&fl[]=mediatype&rows=10&page=1&output=json",
        enc(query)
    )) else {
        return;
    };
    let mut n = 0;
    for (ti, ur, sn) in parse_intarchive(&body).into_iter().take(10) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "intarchive".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("IntArchive({})", n));
    }
}

/// 77) Gutendex kitap araması (kesintili servis — boşsa sessiz dön, anahtarsız).
pub(crate) fn src_gutendex(query: &str, out: &mut Vec<Candidate>, sources: &mut Vec<String>) {
    let Some(body) = get_text(&format!("https://gutendex.com/books?search={}", enc(query))) else {
        return;
    };
    // Kesintili servis — boş gövde sessiz döner.
    if body.trim().is_empty() {
        return;
    }
    let mut n = 0;
    for (ti, ur, sn) in parse_gutendex(&body).into_iter().take(8) {
        out.push(Candidate {
            title: ti,
            url: ur,
            snippet: sn,
            source: "gutendex".into(),
            depth: 0,
            page: String::new(),
        });
        n += 1;
    }
    if n > 0 {
        sources.push(format!("Gutendex({})", n));
    }
}
