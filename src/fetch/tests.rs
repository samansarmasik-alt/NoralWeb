use super::http::*;
use super::page::*;
use super::parsers::*;
use super::sources::*;
use super::*;

#[test]
fn win1254_turkce() {
    // ğ ı ş Ğ İ Ş ç ç → windows-1254 baytları (ş=FE, Ş=DE)
    let raw = vec![0xF0u8, 0xFD, 0xFE, 0xD0, 0xDD, 0xDE, 0xE7, 0xE7];
    assert_eq!(decode_body(raw), "ğışĞİŞçç");
}

#[test]
fn utf8_bozulmaz() {
    assert_eq!(decode_body("Berkcan Özbalci".as_bytes().to_vec()), "Berkcan Özbalci");
}

#[test]
fn meta_og() {
    let html = r#"<html><head><meta property="og:title" content="Başlık X"><meta name="description" content="Açıklama Y"><meta property="og:image" content="https://x.com/i.png"></head></html>"#;
    assert_eq!(meta_content(html, "property", "og:title"), "Başlık X");
    assert_eq!(meta_content(html, "name", "description"), "Açıklama Y");
    assert_eq!(meta_content(html, "property", "og:image"), "https://x.com/i.png");
    assert_eq!(meta_content(html, "property", "og:video"), "");
}

#[test]
fn ciplak_url() {
    let body = "bak şuraya https://ornek.com/sayfa ve devam";
    let u = bare_urls(body, "baska.com");
    assert_eq!(u, vec!["https://ornek.com/sayfa".to_string()]);
    // kendi hostu elenir
    let u2 = bare_urls("https://baska.com/a", "baska.com");
    assert!(u2.is_empty());
}

