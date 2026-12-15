//! Nöral Web — araştırma rank motoru.
//!
//! LLM değil, next-token yok. Üç gerçek sinyalin birleşimi:
//! 1) BM25-lite (terim frekansı, başlık 2x)
//! 2) Kosinüs benzerliği (TF vektörleri — anlamsal yakınlık sinyali)
//! 3) Kaynak otoritesi + MMR çeşitlilik cezası
//!
//! Dışarıdan gelecek büyük araştırma projesi `RankEngine` trait'ine takılır.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::neural::{self, NetSpec, NetViz, Trace};

#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
pub const DEFAULT_PAGE_SIZE: usize = 30;

/// Ham aday sonuç (fetch.rs canlı doldurur).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub title: String,
    pub url: String,
    pub snippet: String,
    /// Kaynak etiketi: "ddg", "github", "wikipedia", "derin" ...
    pub source: String,
    /// 0 = arama motoru halkası, 1 = sayfa-içi derin halka
    #[serde(default)]
    pub depth: u8,
    /// Çekilen sayfa metni (derin modda dolar, en fazla ~1500 karakter)
    #[serde(default)]
    pub page: String,
}

/// Her sonucun skor dökümü — UI bunu şeffaf gösterir.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreDetail {
    pub bm25: f64,
    pub cosine: f64,
    pub authority: f64,
    pub neural: f64,
    pub classic_norm: f64,
    pub mmr_penalty: f64,
}

/// Skorlanmış sonuç. `hidden` + `feats` sağ paneldeki ağ animasyonunu besler.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ranked {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub source: String,
    pub score: f64,
    pub detail: ScoreDetail,
    pub feats: [f32; neural::N_IN],
    pub hidden: [f32; neural::H2],
}

/// Çalışma raporu — UI'daki "motor" panelini besler.
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub query: String,
    pub candidates: usize,
    pub sources: Vec<String>,
    pub elapsed_ms: u128,
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<NetViz>,
    pub model: neural::ModelInfo,
    pub depth: u8,
    /// Sonuç vermeyen kaynaklar (UI'da gri).
    #[serde(default)]
    pub silent: Vec<String>,
    /// Bu aramanın Apinex maliyeti (USD). Önbellekte 0.
    #[serde(default)]
    pub cost_usd: f64,
    /// Önbellekten mi geldi?
    #[serde(default)]
    pub cached: bool,
    pub search_id: u64,
    pub offset: usize,
    pub limit: usize,
    pub total_results: usize,
    pub has_more: bool,
    pub results: Vec<Ranked>,
}

/// Sayfalama veya mod değişikliği yanıtı — aktif `SearchSession`'dan üretilir.
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageResponse {
    pub search_id: u64,
    pub mode: String,
    pub offset: usize,
    pub limit: usize,
    pub total_results: usize,
    pub has_more: bool,
    pub results: Vec<Ranked>,
}

/// UI sıralama modu anahtarı (`klasik` veya `noral`).
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
pub fn mode_key(r: &Ranked, mode: &str) -> f64 {
    let base = if mode == "noral" {
        r.detail.neural
    } else {
        r.detail.classic_norm
    };
    base * r.detail.mmr_penalty
}

/// Sıralı sonuçlardan istenen moda göre sınırlı sayfa dilimi üretir.
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
pub fn slice_page(
    all: &[Ranked],
    mode: &str,
    offset: usize,
    limit: usize,
) -> (Vec<Ranked>, bool) {
    let page_limit = if limit == 0 { DEFAULT_PAGE_SIZE } else { limit };
    if offset >= all.len() {
        return (Vec::new(), false);
    }
    let mut indices: Vec<usize> = (0..all.len()).collect();
    if mode == "klasik" || mode == "noral" {
        indices.sort_by(|&a, &b| mode_key(&all[b], mode).total_cmp(&mode_key(&all[a], mode)));
    }
    let end = (offset + page_limit).min(indices.len());
    let page = indices[offset..end]
        .iter()
        .map(|&idx| all[idx].clone())
        .collect();
    let has_more = end < indices.len();
    (page, has_more)
}

/// Dış araştırma projesi buraya takılır.
pub trait RankEngine {
    fn score(&self, query_terms: &[String], c: &Candidate) -> (f64, f64);
}

/// Varsayılan motor: BM25-lite + kosinüs, otorite çarpanı ayrı uygulanır.
pub struct NeuralRank;

/// Türkçe körüksüz katlama: ö→o, ü→u, ı→i, ş→s, ğ→g, ç→c (I/İ→i).
/// ASCII yazan kullanıcı ("ozbalci") ile gerçek metin ("özbalcı") buluşur.
pub fn fold_tr(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ç' | 'Ç' => o.push('c'),
            'ğ' | 'Ğ' => o.push('g'),
            'ı' | 'I' | 'İ' => o.push('i'),
            'ö' | 'Ö' => o.push('o'),
            'ş' | 'Ş' => o.push('s'),
            'ü' | 'Ü' => o.push('u'),
            c if c.is_ascii() => o.push(c.to_ascii_lowercase()),
            _ => o.push(c.to_lowercase().next().unwrap_or(c)),
        }
    }
    o
}

const LEV_STACK_MAX: usize = 63;

struct LevScratch {
    stack_prev2: [usize; LEV_STACK_MAX + 1],
    stack_prev1: [usize; LEV_STACK_MAX + 1],
    stack_curr: [usize; LEV_STACK_MAX + 1],
    prev2: Vec<usize>,
    prev1: Vec<usize>,
    curr: Vec<usize>,
}

impl Default for LevScratch {
    fn default() -> Self {
        Self {
            stack_prev2: [0; LEV_STACK_MAX + 1],
            stack_prev1: [0; LEV_STACK_MAX + 1],
            stack_curr: [0; LEV_STACK_MAX + 1],
            prev2: Vec::new(),
            prev1: Vec::new(),
            curr: Vec::new(),
        }
    }
}

fn lev_rows<'a>(
    a: &[char],
    b: &[char],
    mut prev2: &'a mut [usize],
    mut prev1: &'a mut [usize],
    mut curr: &'a mut [usize],
) -> usize {
    let m = b.len();
    for (j, slot) in prev1.iter_mut().enumerate().take(m + 1) {
        *slot = j;
    }
    for i in 1..=a.len() {
        curr[0] = i;
        let ai = a[i - 1];
        for j in 1..=m {
            let sub = prev1[j - 1] + usize::from(ai != b[j - 1]);
            let mut best = sub.min(prev1[j] + 1).min(curr[j - 1] + 1);
            if i > 1 && j > 1 && ai == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(prev2[j - 2] + 1);
            }
            curr[j] = best;
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut curr);
    }
    prev1[m]
}

fn lev_chars(a: &[char], b: &[char], scratch: &mut LevScratch) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let row_len = b.len() + 1;
    if b.len() <= LEV_STACK_MAX {
        lev_rows(
            a,
            b,
            &mut scratch.stack_prev2[..row_len],
            &mut scratch.stack_prev1[..row_len],
            &mut scratch.stack_curr[..row_len],
        )
    } else {
        if scratch.prev2.len() < row_len {
            scratch.prev2.resize(row_len, 0);
            scratch.prev1.resize(row_len, 0);
            scratch.curr.resize(row_len, 0);
        }
        lev_rows(
            a,
            b,
            &mut scratch.prev2[..row_len],
            &mut scratch.prev1[..row_len],
            &mut scratch.curr[..row_len],
        )
    }
}

/// Karakter uzaklığı: Damerau-OSA (bitişik harf takası 1 sayılır: "pyhton"→"python").
/// Kısa tokenlar için yığın tamponlu kayan satırlar, uzun tokenlar için yeniden kullanılabilir vektör.
pub fn lev(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut scratch = LevScratch::default();
    lev_chars(&a_chars, &b_chars, &mut scratch)
}

/// Katlanmış benzerlik 0..1 (1 = aynı).
#[allow(dead_code)] // Test ve masaüstü arayüzleri tarafından kullanılır.
pub fn sim(a: &str, b: &str) -> f64 {
    let (fa, fb) = (fold_tr(a), fold_tr(b));
    let m = fa.chars().count().max(fb.chars().count());
    if m == 0 {
        return 1.0;
    }
    1.0 - lev(&fa, &fb) as f64 / m as f64
}

fn char_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.chars().count()
    }
}

fn fuzzy_cov_folded_parts(query_terms: &[String], parts: &[&str]) -> f64 {
    if query_terms.is_empty() {
        return 0.0;
    }
    let mut toks: Vec<(&str, usize)> = Vec::new();
    for part in parts {
        for tok in part
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|s| !s.is_empty())
        {
            toks.push((tok, char_len(tok)));
        }
    }
    if toks.is_empty() {
        return 0.0;
    }
    let q_chars: Vec<Vec<char>> = query_terms.iter().map(|q| q.chars().collect()).collect();
    let mut scratch = LevScratch::default();
    let mut tok_buf: Vec<char> = Vec::new();
    let mut top = 0.0;
    for (q, qc) in query_terms.iter().zip(&q_chars) {
        let ql = qc.len();
        let mut best = 0.0;
        for &(t, tl) in &toks {
            if t == q.as_str() {
                best = 1.0;
                break;
            }
            // Uzunluk farkı büyükse lev'e girme (hız + yanlış pozitif freni).
            let m = ql.max(tl);
            if m > 2 * (ql.min(tl) + 1) {
                continue;
            }
            // Üst sınır mevcut en iyiyi geçemiyorsa lev'i atla.
            if 1.0 - (ql.abs_diff(tl) as f64 / m as f64) <= best {
                continue;
            }
            tok_buf.clear();
            tok_buf.extend(t.chars());
            let s = 1.0 - lev_chars(qc, &tok_buf, &mut scratch) as f64 / m as f64;
            if s > best {
                best = s;
                if best == 1.0 {
                    break;
                }
            }
        }
        top += best;
    }
    top / query_terms.len() as f64
}