#[test]
fn searxng_parse() {
    // ekstra alanlar + eksik alanlar bir arada
    let body = r#"{"query":"test","results":[
        {"url":"https://a.com/1","title":"Başlık 1","content":"Açıklama 1","engine":"g1","extra":42},
        {"url":"https://b.com/2","title":"Başlık 2"},
        {"url":"","title":"Boş URL"},
        {"url":"https://c.com/3","title":""},
        {"url":"https://d.com/4","title":"Başlık 4","content":"","engine":"g2"}
    ],"suggestions":[],"unresponsive_engines":[]}"#;
    let r = parse_searxng(body);
    assert_eq!(r.len(), 3);
    assert_eq!(r[0], ("Başlık 1".to_string(), "https://a.com/1".to_string(), "Açıklama 1".to_string()));
    assert_eq!(r[1].2, "");
    assert_eq!(r[2].0, "Başlık 4".to_string());
    // boş results + bozuk gövde
    assert!(parse_searxng(r#"{"query":"x","results":[]}"#).is_empty());
    assert!(parse_searxng("bu json değil").is_empty());
    assert!(parse_searxng(r#"{"query":"x"}"#).is_empty());
}

#[test]
fn bing_parse() {
    // 1 direkt + 1 ck/a linkli b_algo bloğu
    let html = r#"<html><body><ol>
<li class="b_algo"><h2><a href="https://ornek.com/birinci">Birinci Başlık</a></h2><p>Birinci açıklama metni.</p></li>
<li class="b_algo"><h2><a href="/ck/a?!&&p=abc&u=a1aHR0cHM6Ly9leGFtcGxlLmNvbQ&m=xyz">İkinci Başlık</a></h2><p>İkinci açıklama.</p></li>
</ol></body></html>"#;
    let r = parse_bing_html(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://ornek.com/birinci");
    assert_eq!(r[0].2, "Birinci açıklama metni.");
    assert_eq!(r[1].0, "İkinci Başlık");
    assert_eq!(r[1].1, "https://example.com");
    assert_eq!(r[1].2, "İkinci açıklama.");
    // b_algo yoksa sessiz boş
    assert!(parse_bing_html("<html><body>sonuç yok</body></html>").is_empty());
    // çözülemez ck/a atlanır
    let kotu = r#"<li class="b_algo"><h2><a href="/ck/a?!&&p=x&u=a1!!!bozuk!!!&m=y">Kötü</a></h2><p>X</p></li>"#;
    assert!(parse_bing_html(kotu).is_empty());
}

#[test]
#[ignore]
fn duvar_canli() {
    // Duvar turu: kavanoz/old.reddit/e-posta yedekleri (hangisi yeşilse kardır).
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_yahoo("rust", &mut o, &mut s);
    println!("yahoo: {} aday", o.len());
    let mut o2 = Vec::new();
    let mut s2 = Vec::new();
    src_qwant("rust", &mut o2, &mut s2);
    println!("qwant: {} aday", o2.len());
    let mut o3 = Vec::new();
    let mut s3 = Vec::new();
    src_reddit("rust", &mut o3, &mut s3);
    println!("reddit: {} aday", o3.len());
    let mut o4 = Vec::new();
    let mut s4 = Vec::new();
    src_nominatim("ankara", &mut o4, &mut s4);
    println!("nominatim: {} aday", o4.len());
    assert!(
        !o.is_empty() || !o2.is_empty() || !o3.is_empty() || !o4.is_empty(),
        "duvar turu tamamen suskun"
    );
}

#[test]
#[ignore]
fn ddg_yedek_canli() {
    // html ucu challenge'lı sorguda lite yedeği devreye girmeli.
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_ddg_html("yenal tanoren", &mut o, &mut s);
    assert!(!o.is_empty(), "DDG lite yedeği sonuç dönmedi");
}

#[test]
#[ignore]
fn bing_p2_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_bing_p2("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Bing 2. sayfa sonuç dönmedi");
}

#[test]
fn ddg_lite_parse() {
    // lite örüntüsü: tek tırnaklı result-link + result-snippet hücresi.
    let html = "<html><body><table><tr><td><a rel=\"nofollow\" href=\"https://ornek.com/1\" class='result-link'>Birinci Başlık</a></td></tr><tr><td class='result-snippet'>Birinci açıklama.</td></tr><tr><td><a rel=\"nofollow\" href=\"//yenal.com/2\" class='result-link'>İkinci</a></td></tr></table></body></html>";
    let r = parse_ddg_lite(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://ornek.com/1");
    assert_eq!(r[0].2, "Birinci açıklama.");
    assert_eq!(r[1].1, "https://yenal.com/2");
    assert!(parse_ddg_lite("<html><body>sonuç yok</body></html>").is_empty());
}

#[test]
fn google_parse() {
    // 2 /url?q= bloğu
    let html = r#"<html><body>
<div><a href="/url?q=https://ornek.com/sayfa1&sa=U&ved=1"><h3>Sayfa Bir Başlık</h3></a><div>Birinci snippet metni burada.</div></div>
<div><a href="/url?q=https://example.com/page2%3Fid%3D5&sa=U"><h3>Second Title</h3></a><div>Second snippet text.</div></div>
</body></html>"#;
    let r = parse_google_html(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Sayfa Bir Başlık");
    assert_eq!(r[0].1, "https://ornek.com/sayfa1");
    assert!(r[0].2.contains("Birinci snippet"));
    assert_eq!(r[1].0, "Second Title");
    assert_eq!(r[1].1, "https://example.com/page2?id=5");
    // /url?q= yoksa boş
    assert!(parse_google_html("<html>boş</html>").is_empty());
    // duvar sayfası sessiz döner
    assert!(parse_google_html(r#"<html><div id="sorry">sorry google</div><a href="/url?q=https://a.com&sa=U"><h3>T</h3></a></html>"#).is_empty());
    assert!(parse_google_html(r#"<html><a href="/url?q=https://a.com&sa=U"><h3>T</h3></a>captcha here</html>"#).is_empty());
    // JS-shell (2026-08 curl kanıtı, ~92KB): /url?q= ve <h3> yok, sorry/captcha
    // da yok — duvar DEĞİL yeni markup değil, JS challenge. Parser'a dokunulmaz,
    // hasat tek yoldur; boş dönmesi beklenir.
    let kabuk = r#"<html lang="tr"><head><title>Google Search</title></head><body><noscript><meta content="0;url=/httpservice/retry/enablejs?sei=xyz" http-equiv="refresh"><div>Birkaç saniye içinde yönlendirilmezseniz <a href="/httpservice/retry/enablejs?sei=xyz">burayı</a> tıklayın.</div></noscript><div id="yvlrue" style="display:none">Google Arama'ya erişme konusunda sorun yaşıyorsanız <a href="/search?q=rust&amp;hl=tr&amp;emsg=SG_REL">burayı tıklayın</a> veya <a href="https://support.google.com/websearch">geri bildirim</a> gönderin.</div></body></html>"#;
    assert!(parse_google_html(kabuk).is_empty());
}

#[test]
fn cc_index_yedegi() {
    // collinfo.json'daki en yeni 2 index: birincil + yedek (2026-08 doğrulandı).
    assert_eq!(CC_INDEXES.len(), 2);
    assert_eq!(CC_INDEXES[0], "CC-MAIN-2026-34");
    assert_eq!(CC_INDEXES[1], "CC-MAIN-2026-30");
}

#[test]
fn uzun_ajan_suresi() {
    // Yavaş ikili (Marginalia + OpenLib) ilk atışta budanmasın: 6sn yerine 12sn.
    const _: () = assert!(AGENT_LONG_SECS > 6);
    assert_eq!(AGENT_LONG_SECS, 12);
}

#[test]
fn marginalia_parse() {
    // gerçek şema
    let body = r#"{"query":"rust","results":[
        {"url":"https://www.rust-lang.org/","title":"Rust","description":"Sistem dili","quality":3.8},
        {"url":"","title":"Boş URL","description":"x","quality":1.0},
        {"url":"https://example.com","title":"","description":"y","quality":1.0}
    ]}"#;
    let r = parse_marginalia(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0], ("Rust".to_string(), "https://www.rust-lang.org/".to_string(), "Sistem dili".to_string()));
    // boş + bozuk durumlar
    assert!(parse_marginalia(r#"{"query":"x","results":[]}"#).is_empty());
    assert!(parse_marginalia("bu json değil").is_empty());
    assert!(parse_marginalia(r#"{"query":"x"}"#).is_empty());
}

#[test]
fn gnews_parse() {
    // Gerçek RSS şeması: 2 item (CDATA + kaynak adı).
    let body = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>test</title>
<item><title><![CDATA[Birinci Haber Başlığı]]></title><link>https://news.google.com/rss/articles/CBMiTest1?oc=5</link><source url="https://ornek.com">Örnek Gazete</source><pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate></item>
<item><title>İkinci Haber &amp; Gelişme</title><link>https://news.google.com/rss/articles/CBMiTest2?oc=5</link><source url="https://misal.com">Misal Haber</source></item>
</channel></rss>"#;
    let r = parse_gnews(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Haber Başlığı");
    assert_eq!(r[0].1, "https://news.google.com/rss/articles/CBMiTest1?oc=5");
    assert_eq!(r[0].2, "Örnek Gazete");
    assert_eq!(r[1].0, "İkinci Haber & Gelişme");
    assert_eq!(r[1].2, "Misal Haber");
    // Boş / bozuk durumlar sessiz döner.
    assert!(parse_gnews("<rss><channel></channel></rss>").is_empty());
    assert!(parse_gnews("bu rss değil").is_empty());
    assert!(parse_gnews("<item><title>Bağlantısız</title></item>").is_empty());
}

#[test]
fn youtube_parse() {
    // ytInitialData içinde 1 videoRenderer (runs başlığı + kanal).
    let body = r#"<html><body><script>var ytInitialData = {"contents":{"twoColumnSearchResultsRenderer":{"primaryContents":{"sectionListRenderer":{"contents":[{"itemSectionRenderer":{"contents":[{"videoRenderer":{"videoId":"dQw4w9WgXcQ","title":{"runs":[{"text":"Test Videosu Başlığı"}]},"ownerText":{"runs":[{"text":"Test Kanalı"}]}}}]}}]}}}}}};</script></body></html>"#;
    let r = parse_youtube(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Test Videosu Başlığı");
    assert_eq!(r[0].1, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    assert_eq!(r[0].2, "Test Kanalı");
    // simpleText yedeği.
    let sade = r#"<html><script>var ytInitialData = {"contents":[{"videoRenderer":{"videoId":"abc123XYZ-_","title":{"simpleText":"Sade Başlık"}}}]}</script></html>"#;
    let r2 = parse_youtube(sade);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].0, "Sade Başlık");
    assert_eq!(r2[0].1, "https://www.youtube.com/watch?v=abc123XYZ-_");
    // ytInitialData yoksa / bozuksa sessiz dön.
    assert!(parse_youtube("<html><body>sonuç yok</body></html>").is_empty());
    assert!(parse_youtube("var ytInitialData = {bozuk json").is_empty());
}

#[test]
fn semscholar_parse() {
    // Gerçek şema: 2 kayıt (biri URL'siz → paperId yedeği).
    let body = r#"{"total":2,"offset":0,"data":[
        {"paperId":"abc123","title":"Derin Öğrenme ile Test","url":"https://arxiv.org/abs/1234.5678","abstract":"Bu çalışma test eder.","year":2023,"authors":[{"name":"Ali Veli"}]},
        {"paperId":"def456","title":"İkinci Makale","url":null,"abstract":"","year":2021,"authors":[]}
    ]}"#;
    let r = parse_semscholar(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Derin Öğrenme ile Test");
    assert_eq!(r[0].1, "https://arxiv.org/abs/1234.5678");
    assert!(r[0].2.contains("Bu çalışma test eder."));
    assert_eq!(r[1].1, "https://www.semanticscholar.org/paper/def456");
    // Boş / bozuk durumlar.
    assert!(parse_semscholar(r#"{"total":0,"data":[]}"#).is_empty());
    assert!(parse_semscholar("bu json değil").is_empty());
    assert!(parse_semscholar(r#"{"total":0}"#).is_empty());
}

#[test]
fn crossref_parse() {
    // Gerçek şema: 2 kayıt (biri URL'siz → DOI yedeği).
    let body = r#"{"status":"ok","message":{"items":[
        {"DOI":"10.1000/test1","title":["Birinci Çalışma Başlığı"],"URL":"https://example.com/makale1","author":[{"given":"Ayşe","family":"Yılmaz"},{"given":"Mehmet","family":"Demir"}],"published":{"date-parts":[[2022,5,1]]}},
        {"DOI":"10.1000/test2","title":["İkinci Çalışma"],"URL":"","author":[],"published-print":{"date-parts":[[2020]]}}
    ]}}"#;
    let r = parse_crossref(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Çalışma Başlığı");
    assert_eq!(r[0].1, "https://example.com/makale1");
    assert!(r[0].2.contains("Ayşe Yılmaz"));
    assert!(r[0].2.contains("2022"));
    assert_eq!(r[1].1, "https://doi.org/10.1000/test2");
    assert!(r[1].2.contains("2020"));
    // Boş / bozuk durumlar.
    assert!(parse_crossref(r#"{"status":"ok","message":{"items":[]}}"#).is_empty());
    assert!(parse_crossref("bu json değil").is_empty());
    assert!(parse_crossref(r#"{"status":"ok"}"#).is_empty());
}

#[test]
fn orcid_parse() {
    // Gerçek şema: 2 araştırmacı kaydı.
    let body = r#"{"num-found":2,"expanded-result":[
        {"orcid-id":"0000-0001-2345-6789","given-names":"Ayşe","family-names":"Yılmaz"},
        {"orcid-id":"0000-0002-1825-0097","given-names":"Mehmet","family-names":"Demir"}
    ]}"#;
    let r = parse_orcid(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Ayşe Yılmaz");
    assert_eq!(r[0].1, "https://orcid.org/0000-0001-2345-6789");
    assert_eq!(r[1].0, "Mehmet Demir");
    // Boş / bozuk durumlar.
    assert!(parse_orcid(r#"{"expanded-result":[]}"#).is_empty());
    assert!(parse_orcid("bu json değil").is_empty());
    assert!(parse_orcid(r#"{"num-found":0}"#).is_empty());
}

#[test]
fn gdelt_parse() {
    // Gerçek şema: 2 haber kaydı (domain + tarih).
    let body = r#"{"status":"ok","articles":[
        {"title":"Birinci Haber","url":"https://ornek.com/haber1","seendate":"20240101T120000Z","domain":"ornek.com"},
        {"title":"İkinci Haber","url":"https://misal.com/haber2","seendate":"20240202T080000Z","domain":"misal.com"}
    ]}"#;
    let r = parse_gdelt(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Haber");
    assert!(r[0].2.contains("ornek.com"));
    assert!(r[0].2.contains("20240101T120000Z"));
    // articles yoksa / bozuksa sessiz dön.
    assert!(parse_gdelt(r#"{"status":"ok"}"#).is_empty());
    assert!(parse_gdelt("bu json değil").is_empty());
    assert!(parse_gdelt(r#"{"articles":[]}"#).is_empty());
}

#[test]
fn openlib_parse() {
    // Gerçek şema: 2 kitap kaydı.
    let body = r#"{"numFound":2,"docs":[
        {"key":"/works/OL123W","title":"Birinci Kitap","author_name":["Orhan Pamuk"],"first_publish_year":2002},
        {"key":"/works/OL456W","title":"İkinci Kitap","author_name":["Yaşar Kemal","Sabahattin Ali"],"first_publish_year":1970}
    ]}"#;
    let r = parse_openlib(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Kitap");
    assert_eq!(r[0].1, "https://openlibrary.org/works/OL123W");
    assert!(r[0].2.contains("Orhan Pamuk"));
    assert!(r[1].2.contains("Yaşar Kemal"));
    // Boş / bozuk durumlar.
    assert!(parse_openlib(r#"{"numFound":0,"docs":[]}"#).is_empty());
    assert!(parse_openlib("bu json değil").is_empty());
    assert!(parse_openlib(r#"{"numFound":0}"#).is_empty());
}

#[test]
#[ignore]
fn s2_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_semscholar("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "SemScholar sonuç dönmedi");
}

#[test]
#[ignore]
fn crossref_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_crossref("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Crossref sonuç dönmedi");
}

#[test]
#[ignore]
fn gnews_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_gnews("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "GNews sonuç dönmedi");
}

#[test]
#[ignore]
fn bing_canli() {
    // havuzdan sonuç gelirse geçsin
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_bing("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Bing sonuç dönmedi");
}

#[test]
#[ignore]
fn marginalia_canli() {
    // havuzdan sonuç gelirse geçsin
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_marginalia("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Marginalia sonuç dönmedi");
}

#[test]
#[ignore]
fn searxng_canli_prob() {
    // Havuzdan en az biri dolu sonuç dönmeli.
    let mut ok = 0;
    for inst in SEARXNG_INSTANCES {
        let url = format!(
            "{}/search?q={}&format=json&categories=general&language=all&pageno=1&safesearch=0",
            inst,
            enc("rust")
        );
        let Ok(resp) = agent()
            .get(&url)
            .set("User-Agent", ua_rot())
            .set("Accept", "application/json")
            .call()
        else {
            continue;
        };
        if !resp.header("content-type").unwrap_or("").to_lowercase().contains("json") {
            continue;
        }
        let Ok(body) = resp.into_string() else { continue };
        if !parse_searxng(&body).is_empty() {
            ok += 1;
            break;
        }
    }
    assert!(ok >= 1, "hiçbir SearXNG instance'ı sonuç dönmedi");
}

#[test]
fn yahoo_parse() {
    // RU= şifreli 2 blok (RK + RS kesimi), aria-label + h3 yedeği.
    let html = r#"<html><body>
<div class="algo-sr"><div class="compTitle"><a href="https://r.search.yahoo.com/_ylt=abc/RU=https%3a%2f%2fexample.com%2fsayfa1/RK=2/RS=xyz"><h3 aria-label="Birinci Başlık">Birinci <b>Başlık</b></h3></a></div><div class="compText">Birinci açıklama metni.</div></div>
<div class="algo-sr"><div class="compTitle"><a href="https://r.search.yahoo.com/_ylt=def/RU=https%3a%2f%2fornek.com%2fikinci%3Fid%3D5/RS=abc"><h3>İkinci Başlık</h3></a></div><div class="compText">İkinci açıklama.</div></div>
</body></html>"#;
    let r = parse_yahoo(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://example.com/sayfa1");
    assert!(r[0].2.contains("Birinci açıklama"));
    assert_eq!(r[1].0, "İkinci Başlık");
    assert_eq!(r[1].1, "https://ornek.com/ikinci?id=5");
    // Boş / bozuk haller sessiz döner.
    assert!(parse_yahoo("<html><body>sonuç yok</body></html>").is_empty());
    assert!(parse_yahoo(r#"<div class="algo-sr"><div class="compTitle"><a href="/search?p=test">Kötü</a></div></div>"#).is_empty());
}

#[test]
fn ecosia_parse() {
    // 2 geçerli + iç arama ve /images elenenler.
    let html = r#"<html><body>
<div><a href="https://example.com/sayfa1"><h2>Birinci Başlık</h2></a><p>Birinci açıklama.</p></div>
<div><a href="https://www.ecosia.org/search?q=test">İç arama</a></div>
<div><a href="https://example.com/images/kedi"><h2>Görsel</h2></a></div>
<div><a href="https://ornek.com/ikinci"><h2>İkinci Başlık</h2></a><p>İkinci açıklama metni.</p></div>
</body></html>"#;
    let r = parse_ecosia(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://example.com/sayfa1");
    assert!(r[0].2.contains("Birinci açıklama"));
    assert_eq!(r[1].0, "İkinci Başlık");
    // Boş / bozuk haller.
    assert!(parse_ecosia("<html>boş</html>").is_empty());
    assert!(parse_ecosia("bu html değil ama href yok").is_empty());
}

#[test]
fn braveweb_parse() {
    // Mini SvelteKit JSON blobu (gerçek JSON parse şart).
    let blob = r#"<html><body><script type="application/json">{"body":{"response":{"web":{"results":[{"url":"https://example.com/1","title":"Başlık 1","description":"Açıklama 1"},{"url":"https://ornek.com/2","title":"Başlık 2","description":"Açıklama 2"}]}}}}</script></body></html>"#;
    let r = parse_braveweb(blob);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Başlık 1");
    assert_eq!(r[0].1, "https://example.com/1");
    assert!(r[0].2.contains("Açıklama 1"));
    // Yedek: data-type="web" bloğu.
    let yedek = r#"<html><body><div data-type="web"><a href="https://example.com/yedek">Yedek Başlık</a><p>Yedek açıklama.</p></div></body></html>"#;
    let r2 = parse_braveweb(yedek);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].0, "Yedek Başlık");
    // Gerçek parça (2026-08, 332KB gövdeden): response JSON'u yok, data-type
    // bloklarında iç içe favicon div'leri var — yedek yine link çıkarmalı.
    let gercek = r#"<div data-type="web" data-keynav="true"><div class="result-body svelte-1rq4ngz"><div class="result-content svelte-1rq4ngz"><a href="https://rust-lang.org/en-US/" target="_self" class="svelte-14r20fy l1"><div class="site-name-wrapper svelte-on1hvy"><img src="https://imgs.search.brave.com/x" alt="" loading="lazy"/></div><div class="title">Rust Programming Language</div></a><p>Rust systems language.</p></div></div></div>"#;
    let r3 = parse_braveweb(gercek);
    assert!(!r3.is_empty());
    assert_eq!(r3[0].1, "https://rust-lang.org/en-US/");
    assert!(r3[0].0.contains("Rust"));
    // Boş haller.
    assert!(parse_braveweb("<html><body>sonuç yok</body></html>").is_empty());
    assert!(parse_braveweb("bozuk { json").is_empty());
}

#[test]
fn yandex_parse() {
    // Direkt + reklam elenen + /r?u= yönlendirmeli serp-item.
    let html = r#"<html><body><ul>
<li class="serp-item"><a class="OrganicTitle-Link" href="https://example.com/sayfa"><span>Birinci Başlık</span></a><div>Birinci açıklama metni.</div></li>
<li class="serp-item" data-type="ads"><a class="OrganicTitle-Link" href="https://reklam.com/x"><span>Reklam</span></a></li>
<li class="serp-item"><a class="OrganicTitle-Link" href="/r?u=https%3A%2F%2Fornek.com%2Fyonlendirme&x=1"><span>İkinci Başlık</span></a><div>İkinci açıklama.</div></li>
</ul></body></html>"#;
    let r = parse_yandex(html);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://example.com/sayfa");
    assert_eq!(r[1].0, "İkinci Başlık");
    assert_eq!(r[1].1, "https://ornek.com/yonlendirme");
    // Captcha / boş sessiz döner.
    assert!(parse_yandex("<html><body>sonuç yok</body></html>").is_empty());
    assert!(parse_yandex("<html><body>showcaptcha lazım</body></html>").is_empty());
}

#[test]
fn qwant_parse() {
    // mainline içinde web grubu alınır, images atlanır (alan adı desc!).
    let body = r#"{"status":"success","data":{"result":{"items":{"mainline":[
        {"type":"web","items":[{"title":"Başlık 1","url":"https://example.com/1","desc":"Açıklama 1"},{"title":"Başlık 2","url":"https://ornek.com/2","desc":"Açıklama 2"}]},
        {"type":"images","items":[{"title":"Görsel","url":"https://example.com/g.jpg","desc":"g"}]}
    ]}}}}"#;
    let r = parse_qwant(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Başlık 1");
    assert_eq!(r[0].1, "https://example.com/1");
    assert_eq!(r[0].2, "Açıklama 1");
    // Hata / captcha sessiz döner.
    assert!(parse_qwant(r#"{"status":"error","error_code":123}"#).is_empty());
    assert!(parse_qwant("captcha burada").is_empty());
    assert!(parse_qwant("bu json değil").is_empty());
}

#[test]
fn reddit_parse() {
    // Self-post permalinkten, dış link aynen alınır.
    let body = r#"{"kind":"Listing","data":{"children":[
        {"kind":"t3","data":{"title":"Self Gönderi","selftext":"Kendi metnim burada.","permalink":"/r/test/comments/abc/self/","url":"https://www.reddit.com/r/test/comments/abc/self/","subreddit":"test","is_self":true}},
        {"kind":"t3","data":{"title":"Dış Bağlantı","selftext":"","permalink":"/r/test/comments/def/dis/","url":"https://example.com/dis-sayfa","subreddit":"test","is_self":false}}
    ]}}"#;
    let r = parse_reddit(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Self Gönderi");
    assert_eq!(r[0].1, "https://www.reddit.com/r/test/comments/abc/self/");
    assert!(r[0].2.contains("Kendi metnim"));
    assert_eq!(r[1].1, "https://example.com/dis-sayfa");
    // Boş / bozuk haller.
    assert!(parse_reddit(r#"{"kind":"Listing","data":{"children":[]}}"#).is_empty());
    assert!(parse_reddit("bu json değil").is_empty());
    assert!(parse_reddit(r#"{"kind":"Listing"}"#).is_empty());
}

#[test]
fn wikiara_parse() {
    // Fulltext snippet vurgulu HTML içerir, curid bağlantısı kurulur.
    let body = r#"{"query":{"search":[
        {"title":"Ankara","pageid":123,"snippet":"<span class=\"searchmatch\">Ankara</span> Türkiye'nin başkentidir."},
        {"title":"İstanbul","pageid":456,"snippet":"Tarihi <span class=\"searchmatch\">şehir</span> metni."}
    ]}}"#;
    let r = parse_wikiara(body, "tr");
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Ankara");
    assert_eq!(r[0].1, "https://tr.wikipedia.org/?curid=123");
    assert!(r[0].2.contains("Ankara"));
    assert!(!r[0].2.contains("<span"));
    assert_eq!(r[1].1, "https://tr.wikipedia.org/?curid=456");
    // Boş / bozuk haller.
    assert!(parse_wikiara(r#"{"query":{"search":[]}}"#, "tr").is_empty());
    assert!(parse_wikiara("bu json değil", "tr").is_empty());
    assert!(parse_wikiara(r#"{"query":{}}"#, "en").is_empty());
}

#[test]
fn deezer_parse() {
    // Başlık sanatçıyla birleşir.
    let body = r#"{"data":[
        {"title":"Şarkı Bir","link":"https://www.deezer.com/track/111","type":"track","artist":{"name":"Sanatçı A"}},
        {"title":"Şarkı İki","link":"https://www.deezer.com/track/222","type":"track","artist":{"name":"Sanatçı B"}}
    ],"total":2}"#;
    let r = parse_deezer(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Şarkı Bir – Sanatçı A");
    assert_eq!(r[0].1, "https://www.deezer.com/track/111");
    assert!(r[0].2.contains("Sanatçı A"));
    // Boş / bozuk haller.
    assert!(parse_deezer(r#"{"data":[]}"#).is_empty());
    assert!(parse_deezer("bu json değil").is_empty());
    assert!(parse_deezer(r#"{}"#).is_empty());
}

#[test]
fn nominatim_parse() {
    // Yer adı + enlem/boylam, url OSM aramasına kurulur.
    let body = r#"[
        {"display_name":"Ankara, Türkiye","lat":"39.9334","lon":"32.8597"},
        {"display_name":"İstanbul, Türkiye","lat":"41.0082","lon":"28.9784"}
    ]"#;
    let r = parse_nominatim(body, "Ankara");
    assert_eq!(r.len(), 2);
    assert!(r[0].0.contains("Ankara"));
    assert!(r[0].1.contains("openstreetmap.org/search?query="));
    assert_eq!(r[0].2, "39.9334, 32.8597");
    // Boş / bozuk haller.
    assert!(parse_nominatim("[]", "Ankara").is_empty());
    assert!(parse_nominatim("bu json değil", "Ankara").is_empty());
    assert!(parse_nominatim(r#"{}"#, "Ankara").is_empty());
}

#[test]
fn gbooks_parse() {
    // Gerçek şema: yazarlı + yazarsız kayıt.
    let body = r#"{"kind":"books#volumes","totalItems":2,"items":[
        {"volumeInfo":{"title":"Rust Programlama","authors":["Ali Veli","Ayşe Yılmaz"],"description":"Rust dili üzerine kapsamlı bir kaynak.","infoLink":"https://books.google.com/books?id=abc123"}},
        {"volumeInfo":{"title":"Yalnız Kitap","description":"","infoLink":"https://books.google.com/books?id=def456"}}
    ]}"#;
    let r = parse_gbooks(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Rust Programlama");
    assert_eq!(r[0].1, "https://books.google.com/books?id=abc123");
    assert!(r[0].2.contains("Ali Veli"));
    assert!(r[0].2.contains("kapsamlı"));
    assert_eq!(r[1].0, "Yalnız Kitap");
    // Boş / bozuk haller sessiz döner.
    assert!(parse_gbooks(r#"{"totalItems":0}"#).is_empty());
    assert!(parse_gbooks("bu json değil").is_empty());
    assert!(parse_gbooks(r#"{"items":[]}"#).is_empty());
}

#[test]
fn europepmc_parse() {
    // Biri DOI'li, biri DOI'süz (yedek europepmc araması).
    let body = r#"{"hitCount":2,"resultList":{"result":[
        {"title":"Rust memory safety study","authorString":"Veli A, Demir M","doi":"10.1000/test1"},
        {"title":"Systems programming survey","authorString":"Yılmaz A","doi":""}
    ]}}"#;
    let r = parse_europepmc(body, "rust");
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Rust memory safety study");
    assert_eq!(r[0].1, "https://doi.org/10.1000/test1");
    assert!(r[0].2.contains("Veli"));
    assert!(r[1].1.contains("europepmc.org/search?query="));
    assert!(parse_europepmc(r#"{"hitCount":0}"#, "rust").is_empty());
    assert!(parse_europepmc("bu json değil", "rust").is_empty());
}

#[test]
fn gitlab_parse() {
    // Çıplak dizi şeması.
    let body = r#"[
        {"name":"rust-analyzer","description":"Rust dil sunucusu","web_url":"https://gitlab.com/rust/rust-analyzer"},
        {"name":"bos-proje","description":"","web_url":"https://gitlab.com/ornek/bos"}
    ]"#;
    let r = parse_gitlab(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "rust-analyzer");
    assert_eq!(r[0].1, "https://gitlab.com/rust/rust-analyzer");
    assert!(r[0].2.contains("dil sunucusu"));
    assert_eq!(r[1].2, "GitLab projesi");
    assert!(parse_gitlab("[]").is_empty());
    assert!(parse_gitlab("bu json değil").is_empty());
    assert!(parse_gitlab(r#"{}"#).is_empty());
}

#[test]
fn dockerhub_parse() {
    let body = r#"{"count":2,"results":[
        {"repo_name":"library/rust","short_description":"Resmi Rust imajı"},
        {"repo_name":"ornek/bos","short_description":""}
    ]}"#;
    let r = parse_dockerhub(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "library/rust");
    assert_eq!(r[0].1, "https://hub.docker.com/r/library/rust");
    assert!(r[0].2.contains("Resmi Rust"));
    assert_eq!(r[1].2, "Docker Hub imajı");
    assert!(parse_dockerhub(r#"{}"#).is_empty());
    assert!(parse_dockerhub("bu json değil").is_empty());
}

#[test]
fn hf_parse() {
    // Dolu likes + boş likes hali.
    let body = r#"[
        {"id":"bert-base-uncased","likes":120,"tags":["pytorch","bert"]},
        {"id":"ornek/bos-model"}
    ]"#;
    let r = parse_hf(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "bert-base-uncased");
    assert_eq!(r[0].1, "https://huggingface.co/bert-base-uncased");
    assert!(r[0].2.contains("120"));
    assert_eq!(r[1].2, "Hugging Face kaydı");
    assert!(parse_hf("[]").is_empty());
    assert!(parse_hf("bu json değil").is_empty());
    assert!(parse_hf(r#"{}"#).is_empty());
}

#[test]
fn codeberg_parse() {
    // Sarmalayıcı data şeması (çıplak dizi değil!).
    let body = r#"{"data":[
        {"full_name":"ornek/rust-proje","description":"Örnek Rust projesi","html_url":"https://codeberg.org/ornek/rust-proje"},
        {"full_name":"ornek/bos","description":"","html_url":"https://codeberg.org/ornek/bos"}
    ]}"#;
    let r = parse_codeberg(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "ornek/rust-proje");
    assert_eq!(r[0].1, "https://codeberg.org/ornek/rust-proje");
    assert_eq!(r[1].2, "Codeberg reposu");
    // Çıplak dizi gelse boş dönmeli (şema katı).
    assert!(parse_codeberg("[]").is_empty());
    assert!(parse_codeberg("bu json değil").is_empty());
}

#[test]
fn maven_parse() {
    let body = r#"{"response":{"docs":[
        {"g":"org.junit","a":"junit","latestVersion":"5.10.0"},
        {"g":"ornek","a":"bos","latestVersion":""}
    ]}}"#;
    let r = parse_maven(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "org.junit:junit");
    assert_eq!(r[0].1, "https://central.sonatype.com/artifact/org.junit/junit/5.10.0");
    assert!(r[0].2.contains("5.10.0"));
    assert_eq!(r[1].2, "Maven paketi");
    assert!(parse_maven(r#"{"response":{"docs":[]}}"#).is_empty());
    assert!(parse_maven("bu json değil").is_empty());
}

#[test]
fn rubygems_parse() {
    let body = r#"[
        {"name":"rails","info":"Web çatısı","project_uri":"https://rubygems.org/gems/rails","version":"7.1.0"},
        {"name":"bos-gem","info":"","project_uri":"","version":""}
    ]"#;
    let r = parse_rubygems(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "rails 7.1.0");
    assert_eq!(r[0].1, "https://rubygems.org/gems/rails");
    assert_eq!(r[1].1, "https://rubygems.org/gems/bos-gem");
    assert!(parse_rubygems("[]").is_empty());
    assert!(parse_rubygems("bu json değil").is_empty());
}

#[test]
fn packagist_parse() {
    let body = r#"{"results":[
        {"name":"laravel/framework","description":"PHP çatısı","url":"https://packagist.org/packages/laravel/framework"},
        {"name":"ornek/bos","description":"","url":"https://packagist.org/packages/ornek/bos"}
    ]}"#;
    let r = parse_packagist(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "laravel/framework");
    assert_eq!(r[0].2, "PHP çatısı");
    assert_eq!(r[1].2, "Packagist paketi");
    assert!(parse_packagist(r#"{"results":[]}"#).is_empty());
    assert!(parse_packagist("bu json değil").is_empty());
}

#[test]
fn hex_parse() {
    let body = r#"[
        {"name":"phoenix","meta":{"description":"Elixir web çatısı"}},
        {"name":"bos-paket","meta":{}}
    ]"#;
    let r = parse_hex(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "phoenix");
    assert_eq!(r[0].1, "https://hex.pm/packages/phoenix");
    assert!(r[0].2.contains("Elixir"));
    assert_eq!(r[1].2, "Hex paketi");
    assert!(parse_hex("[]").is_empty());
    assert!(parse_hex("bu json değil").is_empty());
}

#[test]
fn itunes_parse() {
    // Normal + eksik trackName (derlemeye düşer) hali.
    let body = r#"{"resultCount":2,"results":[
        {"trackName":"Bölüm 1","artistName":"Podcast A","trackViewUrl":"https://podcasts.apple.com/us/podcast/id123","collectionName":"Harika Podcast"},
        {"artistName":"Sanatçı B","trackViewUrl":"https://music.apple.com/us/song/456","collectionName":"Güzel Albüm"}
    ]}"#;
    let r = parse_itunes(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Bölüm 1 – Podcast A");
    assert!(r[0].2.contains("Harika Podcast"));
    assert_eq!(r[1].0, "Güzel Albüm – Sanatçı B");
    assert!(parse_itunes(r#"{"results":[]}"#).is_empty());
    assert!(parse_itunes("bu json değil").is_empty());
}

#[test]
#[ignore]
fn books_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_gbooks("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "GBooks sonuç dönmedi");
}

#[test]
#[ignore]
fn itunes_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_itunes("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "iTunes sonuç dönmedi");
}

#[test]
#[ignore]
fn deezer_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_deezer("madonna", &mut o, &mut s);
    assert!(!o.is_empty(), "Deezer sonuç dönmedi");
}

#[test]
#[ignore]
fn wikifull_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_wikiara("Ankara", &mut o, &mut s);
    assert!(!o.is_empty(), "WikiAra sonuç dönmedi");
}

#[test]
fn pubmed_parse() {
    // esearch: 2 PMID döner.
    let arama = r#"{"esearchresult":{"idlist":["12345","67890"],"count":"2"}}"#;
    let ids = parse_pubmed_ids(arama);
    assert_eq!(ids, vec!["12345".to_string(), "67890".to_string()]);
    // Boş idlist + bozuk gövde.
    assert!(parse_pubmed_ids(r#"{"esearchresult":{"idlist":[]}}"#).is_empty());
    assert!(parse_pubmed_ids("bu json değil").is_empty());
    // esummary: dergi+tarihli + dergisisiz kayıt.
    let ozet = r#"{"result":{"uids":["12345","67890"],"12345":{"uid":"12345","title":"Test Makalesi Başlığı","fulljournalname":"Test Dergisi","pubdate":"2023 Jan"},"67890":{"uid":"67890","title":"İkinci Makale","fulljournalname":"","pubdate":""}}}"#;
    let r = parse_pubmed_summary(ozet);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Test Makalesi Başlığı");
    assert_eq!(r[0].1, "https://pubmed.ncbi.nlm.nih.gov/12345/");
    assert!(r[0].2.contains("Test Dergisi"));
    assert!(r[0].2.contains("2023"));
    assert_eq!(r[1].2, "PubMed kaydı");
    assert!(parse_pubmed_summary(r#"{"result":{"uids":[]}}"#).is_empty());
    assert!(parse_pubmed_summary("bu json değil").is_empty());
}

#[test]
fn nuget_parse() {
    // Index: sorgu adresi çözülür.
    let idx = r#"{"resources":[{"@id":"https://example.com/query","@type":"SearchQueryService"},{"@id":"https://ornek.com/diger","@type":"PackageBaseAddress"}]}"#;
    assert_eq!(parse_nuget_index(idx).as_deref(), Some("https://example.com/query"));
    // Dizi @type hali de çözülür.
    let idx2 = r#"{"resources":[{"@id":"https://dizi.com/q","@type":["SearchQueryService","X"]}]}"#;
    assert_eq!(parse_nuget_index(idx2).as_deref(), Some("https://dizi.com/q"));
    assert!(parse_nuget_index(r#"{"resources":[]}"#).is_none());
    assert!(parse_nuget_index("bu json değil").is_none());
    // Data: sürümlü + açıklamalı.
    let body = r#"{"totalHits":2,"data":[{"id":"Newtonsoft.Json","version":"13.0.3","description":"JSON çatısı","projectUrl":"https://github.com/ornek/json"},{"id":"bos-paket","version":"","description":"","projectUrl":""}]}"#;
    let r = parse_nuget(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Newtonsoft.Json 13.0.3");
    assert_eq!(r[0].1, "https://github.com/ornek/json");
    assert!(r[0].2.contains("JSON"));
    assert_eq!(r[1].1, "https://www.nuget.org/packages/bos-paket");
    assert_eq!(r[1].2, "NuGet paketi");
    assert!(parse_nuget(r#"{"data":[]}"#).is_empty());
    assert!(parse_nuget("bu json değil").is_empty());
}

#[test]
fn pubdev_parse() {
    // Arama: ilk 5 paket adı.
    let arama = r#"{"packages":[{"package":"http"},{"package":"provider"},{"package":""},{"package":"riverpod"}]}"#;
    let p = parse_pubdev_search(arama);
    assert_eq!(p, vec!["http".to_string(), "provider".to_string(), "riverpod".to_string()]);
    assert!(parse_pubdev_search(r#"{"packages":[]}"#).is_empty());
    assert!(parse_pubdev_search("bu json değil").is_empty());
    // Detay: sürüm + açıklama.
    let detay = r#"{"name":"http","latest":{"version":"1.2.0","pubspec":{"description":"HTTP istemcisi"}}}"#;
    let (surum, acik) = parse_pubdev_detail(detay);
    assert_eq!(surum, "1.2.0");
    assert!(acik.contains("HTTP"));
    let (b1, b2) = parse_pubdev_detail(r#"{"name":"bos"}"#);
    assert!(b1.is_empty() && b2.is_empty());
    assert!(parse_pubdev_detail("bu json değil") == (String::new(), String::new()));
}

#[test]
fn musicbrainz_parse() {
    // Biri açıklamalı, biri boş disambiguation (varsayılan snippet).
    let body = r#"{"artists":[{"id":"abc-123","name":"Madonna","disambiguation":"Pop şarkıcısı","country":"US"},{"id":"def-456","name":"Madonna Tribute","disambiguation":"","country":""}]}"#;
    let r = parse_musicbrainz(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Madonna (US)");
    assert_eq!(r[0].1, "https://musicbrainz.org/artist/abc-123");
    assert!(r[0].2.contains("Pop"));
    assert_eq!(r[1].0, "Madonna Tribute");
    assert_eq!(r[1].2, "MusicBrainz sanatçısı");
    assert!(parse_musicbrainz(r#"{"artists":[]}"#).is_empty());
    assert!(parse_musicbrainz("bu json değil").is_empty());
}

#[test]
fn tvmaze_parse() {
    // Kişiler: doğumlu + doğumsuz.
    let kisi = r#"[{"person":{"name":"Bryan Cranston","url":"https://www.tvmaze.com/people/1/x","birthday":"1956-03-07"}},{"person":{"name":"Gizli Oyuncu","url":"https://www.tvmaze.com/people/2/y","birthday":null}}]"#;
    let r = parse_tvmaze_people(kisi);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Bryan Cranston");
    assert!(r[0].2.contains("1956"));
    assert_eq!(r[1].2, "TVMaze kişisi");
    assert!(parse_tvmaze_people("[]").is_empty());
    assert!(parse_tvmaze_people("bu json değil").is_empty());
    // Diziler: HTML özet temizlenir.
    let dizi = r#"[{"show":{"name":"Breaking Bad","url":"https://www.tvmaze.com/shows/1/bb","summary":"<p>Harika <b>dizi</b> özeti.</p>"}}]"#;
    let r2 = parse_tvmaze_shows(dizi);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].0, "Breaking Bad");
    assert!(!r2[0].2.contains("<p>"));
    assert!(r2[0].2.contains("Harika"));
    assert!(parse_tvmaze_shows("[]").is_empty());
}

#[test]
fn dailymotion_parse() {
    let body = r#"{"list":[{"title":"Test Videosu","url":"https://www.dailymotion.com/video/x123","description":"Açıklama metni"},{"title":"Sessiz Video","url":"https://www.dailymotion.com/video/x456","description":""}]}"#;
    let r = parse_dailymotion(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Test Videosu");
    assert!(r[0].2.contains("Açıklama"));
    assert_eq!(r[1].2, "Dailymotion videosu");
    assert!(parse_dailymotion(r#"{"list":[]}"#).is_empty());
    assert!(parse_dailymotion("bu json değil").is_empty());
}

#[test]
fn peertube_parse() {
    let body = r#"{"data":[{"name":"Örnek Video","url":"https://ornek.com/v/1","description":"Video açıklaması"},{"name":"Sessiz","url":"https://ornek.com/v/2","description":""}]}"#;
    let r = parse_peertube(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Örnek Video");
    assert!(r[0].2.contains("açıklaması"));
    assert_eq!(r[1].2, "PeerTube videosu");
    assert!(parse_peertube(r#"{"data":[]}"#).is_empty());
    assert!(parse_peertube("bu json değil").is_empty());
}

#[test]
fn dictionary_parse() {
    // 2 tanım birleşir, wiktionary bağlantısı kurulur.
    let body = r#"[{"word":"test","meanings":[{"definitions":[{"definition":"Bir deneme tanımı."},{"definition":"İkinci tanım cümlesi."},{"definition":"Üçüncü yutulur."}]}]}]"#;
    let r = parse_dictionary(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "test");
    assert!(r[0].1.contains("wiktionary.org/wiki/test"));
    assert!(r[0].2.contains("Bir deneme"));
    assert!(r[0].2.contains("İkinci tanım"));
    assert!(!r[0].2.contains("Üçüncü"));
    assert!(parse_dictionary("[]").is_empty());
    assert!(parse_dictionary("bu json değil").is_empty());
}

#[test]
fn commons_parse() {
    // WikiAra ile aynı şema: pageid → curid bağlantısı.
    let body = r#"{"query":{"search":[{"title":"Kedi","pageid":111,"snippet":"Evcil <span class=\"searchmatch\">kedi</span> fotoğrafı."},{"title":"Boş","pageid":0,"snippet":"yutulur"}]}}"#;
    let r = parse_commons(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Kedi");
    assert_eq!(r[0].1, "https://commons.wikimedia.org/?curid=111");
    assert!(r[0].2.contains("kedi"));
    assert!(!r[0].2.contains("<span"));
    assert!(parse_commons(r#"{"query":{"search":[]}}"#).is_empty());
    assert!(parse_commons("bu json değil").is_empty());
}

#[test]
fn fandom_parse() {
    // pageid'li kayıt alınır, başlığa wiki etiketi konur.
    let body = r#"{"query":{"search":[{"title":"Luke Skywalker","pageid":777,"snippet":"Jedi <span>şövalyesi</span>."},{"title":"Boş","pageid":0,"snippet":"yutulur"}]}}"#;
    let r = parse_fandom(body, "starwars");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "[starwars] Luke Skywalker");
    assert_eq!(r[0].1, "https://starwars.fandom.com/?curid=777");
    assert!(r[0].2.contains("Jedi"));
    assert!(parse_fandom(r#"{"query":{"search":[]}}"#, "starwars").is_empty());
    assert!(parse_fandom("bu json değil", "marvel").is_empty());
}

#[test]
fn intarchive_parse() {
    // Tür + açıklama birleşir, türsüz yedeğe düşer.
    let body = r#"{"response":{"docs":[{"identifier":"test123","title":"Test Arşivi","description":"Arşiv açıklaması burada.","mediatype":"texts"},{"identifier":"sessiz456","title":"Sessiz Kayıt","description":"","mediatype":"movies"}]}}"#;
    let r = parse_intarchive(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Test Arşivi");
    assert_eq!(r[0].1, "https://archive.org/details/test123");
    assert!(r[0].2.contains("texts"));
    assert!(r[0].2.contains("Arşiv açıklaması"));
    assert_eq!(r[1].2, "movies");
    assert!(parse_intarchive(r#"{"response":{"docs":[]}}"#).is_empty());
    assert!(parse_intarchive("bu json değil").is_empty());
}

#[test]
fn medium_parse() {
    // 2 item: CDATA'lı + açıklamalı.
    let body = r#"<?xml version="1.0"?><rss><channel><title>test</title>
<item><title><![CDATA[Birinci Yazı]]></title><link>https://medium.com/@ornek/birinci-abc123</link><description>Birinci açıklama metni.</description></item>
<item><title>İkinci Yazı</title><link>https://medium.com/@ornek/ikinci-def456</link><description></description></item>
</channel></rss>"#;
    let r = parse_medium(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Birinci Yazı");
    assert!(r[0].1.contains("medium.com"));
    assert!(r[0].2.contains("Birinci açıklama"));
    assert_eq!(r[1].2, "Medium yazısı");
    assert!(parse_medium("<rss><channel></channel></rss>").is_empty());
    assert!(parse_medium("bu rss değil").is_empty());
}

#[test]
fn substack_parse() {
    // publications şeması alınır.
    let body = r#"{"publications":[{"name":"Örnek Bülten","subdomain":"ornek","description":"Haftalık teknoloji yazısı."}]}"#;
    let r = parse_substack(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Örnek Bülten");
    assert_eq!(r[0].1, "https://ornek.substack.com");
    assert!(r[0].2.contains("Haftalık"));
    // results varyantı da denenir.
    let varyant = r#"{"results":[{"name":"Varyant Bülten","subdomain":"varyant","description":""}]}"#;
    let r2 = parse_substack(varyant);
    assert_eq!(r2.len(), 1);
    assert_eq!(r2[0].2, "Substack yayını");
    // Boş results halleri sessiz döner.
    assert!(parse_substack(r#"{"publications":[]}"#).is_empty());
    assert!(parse_substack(r#"{"results":[]}"#).is_empty());
    assert!(parse_substack(r#"{}"#).is_empty());
    assert!(parse_substack("bu json değil").is_empty());
}

#[test]
fn coingecko_parse() {
    let body = r#"{"coins":[{"id":"bitcoin","name":"Bitcoin","symbol":"btc"},{"id":"bos","name":"","symbol":"x"}]}"#;
    let r = parse_coingecko(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Bitcoin (BTC)");
    assert_eq!(r[0].1, "https://www.coingecko.com/en/coins/bitcoin");
    assert!(r[0].2.contains("BTC"));
    assert!(parse_coingecko(r#"{"coins":[]}"#).is_empty());
    assert!(parse_coingecko("bu json değil").is_empty());
}

#[test]
#[ignore]
fn musicbrainz_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_musicbrainz("madonna", &mut o, &mut s);
    assert!(!o.is_empty(), "MusicBrainz sonuç dönmedi");
}

#[test]
#[ignore]
fn archive_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_intarchive("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "IntArchive sonuç dönmedi");
}

#[test]
#[ignore]
fn dictionary_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_dictionary("test", &mut o, &mut s);
    assert!(!o.is_empty(), "Dictionary sonuç dönmedi");
}

#[test]
fn odysee_parse() {
    // Gerçek şema: ad + claimId'den odysee bağlantısı kurulur.
    let body = r#"[{"name":"test-video","claimId":"abc123","channel":"Test Kanalı","title":"Test Başlığı","description":"Açıklama metni burada."}]"#;
    let r = parse_odysee(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Test Başlığı");
    assert_eq!(r[0].1, "https://odysee.com/test-video:abc123");
    assert!(r[0].2.contains("Test Kanalı"));
    assert!(r[0].2.contains("Açıklama"));
    // Boş / bozuk haller sessiz döner.
    assert!(parse_odysee("[]").is_empty());
    assert!(parse_odysee("bu json değil").is_empty());
    assert!(parse_odysee(r#"{}"#).is_empty());
}

#[test]
fn mixcloud_parse() {
    // Kullanıcı + yayın aynı şema, başlığa tür öneki konur.
    let kull = r#"{"data":[{"name":"Kullanıcı Adı","url":"https://www.mixcloud.com/kullanici/"}]}"#;
    let r = parse_mixcloud(kull, "kullanıcı");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "[kullanıcı] Kullanıcı Adı");
    assert_eq!(r[0].1, "https://www.mixcloud.com/kullanici/");
    assert!(r[0].2.contains("kullanıcı"));
    let yay = r#"{"data":[{"name":"Akşam Yayını","url":"https://www.mixcloud.com/k/aksam/"}]}"#;
    let r2 = parse_mixcloud(yay, "yayın");
    assert_eq!(r2[0].0, "[yayın] Akşam Yayını");
    assert!(r2[0].2.contains("yayını"));
    assert!(parse_mixcloud(r#"{"data":[]}"#, "kullanıcı").is_empty());
    assert!(parse_mixcloud("bu json değil", "yayın").is_empty());
}

#[test]
fn radio_parse() {
    // Dolu akış + boş akışta ana sayfa yedeği + boş ana sayfa hali.
    let body = r#"[
        {"name":"Test Radyo","url_resolved":"https://stream.ornek.com/1","homepage":"https://ornek.com","tags":"pop, rock","country":"Turkey"},
        {"name":"Yedek Radyo","url_resolved":"","homepage":"https://yedek.com","tags":"","country":""},
        {"name":"Kırık Radyo","url_resolved":"","homepage":"","tags":"x","country":"y"}
    ]"#;
    let r = parse_radio(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].0, "Test Radyo");
    assert_eq!(r[0].1, "https://stream.ornek.com/1");
    assert!(r[0].2.contains("pop"));
    // Boş akış ana sayfaya düşer.
    assert_eq!(r[1].1, "https://yedek.com");
    assert_eq!(r[1].2, "Radyo istasyonu");
    // Boş / bozuk haller.
    assert!(parse_radio("[]").is_empty());
    assert!(parse_radio("bu json değil").is_empty());
}

#[test]
fn gutendex_parse() {
    // Kimlikten gutenberg bağlantısı, yazarlar özet olur.
    let body = r#"{"count":1,"results":[{"id":123,"title":"Test Kitabı","authors":[{"name":"Yazar Adı"}]}]}"#;
    let r = parse_gutendex(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Test Kitabı");
    assert_eq!(r[0].1, "https://www.gutenberg.org/ebooks/123");
    assert!(r[0].2.contains("Yazar Adı"));
    assert!(parse_gutendex(r#"{"results":[]}"#).is_empty());
    assert!(parse_gutendex("bu json değil").is_empty());
    assert!(parse_gutendex(r#"{}"#).is_empty());
}

#[test]
fn seznam_parse() {
    // Gömülü payload içinde ftxt-organic alınır, diğer servis atlanır.
    let body = r#"<html><body><div data-search-page-payload='{"entities":{"a":{"service":"ftxt-organic","data":{"snippet":{"url":"https://example.com/1","title":"Başlık 1","description":"Açıklama 1"}}},"b":{"service":"reklam","data":{"snippet":{"url":"https://reklam.com","title":"Reklam","description":"x"}}}}}'>x</div></body></html>"#;
    let r = parse_seznam(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Başlık 1");
    assert_eq!(r[0].1, "https://example.com/1");
    assert!(r[0].2.contains("Açıklama 1"));
    // Yapı tutmazsa sessiz dön.
    assert!(parse_seznam("<html><body>sonuç yok</body></html>").is_empty());
    assert!(parse_seznam("bu html değil").is_empty());
}

#[test]
fn mwmbl_parse() {
    // Başlık dizisi birleşir, özet ilk extract olur.
    let body = r#"[{"url":"https://example.com/1","title":[{"value":"Birinci"},{"value":"Başlık"}],"extract":["Özet metni burada.","ikinci özet"]}]"#;
    let r = parse_mwmbl(body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Birinci Başlık");
    assert_eq!(r[0].1, "https://example.com/1");
    assert!(r[0].2.contains("Özet metni"));
    assert!(parse_mwmbl("[]").is_empty());
    assert!(parse_mwmbl("bu json değil").is_empty());
}

#[test]
#[ignore]
fn odysee_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_odysee("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Odysee sonuç dönmedi");
}

#[test]
#[ignore]
fn mwmbl_canli() {
    let mut o = Vec::new();
    let mut s = Vec::new();
    src_mwmbl("rust", &mut o, &mut s);
    assert!(!o.is_empty(), "Mwmbl sonuç dönmedi");
}

#[test]
fn ddg_lite_utf8_sinir_guvenli() {
    // title_e + 4000 bayt sınırının çok baytlı UTF-8 karakterin ortasına denk geldiği durum.
    let mut pad = String::from("a");
    for _ in 0..2050 {
        pad.push('ğ'); // 2 bayt: 1 + 4100 = 4101 bayt, 4000. bayt bir 'ğ' karakterinin ortasına düşer.
    }
    let body = format!(
        r#"<table><tr><td><a href="https://example.org/tr" class="result-link">Türkçe Başlık</a></td></tr><tr><td>{pad}</td></tr><tr><td class="result-snippet">Kısa özet</td></tr></table>"#
    );
    let r = parse_ddg_lite(&body);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "Türkçe Başlık");
    assert_eq!(r[0].1, "https://example.org/tr");
}

#[test]
fn ddg_html_challenge_lite_yedek() {
    // HTML ucu bot challenge (result__a yok) döndüğünde Lite yedeğine düşmeli.
    let challenge = "<html><body><h1>Unfortunately, bots use DuckDuckGo too.</h1></body></html>";
    let lite_resp = r#"<table><tr><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2F&amp;rut=1" class='result-link'>Rust Programming Language</a></td></tr><tr><td class='result-snippet'>Güvenli sistem programlama dili.</td></tr></table>"#;
    let mut out = Vec::new();
    let mut sources = Vec::new();
    src_ddg_html_with(
        "rust",
        &mut out,
        &mut sources,
        |_| Some(challenge.to_string()),
        |_| Some(lite_resp.to_string()),
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].title, "Rust Programming Language");
    assert_eq!(out[0].url, "https://www.rust-lang.org/");
    assert_eq!(out[0].snippet, "Güvenli sistem programlama dili.");
    assert_eq!(out[0].source, "ddg-web");
    assert_eq!(sources, vec!["DDG-Web(1)".to_string()]);
}

#[test]
fn http_url_scheme_allowlist() {
    assert!(is_http_url("https://example.com/safe"));
    assert!(is_http_url("http://example.com"));
    assert!(is_http_url("  HTTPS://EXAMPLE.COM/path  "));
    assert!(!is_http_url("javascript:alert(1)"));
    assert!(!is_http_url("JaVaScRiPt:alert(1)"));
    assert!(!is_http_url("javascript://x/%0avoid('NORAL_XSS_MARKER')"));
    assert!(!is_http_url("  javascript:alert(1)"));
    assert!(!is_http_url("\x01https://example.com"));
    assert!(!is_http_url("https://example.com\nfoo"));
    assert!(!is_http_url("data:text/html,<script>alert(1)</script>"));
    assert!(!is_http_url("file:///etc/passwd"));
    assert!(!is_http_url("vbscript:msgbox(1)"));
    assert!(!is_http_url("about:blank"));
    assert!(!is_http_url("http://"));
    assert!(!is_http_url("https://"));
    assert!(!is_http_url(""));
}

#[test]
fn http_url_validation_rejects_unsafe_schemes_and_control_chars() {
    assert!(validate_http_url("file:///etc/hosts").is_err());
    assert!(validate_http_url("custom-scheme://marker").is_err());
    assert!(validate_http_url("javascript:alert(1)").is_err());
    assert!(validate_http_url("https://example.com/\r\nfoo").is_err());
    assert!(validate_http_url("https://example.com/\n").is_err());
    assert!(validate_http_url("https://example.com/\0").is_err());
    assert!(validate_http_url("http://").is_err());
    assert!(validate_http_url("https:///only-path").is_err());

    assert_eq!(
        validate_http_url("https://example.com/?a=1&b=2").unwrap(),
        "https://example.com/?a=1&b=2"
    );
    assert_eq!(
        validate_http_url("HTTPS://Example.COM/p?q=%20&x=1").unwrap(),
        "https://example.com/p?q=%20&x=1"
    );
}

#[test]
fn searxng_drops_non_http_schemes() {
    let body = r#"{"query":"test","results":[
        {"url":"https://safe.example/1","title":"Safe HTTPS","content":"ok"},
        {"url":"http://safe.example/2","title":"Safe HTTP","content":"ok"},
        {"url":"javascript://x/%0avoid('NORAL_XSS_MARKER')","title":"XSS JS","content":"bad"},
        {"url":"JaVaScRiPt:alert(1)","title":"Mixed JS","content":"bad"},
        {"url":"data:text/html,<script>alert(1)</script>","title":"Data URI","content":"bad"},
        {"url":"file:///etc/passwd","title":"File URI","content":"bad"}
    ]}"#;
    let r = parse_searxng(body);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].1, "https://safe.example/1");
    assert_eq!(r[1].1, "http://safe.example/2");
}

#[test]
fn live_search_filter_drops_non_http_schemes() {
    let mk = |u: &str| Candidate {
        title: "T".into(),
        url: u.into(),
        snippet: "S".into(),
        source: "test".into(),
        depth: 0,
        page: String::new(),
    };
    let mut cands = vec![
        mk("https://example.com/a"),
        mk("http://example.com/b"),
        mk("https://example.com/a/"),
        mk("javascript:alert(1)"),
        mk("  JaVaScRiPt://x/%0aalert(1)"),
        mk("data:text/html,hi"),
        mk("file:///etc/hosts"),
        mk("about:blank"),
    ];
    let _seen = filter_and_dedup_candidates(&mut cands);
    let urls: Vec<&str> = cands.iter().map(|c| c.url.as_str()).collect();
    assert_eq!(urls, vec!["https://example.com/a", "http://example.com/b"]);
}

#[test]
fn paylasilan_ajan_kimligi() {
    assert!(std::ptr::eq(agent(), agent()));
    assert!(std::ptr::eq(agent_fast(), agent_fast()));
    assert!(std::ptr::eq(agent_long(), agent_long()));
    assert!(std::ptr::eq(agent_noredir(), agent_noredir()));

    // Dört yardımcı birbirinden ayrı örnekler olmalı (farklı timeout/redirect ayarları).
    assert!(!std::ptr::eq(agent(), agent_fast()));
    assert!(!std::ptr::eq(agent(), agent_long()));
    assert!(!std::ptr::eq(agent(), agent_noredir()));
}

#[test]
fn noredir_yonlendirmeyi_reddeder() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = std::sync::Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();

    let srv = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        hits_srv.fetch_add(1, Ordering::SeqCst);
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        let resp = "HTTP/1.1 307 Temporary Redirect\r\n\
                    Location: /hedef\r\n\
                    Set-Cookie: sid=test123; Path=/\r\n\
                    Content-Length: 0\r\n\
                    Connection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.flush();
    });

    let url = format!("http://{}/basla", addr);
    let res = agent_noredir().get(&url).call();
    srv.join().unwrap();

    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "agent_noredir yönlendirmeyi takip etmemeli"
    );
    match res {
        Ok(r) => {
            assert_eq!(r.status(), 307);
            assert_eq!(r.header("set-cookie"), Some("sid=test123; Path=/"));
        }
        Err(ureq::Error::Status(code, r)) => {
            assert_eq!(code, 307);
            assert_eq!(r.header("set-cookie"), Some("sid=test123; Path=/"));
        }
        Err(e) => panic!("beklenmeyen hata: {}", e),
    }
}

#[test]
fn ajan_tcp_baglantisini_yeniden_kullanir() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    const REQ_COUNT: usize = 5;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = std::sync::Arc::new(AtomicUsize::new(0));
    let accepted_srv = accepted.clone();

    let srv = std::thread::spawn(move || {
        let mut served = 0usize;
        while served < REQ_COUNT {
            let (mut stream, _) = listener.accept().unwrap();
            accepted_srv.fetch_add(1, Ordering::SeqCst);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            while served < REQ_COUNT {
                buf.clear();
                let mut closed = false;
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut tmp) {
                        Ok(0) => {
                            closed = true;
                            break;
                        }
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        Err(_) => {
                            closed = true;
                            break;
                        }
                    }
                }
                if closed {
                    break;
                }
                let resp = "HTTP/1.1 200 OK\r\n\
                            Content-Length: 2\r\n\
                            Connection: keep-alive\r\n\r\nok";
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
                served += 1;
            }
        }
    });

    let url = format!("http://{}/ping", addr);
    for _ in 0..REQ_COUNT {
        let body = agent().get(&url).call().unwrap().into_string().unwrap();
        assert_eq!(body, "ok");
    }
    srv.join().unwrap();

    assert_eq!(
        accepted.load(Ordering::SeqCst),
        1,
        "ardışık {} istek tek TCP bağlantısını yeniden kullanmalı",
        REQ_COUNT
    );
}

#[test]
fn throttle_slot_acquisition_and_release() {
    use std::time::Duration;

    let sem = ReqSemaphore::new(2, Duration::from_millis(1));
    let s1 = sem.acquire_with_timeout(Duration::ZERO);
    assert!(s1.acquired);
    assert_eq!(sem.active_count(), 1);

    let s2 = sem.acquire_with_timeout(Duration::ZERO);
    assert!(s2.acquired);
    assert_eq!(sem.active_count(), 2);

    drop(s1);
    assert_eq!(sem.active_count(), 1);

    let s3 = sem.acquire_with_timeout(Duration::ZERO);
    assert!(s3.acquired);
    assert_eq!(sem.active_count(), 2);

    drop(s2);
    drop(s3);
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn throttle_timeout_does_not_underflow() {
    use std::time::Duration;

    let sem = ReqSemaphore::new(2, Duration::from_millis(5));
    let s1 = sem.acquire_with_timeout(Duration::ZERO);
    let s2 = sem.acquire_with_timeout(Duration::ZERO);
    assert!(s1.acquired && s2.acquired);
    assert_eq!(sem.active_count(), 2);

    for _ in 0..5 {
        let timed_out = sem.acquire_with_timeout(Duration::from_millis(3));
        assert!(!timed_out.acquired);
        drop(timed_out);
        assert_eq!(sem.active_count(), 2);
    }

    drop(s1);
    drop(s2);
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn throttle_concurrent_contention() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    let limit = 4;
    let threads = 24;
    let sem = Arc::new(ReqSemaphore::new(limit, Duration::from_millis(200)));
    let max_observed = Arc::new(AtomicUsize::new(0));
    let acquired_count = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(threads));

    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let sem = Arc::clone(&sem);
            let max_observed = Arc::clone(&max_observed);
            let acquired_count = Arc::clone(&acquired_count);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                let slot = sem.acquire();
                if slot.acquired {
                    acquired_count.fetch_add(1, Ordering::SeqCst);
                    let active = sem.active_count();
                    assert!(
                        active <= limit,
                        "active requests {} exceeded limit {}",
                        active,
                        limit
                    );
                    max_observed.fetch_max(active, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        })
        .collect();

    for h in handles {
        h.join().expect("worker thread panicked");
    }

    assert_eq!(sem.active_count(), 0);
    assert!(max_observed.load(Ordering::SeqCst) <= limit);
    assert!(acquired_count.load(Ordering::SeqCst) > 0);
}

#[test]
fn throttle_post_timeout_recovery() {
    use std::time::Duration;

    let sem = ReqSemaphore::new(2, Duration::from_millis(5));
    let s1 = sem.acquire_with_timeout(Duration::ZERO);
    let s2 = sem.acquire_with_timeout(Duration::ZERO);
    assert!(s1.acquired && s2.acquired);

    // Saturate and force a timeout; dropping unacquired Slot must not corrupt active count.
    let timed_out = sem.acquire_with_timeout(Duration::from_millis(3));
    assert!(!timed_out.acquired);
    drop(timed_out);

    // Release held slots and verify immediate recovery with zero timeout.
    drop(s1);
    drop(s2);
    assert_eq!(sem.active_count(), 0);

    let recovered = sem.acquire_with_timeout(Duration::ZERO);
    assert!(recovered.acquired);
    assert_eq!(sem.active_count(), 1);
    drop(recovered);
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn throttle_slot_releases_on_panic_unwind() {
    use std::time::Duration;

    let sem = ReqSemaphore::new(2, Duration::from_millis(1));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _slot = sem.acquire_with_timeout(Duration::ZERO);
        assert!(_slot.acquired);
        assert_eq!(sem.active_count(), 1);
        panic!("simulated failure inside with_retry");
    }));
    assert!(result.is_err());
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn throttle_timeout_never_underflows() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    let limit = 2usize;
    let callers = 12usize;
    let sem = Arc::new(ReqSemaphore::new(limit, Duration::from_millis(30)));
    let barrier = Arc::new(Barrier::new(callers));
    let timed_out = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::with_capacity(callers);
    for _ in 0..callers {
        let sem = Arc::clone(&sem);
        let barrier = Arc::clone(&barrier);
        let timed_out = Arc::clone(&timed_out);
        let max_seen = Arc::clone(&max_seen);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let slot = sem.acquire();
            let cur = sem.active_count();
            assert!(cur <= limit, "active count exceeded limit: {}", cur);
            max_seen.fetch_max(cur, Ordering::SeqCst);
            if slot.acquired {
                std::thread::sleep(Duration::from_millis(90));
            } else {
                timed_out.fetch_add(1, Ordering::SeqCst);
            }
            drop(slot);
            let after = sem.active_count();
            assert!(
                after <= limit,
                "active count underflowed or exceeded limit: {}",
                after
            );
        }));
    }
    for h in handles {
        h.join().expect("caller thread panicked");
    }

    assert!(
        timed_out.load(Ordering::SeqCst) > 0,
        "expected at least one caller to hit wait timeout"
    );
    assert_eq!(sem.active_count(), 0, "active permit count must return to 0");

    // Subsequent acquisition after timeouts must succeed immediately without poisoning.
    let s1 = sem.acquire_with_timeout(Duration::from_millis(50));
    assert!(s1.acquired, "permit should be available after contention");
    assert_eq!(sem.active_count(), 1);
    drop(s1);
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn throttle_release_wakes_waiter_under_10ms() {
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    let sem = Arc::new(ReqSemaphore::new(1, Duration::from_secs(2)));
    let holder = sem.acquire();
    assert!(holder.acquired);

    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let sem_w = Arc::clone(&sem);
    let waiter = std::thread::spawn(move || {
        ready_tx.send(()).unwrap();
        let slot = sem_w.acquire();
        let acquired_at = Instant::now();
        assert!(slot.acquired);
        done_tx.send(acquired_at).unwrap();
        drop(slot);
    });

    ready_rx.recv().unwrap();
    // Give the waiter thread time to park on Condvar::wait_timeout.
    std::thread::sleep(Duration::from_millis(20));

    let released_at = Instant::now();
    drop(holder);

    let acquired_at = done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    waiter.join().unwrap();

    let wake_latency = acquired_at.saturating_duration_since(released_at);
    assert!(
        wake_latency < Duration::from_millis(10),
        "expected waiter to wake in <10ms, took {:?}",
        wake_latency
    );
    assert_eq!(sem.active_count(), 0);
}

#[test]
fn with_retry_releases_slot_during_backoff() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_count_srv = Arc::clone(&req_count);
    let (backoff_tx, backoff_rx) = mpsc::channel::<usize>();

    let server = std::thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let n = req_count_srv.fetch_add(1, Ordering::SeqCst) + 1;
            let resp = match n {
                1 => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                2 => "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                _ => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            };
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            if n <= 2 {
                let _ = backoff_tx.send(n);
            }
        }
    });

    let sem = Arc::new(ReqSemaphore::new(1, Duration::from_secs(5)));
    let sem_probe = Arc::clone(&sem);

    let probe = std::thread::spawn(move || {
        // Check permit availability during both the 1s (attempt 1) and 2s (attempt 2) sleeps.
        for attempt in 1..=2 {
            let seen = backoff_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            assert_eq!(seen, attempt);
            // Allow a few ms for ureq to return and with_retry_with to drop _slot.
            std::thread::sleep(Duration::from_millis(30));
            let start = Instant::now();
            let slot = sem_probe.acquire_with_timeout(Duration::from_millis(200));
            let elapsed = start.elapsed();
            assert!(
                slot.acquired,
                "permit was still held during attempt {} backoff sleep",
                attempt
            );
            assert!(
                elapsed < Duration::from_millis(100),
                "expected immediate permit acquisition during backoff {}, took {:?}",
                attempt,
                elapsed
            );
            drop(slot);
        }
    });

    let url = format!("http://{}/retry-test", addr);
    let resp = with_retry_with(
        || sem.acquire(),
        || agent().get(&url).call().map_err(Box::new),
    )
    .expect("third attempt should succeed");
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.into_string().unwrap(), "ok");

    probe.join().unwrap();
    server.join().unwrap();
    assert_eq!(req_count.load(Ordering::SeqCst), 3);
    assert_eq!(sem.active_count(), 0);
}

#[test]
#[ignore]
fn bench_throttle_fanout_75() {
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn start_mock_server() -> (String, Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let retry_seen = Arc::new(Mutex::new(HashMap::<String, usize>::new()));

        let handle = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if stop_srv.load(Ordering::Relaxed) {
                    break;
                }
                let retry_seen = Arc::clone(&retry_seen);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();

                    let resp = if path.starts_with("/slow/") {
                        std::thread::sleep(Duration::from_millis(200));
                        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nslow"
                    } else if path.starts_with("/retry/") {
                        let count = {
                            let mut map = retry_seen.lock().unwrap();
                            let c = map.entry(path).or_insert(0);
                            *c += 1;
                            *c
                        };
                        if count == 1 {
                            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        } else {
                            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nretry"
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfast"
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        (format!("http://{}", addr), stop, handle)
    }

    fn percentile(sorted: &[u128], pct: usize) -> u128 {
        let idx = ((sorted.len().saturating_sub(1)) * pct) / 100;
        sorted[idx]
    }

    // Baseline model: 10-slot spin-poll throttle + 0-150ms REQ_SEQ jitter + slot held across retry sleep.
    fn run_baseline_fanout(base_url: &str, iter: usize) -> Duration {
        let active = Arc::new(AtomicUsize::new(0));
        let seq = Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let mut handles = Vec::with_capacity(75);
        for i in 0..75usize {
            let url = if i % 10 == 0 {
                format!("{}/retry/{}-{}", base_url, iter, i)
            } else if i % 4 == 0 {
                format!("{}/slow/{}-{}", base_url, iter, i)
            } else {
                format!("{}/fast/{}-{}", base_url, iter, i)
            };
            let active = Arc::clone(&active);
            let seq = Arc::clone(&seq);
            handles.push(std::thread::spawn(move || {
                let s = seq.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis((s % 7) as u64 * 25));
                let mut spins = 0;
                let mut acquired = false;
                while active.fetch_add(1, Ordering::SeqCst) >= 10 {
                    active.fetch_sub(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                    spins += 1;
                    if spins > 200 {
                        break;
                    }
                }
                if spins <= 200 {
                    acquired = true;
                }
                let mut wait = 1u64;
                for attempt in 1..=3u32 {
                    match agent().get(&url).call() {
                        Ok(_) => break,
                        Err(ureq::Error::Status(429 | 500 | 502 | 503, _)) if attempt < 3 => {
                            std::thread::sleep(Duration::from_secs(wait));
                            wait *= 2;
                        }
                        Err(_) => break,
                    }
                }
                if acquired {
                    active.fetch_sub(1, Ordering::SeqCst);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        start.elapsed()
    }

    // New implementation: 24-slot Condvar semaphore + per-attempt with_retry_with.
    fn run_condvar_fanout(sem: &Arc<ReqSemaphore>, base_url: &str, iter: usize) -> Duration {
        let start = Instant::now();
        let mut handles = Vec::with_capacity(75);
        for i in 0..75usize {
            let url = if i % 10 == 0 {
                format!("{}/retry/{}-{}", base_url, iter, i)
            } else if i % 4 == 0 {
                format!("{}/slow/{}-{}", base_url, iter, i)
            } else {
                format!("{}/fast/{}-{}", base_url, iter, i)
            };
            let sem = Arc::clone(sem);
            handles.push(std::thread::spawn(move || {
                let _ = with_retry_with(
                    || sem.acquire(),
                    || agent().get(&url).call().map_err(Box::new),
                );
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        start.elapsed()
    }

    let (base_url, stop, srv) = start_mock_server();
    let addr_only = base_url.trim_start_matches("http://").to_string();
    let sem = Arc::new(ReqSemaphore::new(
        DEFAULT_MAX_CONCURRENT_REQ,
        DEFAULT_THROTTLE_WAIT,
    ));

    let runs = 5usize;
    let mut base_ms = Vec::with_capacity(runs);
    let mut new_ms = Vec::with_capacity(runs);

    for r in 0..runs {
        let d_base = run_baseline_fanout(&base_url, r);
        base_ms.push(d_base.as_millis());
        let d_new = run_condvar_fanout(&sem, &base_url, r + 100);
        new_ms.push(d_new.as_millis());
        assert_eq!(sem.active_count(), 0);
    }

    stop.store(true, Ordering::Relaxed);
    let _ = TcpStream::connect(&addr_only);
    srv.join().unwrap();

    base_ms.sort_unstable();
    new_ms.sort_unstable();

    let base_p50 = percentile(&base_ms, 50);
    let base_p95 = percentile(&base_ms, 95);
    let new_p50 = percentile(&new_ms, 50);
    let new_p95 = percentile(&new_ms, 95);

    println!(
        "75-thread fan-out benchmark ({} runs):\n  baseline (10-slot spin+jitter+held-retry): p50={}ms, p95={}ms, all={:?}\n  condvar  (24-slot cvar+per-attempt):       p50={}ms, p95={}ms, all={:?}",
        runs, base_p50, base_p95, base_ms, new_p50, new_p95, new_ms
    );

    assert!(
        new_p50 < base_p50,
        "expected condvar p50 ({}ms) < baseline p50 ({}ms)",
        new_p50,
        base_p50
    );
    assert!(
        new_p95 < base_p95,
        "expected condvar p95 ({}ms) < baseline p95 ({}ms)",
        new_p95,
        base_p95
    );
}

#[test]
fn public_url_guard_ipv4_ipv6_mapped() {
    // Engellenen IPv4 aralıkları
    for blocked in [
        "http://127.0.0.1/canary",
        "http://127.255.255.254:8080/x",
        "http://10.0.0.1/",
        "http://172.16.0.1/",
        "http://172.31.255.255/",
        "http://192.168.1.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.64.0.1/",
        "http://100.127.255.254/",
        "http://0.0.0.0/",
        "http://224.0.0.1/",
        "http://255.255.255.255/",
        "http://240.0.0.1/",
        "http://localhost/admin",
        "http://sub.localhost/admin",
        // Engellenen IPv6 aralıkları
        "http://[::1]/",
        "http://[::]/",
        "http://[fc00::1]/",
        "http://[fd12:3456::1]/",
        "http://[fe80::1]/",
        "http://[ff02::1]/",
        // Engellenen IPv4-mapped IPv6 adresleri
        "http://[::ffff:127.0.0.1]/",
        "http://[::ffff:10.0.0.1]/",
        "http://[::ffff:172.16.0.1]/",
        "http://[::ffff:192.168.1.1]/",
        "http://[::ffff:169.254.169.254]/",
        "http://[::ffff:100.64.0.1]/",
        // Geçersiz şemalar ve otorite hileleri
        "file:///etc/passwd",
        "ftp://1.1.1.1/file",
        "javascript:alert(1)",
        "data:text/html,hi",
        "http://1.1.1.1@127.0.0.1/",
        "http://127.0.0.1\\@1.1.1.1/",
        "http://nonexistent.invalid.tld.noraltest/",
    ] {
        assert!(
            validate_public_url(blocked).is_err(),
            "engellenmeliydi: {blocked}"
        );
    }

    // Kamuya açık IPv4, IPv6 ve IPv4-mapped IPv6 izinli olmalı
    for allowed in [
        "http://1.1.1.1/",
        "https://8.8.8.8/",
        "https://93.184.216.34/page",
        "http://100.63.255.255/",
        "http://100.128.0.1/",
        "http://172.15.0.1/",
        "http://172.32.0.1/",
        "https://[2606:4700:4700::1111]/",
        "https://[2001:4860:4860::8888]/",
        "http://[::ffff:1.1.1.1]/",
        "https://[::ffff:93.184.216.34]/",
    ] {
        assert!(
            validate_public_url(allowed).is_ok(),
            "izin verilmeliydi: {allowed}"
        );
    }
}

#[test]
fn fetch_page_blocks_direct_and_redirect_loopback() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let canary_html = format!(
        "<html><head><title>Canary</title></head><body><p>SECRET_CANARY_TOKEN {}</p></body></html>",
        "x".repeat(250)
    );
    let canary_clone = canary_html.clone();
    let handle = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /redirect ") {
                    let resp = "HTTP/1.1 302 Found\r\nLocation: /redirect-target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        canary_clone.len(),
                        canary_clone
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    });

    let direct = fetch_page(&format!("http://127.0.0.1:{port}/canary"));
    let redirect = fetch_page(&format!("http://127.0.0.1:{port}/redirect"));
    assert!(direct.is_none(), "direct loopback fetch must be blocked");
    assert!(redirect.is_none(), "302 redirect to loopback must be blocked");

    // Doğrudan engellenen diğer hedefler de None dönmeli
    assert!(fetch_page("http://[::1]/canary").is_none());
    assert!(fetch_page("http://169.254.169.254/latest/meta-data/").is_none());
    assert!(fetch_page("http://[::ffff:127.0.0.1]/canary").is_none());

    let _ = handle.join();
}

#[test]
fn manual_redirect_loop_blocks_301_302_307_308_to_private_targets() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let canary_hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = Arc::clone(&canary_hits);

    let targets = [
        ("/r301", 301, format!("http://127.0.0.1:{port}/canary")),
        ("/r302", 302, "http://169.254.169.254/latest/meta-data/".to_string()),
        ("/r307", 307, format!("http://[::1]:{port}/canary")),
        ("/r308", 308, format!("http://[::ffff:127.0.0.1]:{port}/canary")),
        ("/rrel", 302, "/canary".to_string()),
    ];
    let targets_bg: Vec<(String, u16, String)> = targets
        .iter()
        .map(|(p, c, l)| (p.to_string(), *c, l.clone()))
        .collect();

    let handle = std::thread::spawn(move || {
        for _ in 0..targets_bg.len() {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("");
                if let Some((_, code, loc)) = targets_bg.iter().find(|(p, _, _)| p == path) {
                    let resp = format!(
                        "HTTP/1.1 {code} Redirect\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                    let body = format!("<html><body>{}</body></html>", "x".repeat(250));
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        }
    });

    // Hop 0'da yerel test sunucusuna bağlanmasına izin ver, ancak hop >= 1'de gerçek validate_public_url koşsun.
    let test_agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .redirects(0)
        .build();
    for (path, code, _) in &targets {
        let url = format!("http://127.0.0.1:{port}{path}");
        let res = fetch_page_response_with(&test_agent, &url, |hop, target| {
            if hop == 0 {
                Ok(())
            } else {
                validate_public_url(target)
            }
        });
        assert!(
            res.is_none(),
            "HTTP {code} yönlendirmesi ({path}) engellenmeliydi"
        );
    }

    let _ = handle.join();
    assert_eq!(
        canary_hits.load(Ordering::SeqCst),
        0,
        "engellenen yönlendirme hedefi hiç çağrılmamalıydı"
    );
}

#[test]
fn public_resolver_blocks_private_and_allows_public() {
    use ureq::Resolver;
    let r = PublicResolver;
    assert!(r.resolve("127.0.0.1:80").is_err());
    assert!(r.resolve("[::1]:80").is_err());
    assert!(r.resolve("169.254.169.254:80").is_err());
    assert!(r.resolve("[::ffff:127.0.0.1]:80").is_err());
    assert!(r.resolve("10.0.0.1:443").is_err());
    assert!(r.resolve("1.1.1.1:443").is_ok());
    assert!(r.resolve("[2606:4700:4700::1111]:443").is_ok());
}