/// Sorgu terimlerinin metindeki en iyi bulanık karşılığı (0..1 ortalama).
/// Katlama sonrası birebirler 1.0 alır; 1-2 harf farklılar 0.8+ ile yakalanır.
#[allow(dead_code)]
pub fn fuzzy_cov(query_terms: &[String], text: &str) -> f64 {
    if query_terms.is_empty() {
        return 0.0;
    }
    let folded = fold_tr(text);
    fuzzy_cov_folded_parts(query_terms, &[folded.as_str()])
}

struct QueryTf<'a> {
    tf: HashMap<&'a str, f64>,
    norm: f64,
}

impl<'a> QueryTf<'a> {
    fn new(query_terms: &'a [String]) -> Self {
        let mut tf: HashMap<&'a str, f64> = HashMap::with_capacity(query_terms.len());
        for t in query_terms {
            *tf.entry(t.as_str()).or_insert(0.0) += 1.0;
        }
        let qn: f64 = tf.values().map(|v| v * v).sum();
        Self {
            tf,
            norm: qn.sqrt(),
        }
    }
}

impl NeuralRank {
    pub fn authority(source: &str) -> f64 {
        match source {
            "gecmis" => 1.4,
            "wikipedia" => 1.25,
            "ddg-özet" => 1.2,
            "wikidata" => 1.2,
            "dbpedia" => 1.2,
            "github" => 1.15,
            "brave" => 1.15,
            "stack" => 1.15,
            "apinex" => 1.2,
            "apinex-derin" => 1.25,
            "exa" => 1.2,
            "tavily" => 1.2,
            "serper" => 1.2,
            "langsearch" => 1.2,
            "arxiv" => 1.1,
            "akademik" => 1.1,
            "hackernews" => 1.1,
            "ddg-web" => 1.05,
            "ddg" => 1.0,
            "bing" => 1.0,
            "npm" => 1.0,
            "crates" => 1.0,
            "mastodon" => 1.0,
            "bluesky" => 1.0,
            "twitter" => 1.05,
            "wiby" => 1.0,
            "cc" => 0.95,
            "derin" => 0.9,
            _ => 0.85,
        }
    }

    fn term_hits_folded(query_terms: &[String], folded_text: &str) -> f64 {
        query_terms
            .iter()
            .map(|q| {
                let hits = folded_text.matches(q.as_str()).count() as f64;
                hits / (hits + 1.2)
            })
            .sum()
    }

    fn cosine_folded_parts(qtf: &QueryTf<'_>, parts: &[&str]) -> f64 {
        if qtf.tf.is_empty() || qtf.norm == 0.0 {
            return 0.0;
        }
        let mut doc: HashMap<&str, f64> = HashMap::new();
        for part in parts {
            for tok in part
                .split(|ch: char| !ch.is_alphanumeric())
                .filter(|s| char_len(s) > 2)
            {
                *doc.entry(tok).or_insert(0.0) += 1.0;
            }
        }
        if doc.is_empty() {
            return 0.0;
        }
        let mut dn = 0.0;
        for v in doc.values() {
            dn += v * v;
        }
        if dn == 0.0 {
            return 0.0;
        }
        let mut dot = 0.0;
        for (t, qv) in &qtf.tf {
            if let Some(dv) = doc.get(t) {
                dot += qv * dv;
            }
        }
        dot / (qtf.norm * dn.sqrt())
    }

    #[allow(dead_code)]
    pub fn cosine(query_terms: &[String], text: &str) -> f64 {
        if query_terms.is_empty() {
            return 0.0;
        }
        let folded = fold_tr(text);
        let qtf = QueryTf::new(query_terms);
        Self::cosine_folded_parts(&qtf, &[folded.as_str()])
    }
}

impl RankEngine for NeuralRank {
    fn score(&self, query_terms: &[String], c: &Candidate) -> (f64, f64) {
        let title_folded = fold_tr(&c.title);
        let snip_folded = fold_tr(&c.snippet);
        let parts = [title_folded.as_str(), snip_folded.as_str()];
        let title = Self::term_hits_folded(query_terms, &title_folded) * 2.0;
        let body = Self::term_hits_folded(query_terms, &snip_folded);
        // Bulanık kapı: 1-2 harf farklı yazımlar (typo, körüksüz Türkçe) skora girer.
        let fuzzy = fuzzy_cov_folded_parts(query_terms, &parts) * 2.0;
        let bm25 = title + body + fuzzy;
        let qtf = QueryTf::new(query_terms);
        let cos = Self::cosine_folded_parts(&qtf, &parts);
        (bm25, cos)
    }
}

/// Türkçe-uyumlu tokenizer: körüksüz katlama + alfanümerik dışı ayraç.
pub fn tokenize(q: &str) -> Vec<String> {
    fold_tr(q)
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|s| char_len(s) > 2)
        .map(|s| s.to_string())
        .collect()
}

fn normalize_folded(folded: &str) -> String {
    folded
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn squished_folded(folded: &str) -> String {
    folded.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Normalize: katlanmış küçük harf, ayraçlar tek boşluk.
#[allow(dead_code)]
pub fn normalize(s: &str) -> String {
    normalize_folded(&fold_tr(s))
}

/// Bitişik: katlanmış alfanümerik ("Berkcan Özbalcı" → "berkcanozbalci").
pub fn squished(s: &str) -> String {
    squished_folded(&fold_tr(s))
}

/// Skorla + nöral ağdan geçir + sırala + MMR çeşitlendir.
/// final = 0.5 * nöral + 0.5 * normalize-klasik (ikisi de 0..1).
pub fn rank<E: RankEngine>(
    engine: &E,
    net: &NetSpec,
    query: &str,
    cands: Vec<Candidate>,
) -> Vec<Ranked> {
    let terms = tokenize(query);

    // 1. tur: klasik ham skorlar (bm25 normalizasyonu için max gerekir)
    let mut raws: Vec<(Candidate, f64, f64, f64)> = Vec::with_capacity(cands.len());
    let mut max_bm25 = 0.0f64;
    for c in cands {
        let auth = NeuralRank::authority(&c.source);
        let (bm25, cos) = if terms.is_empty() {
            (0.0, 0.0)
        } else {
            engine.score(&terms, &c)
        };
        if bm25 > max_bm25 {
            max_bm25 = bm25;
        }
        raws.push((c, bm25, cos, auth));
    }

    // 2. tur: nöral iz + birleşim (12 öznitelik)
    let q_folded = fold_tr(query);
    let qnorm = normalize_folded(&q_folded);
    let qsq = squished_folded(&q_folded);
    let qsq_chars = char_len(&qsq);
    let need_sq = !qnorm.is_empty() || qsq_chars >= 4;
    let qtf = QueryTf::new(&terms);
    let mut scored: Vec<Ranked> = raws
        .into_iter()
        .map(|(c, bm25, cos, auth)| {
            let title_folded = fold_tr(&c.title);
            let snip_folded = if terms.is_empty() {
                String::new()
            } else {
                fold_tr(&c.snippet)
            };
            let (title_cov, snip_cov, all_terms) = if terms.is_empty() {
                (0.0, 0.0, 0.0)
            } else {
                let mut tc = 0usize;
                let mut sc = 0usize;
                let mut ac = 0usize;
                for q in &terms {
                    let in_t = title_folded.contains(q.as_str());
                    let in_s = snip_folded.contains(q.as_str());
                    if in_t {
                        tc += 1;
                    }
                    if in_s {
                        sc += 1;
                    }
                    if in_t || in_s {
                        ac += 1;
                    }
                }
                let n = terms.len() as f64;
                (tc as f64 / n, sc as f64 / n, ac as f64 / n)
            };
            let total_len = (c.title.len() + c.snippet.len()) as f64;
            let concise = 1.0 - (total_len.min(2000.0) / 2000.0);
            // Wiki çöp filtresi: başlıkta sorgudan iz yoksa otorite kırpılır.
            let mut auth = auth;
            if title_cov == 0.0 && c.source == "wikipedia" {
                auth *= 0.6;
            }
            let page_cos = if c.page.is_empty() || terms.is_empty() {
                0.0
            } else {
                let page_folded = fold_tr(&c.page);
                NeuralRank::cosine_folded_parts(&qtf, &[page_folded.as_str()])
            };
            // İSİM AYIRT EDİCİLER (Berkcan Özbalci vs Berkcan Ozan dersi):
            let title_norm = normalize_folded(&title_folded);
            let sq_match = if need_sq {
                let title_sq = squished_folded(&title_folded);
                if title_sq.contains(&qsq) {
                    true
                } else {
                    let url_sq = squished(&c.url);
                    url_sq.contains(&qsq)
                }
            } else {
                false
            };
            let exact = if !qnorm.is_empty() && (title_norm.contains(&qnorm) || sq_match) {
                1.0
            } else {
                0.0
            };
            let surname = match terms.last() {
                Some(last) if title_norm.contains(last.as_str()) => 1.0,
                _ => 0.0,
            };
            let handle = if qsq_chars >= 4 && sq_match {
                1.0
            } else {
                0.0
            };
            let feats = [
                (if max_bm25 > 0.0 { bm25 / max_bm25 } else { 0.0 }) as f32,
                cos as f32,
                (auth / 1.4) as f32,
                title_cov as f32,
                concise as f32,
                snip_cov as f32,
                page_cos as f32,
                (if c.depth == 0 { 1.0 } else { 0.4 }) as f32,
                exact as f32,
                surname as f32,
                all_terms as f32,
                handle as f32,
            ];
            let trace: Trace = neural::forward(net, feats);
            let classic_raw = (bm25 * 0.75 + cos * 4.0) * auth;
            Ranked {
                title: c.title,
                url: c.url,
                snippet: c.snippet,
                source: c.source,
                score: 0.0, // 3. turda yazılır
                detail: ScoreDetail {
                    bm25: r2(bm25),
                    cosine: r2(cos),
                    authority: auth,
                    neural: r2(trace.output as f64),
                    classic_norm: r2(classic_raw),
                    mmr_penalty: 1.0,
                },
                feats: trace.feats,
                hidden: trace.hidden,
            }
        })
        .collect();

    // Klasik ham skoru 0..1'e çek (bu listedeki max'a göre), sonra nöral ile harmanla.
    let max_raw = scored
        .iter()
        .map(|r| r.detail.classic_norm)
        .fold(0.0f64, f64::max)
        .max(1e-9);
    for r in &mut scored {
        let cn = r.detail.classic_norm / max_raw;
        r.detail.classic_norm = r2(cn);
        r.score = r2(0.5 * r.detail.neural + 0.5 * cn);
    }

    // NaN/Inf girse çökmesin — yön aynı (azalan).
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out: Vec<Ranked> = Vec::with_capacity(scored.len());
    for mut r in scored {
        let same_host = out
            .iter()
            .rev()
            .take(2)
            .filter(|p| host_of(&p.url) == host_of(&r.url))
            .count() as f64;
        if same_host > 0.0 {
            let pen = 0.75_f64.powf(same_host);
            r.detail.mmr_penalty = r2(pen);
            r.score = r2(r.score * pen);
        }
        out.push(r);
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn host_of(url: &str) -> &str {
    let u = url.split("://").nth(1).unwrap_or(url);
    u.split('/').next().unwrap_or(u)
}

/// M0 demosu (offline yedek): canlı fetch boş dönerse kullanılır.
#[allow(dead_code)] // Desktop (src/main.rs) tarafından kullanılır.
pub fn mock_candidates(query: &str) -> Vec<Candidate> {
    vec![Candidate {
        title: format!("{} — çevrimdışı önizleme", query),
        url: "https://example.com".into(),
        snippet: "Bağlantı kurulamadı; bu bir yer tutucu sonuçtur.".into(),
        source: "yerli".into(),
        depth: 0,
        page: String::new(),
    }]
}

#[cfg(test)]
pub fn cand(title: &str, url: &str, snippet: &str, source: &str) -> Candidate {
    Candidate {
        title: title.into(),
        url: url.into(),
        snippet: snippet.into(),
        source: source.into(),
        depth: 0,
        page: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baslik_eslesmesi_one_cikar() {
        let r = rank(
            &NeuralRank,
            &crate::neural::net(),
            "paslanmaz celik",
            vec![
                cand("alakasız yazı", "https://a.com/1", "bugün hava güzel", "bing"),
                cand(
                    "paslanmaz çelik rehberi",
                    "https://b.com/2",
                    "paslanmaz çelik hakkında detay",
                    "bing",
                ),
            ],
        );
        assert!(r[0].url.contains("b.com"));
        assert!(r[0].detail.bm25 > 0.0);
    }

    #[test]
    fn ayni_host_cezalandirilir() {
        let r = rank(
            &NeuralRank,
            &crate::neural::net(),
            "test",
            vec![
                cand("test bir", "https://a.com/1", "test", "bing"),
                cand("test iki", "https://a.com/2", "test", "bing"),
                cand("test üç", "https://b.com/3", "test", "bing"),
            ],
        );
        assert!(r[0].url.contains("b.com"));
        assert!(r[2].url.contains("a.com/2"));
        assert!(r[2].detail.mmr_penalty < 1.0);
    }

    #[test]
    fn kosinus_benzerligi_sifirdan_buyuk() {
        let (_, cos) = NeuralRank.score(
            &tokenize("kedi maması"),
            &cand("en iyi kedi maması", "https://x.com", "kedi maması seçimi", "ddg"),
        );
        assert!(cos > 0.3);
    }

    #[test]
    fn katlama_esitler() {
        assert_eq!(fold_tr("Özbalcı"), "ozbalci");
        assert_eq!(fold_tr("IĞDIR Çankırı"), "igdir cankiri");
        assert_eq!(fold_tr("ÜŞENGEÇ"), "usengec");
    }

    #[test]
    fn lev_dogrulugu() {
        assert_eq!(lev("kitap", "kitap"), 0);
        assert_eq!(lev("kitap", "kita"), 1);
        assert_eq!(lev("abc", "xyz"), 3);
        // Bitişik takas tek sayılır.
        assert_eq!(lev("pyhton", "python"), 1);
        assert!(sim("rust", "ruts") > 0.7);
    }

    #[test]
    fn ascii_sorgu_koruklu_sonucu_bulur() {
        // SENARYO 1: kullanıcı körüksüz yazdı ("ozbalci"), sonuç körüklü ("Özbalcı").
        let r = rank(
            &NeuralRank,
            &crate::neural::net(),
            "berkcan ozbalci",
            vec![
                cand("günlük burçlar", "https://a.com/1", "bugün koç burcu", "bing"),
                cand(
                    "Berkcan Özbalcı",
                    "https://b.com/2",
                    "Berkcan Özbalcı projeleri",
                    "github",
                ),
            ],
        );
        assert!(r[0].url.contains("b.com"), "körüksüz sorgu kaybetti");
        assert!(r[0].detail.bm25 > r[1].detail.bm25);
    }

    #[test]
    fn typo_toleransi() {
        // SENARYO 2: tek harf kayması ("pyhton" → "Python").
        assert!(fuzzy_cov(&tokenize("pyhton"), "python dili") > 0.5);
        let r = rank(
            &NeuralRank,
            &crate::neural::net(),
            "pyhton programlama",
            vec![
                cand("araba fiyatları", "https://a.com/1", "ikinci el ilanlar", "bing"),
                cand(
                    "Python programlama rehberi",
                    "https://b.com/2",
                    "python öğren",
                    "bing",
                ),
            ],
        );
        assert!(r[0].url.contains("b.com"), "typo'lu sorgu kaybetti");
    }

    #[test]
    fn berkcan_ayrimi() {
        // "Berkcan Özbalci" sorgusunda tam isim, benzer ismi (Berkcan Ozan) yenmeli —
        // hem nöral hem klasik modda. Eğitilmiş ağla uçtan uca.
        let n = crate::neural::trained_test_net();
        let r = rank(
            &NeuralRank,
            n,
            "Berkcan Özbalci",
            vec![
                cand(
                    "Berkcan Ozan",
                    "https://x.com/berkcanozan",
                    "Berkcan Ozan profili",
                    "twitter",
                ),
                cand(
                    "Berkcan Özbalci",
                    "https://github.com/berkcanozbalci",
                    "Berkcan Özbalci projeleri",
                    "github",
                ),
            ],
        );
        assert!(
            r[0].url.contains("berkcanozbalci"),
            "yanlış birinci: {}",
            r[0].url
        );
        assert!(
            r[0].detail.neural > r[1].detail.neural,
            "nöral skor ters: {} vs {}",
            r[0].detail.neural,
            r[1].detail.neural
        );
    }

    #[test]
    fn rapor_sayfalama_ve_net_atlama() {
        let spec = crate::neural::net();
        let cands: Vec<Candidate> = (0..500)
            .map(|i| {
                cand(
                    &format!("Rust arama sonucu #{}", i),
                    &format!("https://host{}.example.com/sayfa/{}", i % 50, i),
                    &format!("Rust ve nöral sıralama hakkında ayrıntılı özet metni {}", i),
                    if i % 3 == 0 { "github" } else { "ddg" },
                )
            })
            .collect();
        let ranked = rank(&NeuralRank, &spec, "rust noral siralama", cands);
        assert_eq!(ranked.len(), 500);

        let (page0, has_more0) = slice_page(&ranked, "klasik", 0, DEFAULT_PAGE_SIZE);
        assert_eq!(page0.len(), DEFAULT_PAGE_SIZE);
        assert!(has_more0);

        let report_first = Report {
            query: "rust noral siralama".into(),
            candidates: ranked.len(),
            sources: vec!["GitHub(167)".into(), "DDG(333)".into()],
            elapsed_ms: 42,
            engine: "mlp-12-48-28-1 + bm25/cos".into(),
            net: Some(NetViz::from_spec(&spec, 1)),
            model: crate::neural::ModelInfo {
                version: 1,
                clicks: 0,
                trained: true,
            },
            depth: 1,
            silent: vec![],
            cost_usd: 0.0,
            cached: false,
            search_id: 1,
            offset: 0,
            limit: DEFAULT_PAGE_SIZE,
            total_results: ranked.len(),
            has_more: has_more0,
            results: page0.clone(),
        };
        let first_json = serde_json::to_string(&report_first).unwrap();
        assert!(
            first_json.len() < 35_000,
            "İlk rapor 35000 bayttan küçük olmalı, gelen: {}",
            first_json.len()
        );
        assert!(first_json.contains("\"net\":{"));
        assert!(!first_json.contains("\"b1\""));

        let mut report_repeat = report_first;
        report_repeat.net = None;
        let repeat_json = serde_json::to_string(&report_repeat).unwrap();
        assert!(
            repeat_json.len() < 30_000,
            "Tekrar rapor 30000 bayttan küçük olmalı, gelen: {}",
            repeat_json.len()
        );
        assert!(!repeat_json.contains("\"net\""));

        // Son sayfa sınır kontrolü
        let (last_page, has_more_last) = slice_page(&ranked, "noral", 480, DEFAULT_PAGE_SIZE);
        assert_eq!(last_page.len(), 20);
        assert!(!has_more_last);
        let (empty_page, has_more_empty) = slice_page(&ranked, "noral", 500, DEFAULT_PAGE_SIZE);
        assert!(empty_page.is_empty());
        assert!(!has_more_empty);
    }

    fn lev_reference_2d(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        if a.is_empty() {
            return b.len();
        }
        if b.is_empty() {
            return a.len();
        }
        let (n, m) = (a.len(), b.len());
        let mut d = vec![vec![0usize; m + 1]; n + 1];
        for (i, row) in d.iter_mut().enumerate().take(n + 1) {
            row[0] = i;
        }
        for (j, cell) in d[0].iter_mut().enumerate().take(m + 1) {
            *cell = j;
        }
        for i in 1..=n {
            for j in 1..=m {
                let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
                let mut best = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(d[i - 2][j - 2] + 1);
                }
                d[i][j] = best;
            }
        }
        d[n][m]
    }

    #[test]
    fn lev_damerau_osa_ve_turkce_karakterler() {
        let pairs = [
            ("", ""),
            ("", "şeker"),
            ("çay", ""),
            ("pyhton", "python"),
            ("ca", "abc"), // OSA gives 3 (not true Damerau 2)
            ("şğçöüıİ", "ğşçöüıİ"),
            ("İstanbul", "İtsanbul"),
            ("özbalcı", "ozbalci"),
            ("ışıldak", "isildak"),
            ("üşengeç", "uşengec"),
        ];
        for (a, b) in pairs {
            let expected = lev_reference_2d(a, b);
            assert_eq!(lev(a, b), expected, "lev({a:?}, {b:?})");
            assert_eq!(lev(b, a), expected, "lev({b:?}, {a:?})");
        }
        // Multi-byte Turkish characters are measured by char count (1), not UTF-8 byte length (2).
        assert_eq!(lev("ğ", "ş"), 1);
        assert_eq!(lev("çö", "öç"), 1);
        assert_eq!(lev("İı", "ıİ"), 1);
    }

    #[test]
    fn lev_uzun_token_heap_yedegi() {
        // Longer than LEV_STACK_MAX (63) Unicode scalar values exercises the reusable heap fallback.
        let long_a = "ğşçöüı".repeat(12); // 72 chars
        let mut long_b: Vec<char> = long_a.chars().collect();
        long_b.swap(10, 11); // 1 adjacent transposition
        long_b[68] = 'x'; // 1 substitution beyond stack threshold
        let long_b: String = long_b.into_iter().collect();

        assert!(long_a.chars().count() > LEV_STACK_MAX);
        assert_eq!(lev(&long_a, &long_b), lev_reference_2d(&long_a, &long_b));
        assert_eq!(lev(&long_a, &long_b), 2);

        let cov = fuzzy_cov(&[fold_tr(&long_a)], &long_b);
        let expected_cov = 1.0 - 2.0 / 72.0;
        assert!((cov - expected_cov).abs() < 1e-12);
    }

    #[test]
    fn bos_ve_noktalama_kenar_durumlari() {
        assert_eq!(fuzzy_cov(&[], "herhangi bir metin"), 0.0);
        assert_eq!(fuzzy_cov(&tokenize("rust"), "!!! --- ..."), 0.0);
        assert_eq!(NeuralRank::cosine(&[], "rust dili"), 0.0);
        assert_eq!(NeuralRank::cosine(&tokenize("rust"), "!!! --- ..."), 0.0);
        assert_eq!(normalize("  Berkcan — Özbalcı! "), "berkcan ozbalci");
        assert_eq!(squished("  Berkcan — Özbalcı! "), "berkcanozbalci");

        let r = rank(
            &NeuralRank,
            &crate::neural::net(),
            "!!! ---",
            vec![cand("!!!", "https://a.com", "---", "bing")],
        );
        assert_eq!(r.len(), 1);
        assert!(r[0].score.is_finite());
        assert_eq!(r[0].detail.bm25, 0.0);
        assert_eq!(r[0].detail.cosine, 0.0);
    }

    #[test]
    fn ozel_rank_engine_ve_skor_esitligi() {
        struct FixedEngine;
        impl RankEngine for FixedEngine {
            fn score(&self, _query_terms: &[String], _c: &Candidate) -> (f64, f64) {
                (1.5, 0.5)
            }
        }
        let custom = rank(
            &FixedEngine,
            &crate::neural::net(),
            "rust",
            vec![cand("Rust", "https://rust-lang.org", "Sistem dili", "github")],
        );
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].detail.bm25, 1.5);
        assert_eq!(custom[0].detail.cosine, 0.5);

        // Verify NeuralRank + rank produces identical scores to reference formulas.
        let query = "türkçe arama motoru performans optimizasyonu";
        let terms = tokenize(query);
        let cands = vec![
            Candidate {
                title: "Türkçe Arama Motoru Optimizasyonu".into(),
                url: "https://ornek.com/turkcearamamotoruperformansoptimizasyonu".into(),
                snippet: "Arama motoru performans iyileştirme ve Türkçe katlama.".into(),
                source: "github".into(),
                depth: 0,
                page: "Türkçe arama motoru performans optimizasyonu rehberi".into(),
            },
            Candidate {
                title: "Genel Ansiklopedi Maddesi".into(),
                url: "https://tr.wikipedia.org/wiki/Ornek".into(),
                snippet: "Burada aramma motorru performanns kelimeleri var.".into(),
                source: "wikipedia".into(),
                depth: 1,
                page: String::new(),
            },
            Candidate {
                title: "Performans Optimizasyonu Notları".into(),
                url: "https://ornek.com/notlar".into(),
                snippet: "Türkçe metin arama teknikleri.".into(),
                source: "ddg".into(),
                depth: 0,
                page: String::new(),
            },
        ];

        // Check fuzzy_cov and cosine parity against reference for each candidate.
        for c in &cands {
            let combined = format!("{} {}", c.title, c.snippet);
            let expected_cos = NeuralRank::cosine(&terms, &combined);
            let expected_fuzzy = fuzzy_cov(&terms, &combined);
            let (bm25, cos) = NeuralRank.score(&terms, c);
            let t_hits: f64 = terms
                .iter()
                .map(|q| {
                    let h = fold_tr(&c.title).matches(q.as_str()).count() as f64;
                    h / (h + 1.2)
                })
                .sum();
            let s_hits: f64 = terms
                .iter()
                .map(|q| {
                    let h = fold_tr(&c.snippet).matches(q.as_str()).count() as f64;
                    h / (h + 1.2)
                })
                .sum();
            let expected_bm25 = t_hits * 2.0 + s_hits + expected_fuzzy * 2.0;
            assert!((bm25 - expected_bm25).abs() < 1e-12);
            assert!((cos - expected_cos).abs() < 1e-12);
        }

        let ranked = rank(&NeuralRank, &crate::neural::net(), query, cands);
        assert_eq!(ranked.len(), 3);
        assert!(ranked[0].url.contains("turkcearamamotoruperformansoptimizasyonu"));
        assert_eq!(ranked[0].feats[8], 1.0); // exact
        assert_eq!(ranked[0].feats[11], 1.0); // handle
        assert!(ranked[0].feats[6] > 0.5); // page_cos
        // Wikipedia candidate with title_cov == 0.0 gets 0.6x authority penalty (1.25 * 0.6 = 0.75).
        let wiki = ranked
            .iter()
            .find(|r| r.source == "wikipedia")
            .expect("wikipedia candidate");
        assert!((wiki.detail.authority - 0.75).abs() < 1e-12);
    }
}
