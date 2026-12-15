//! NoralWeb CLI — çekirdeğin terminal cephesi (Windows + Linux).
//!
//! Çekirdek (fetch/research/neural/nim) masaüstünden #[path] ile alınır:
//! kopya YOK, masaüstü gelişince CLI otomatik güncellenir.
//! GUI bağımlılığı yok (ureq-only) — her yerde derlenir.
//!
//! Kullanım:
//!   noral-cli "sorgu" [--fast] [--apx0|--apx1|--apx2] [--limit N] [--json]
//!   noral-cli --agent "soru" [--osint]
//!   noral-cli --testmode
//!   noral-cli --help

#[path = "../../src/fetch/mod.rs"]
mod fetch;
#[path = "../../src/research.rs"]
mod research;
#[path = "../../src/neural.rs"]
mod neural;
#[path = "../../src/nim.rs"]
mod nim;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

// ---------- renkli terminal sahne (sıfır bağımlılık, ANSI) ----------
const C_RST: &str = "\x1b[0m";
const C_B: &str = "\x1b[1m";
const C_CY: &str = "\x1b[36m";
const C_MG: &str = "\x1b[35m";
const C_YL: &str = "\x1b[33m";
const C_DM: &str = "\x1b[90m";
const C_GN: &str = "\x1b[32m";
const C_RD: &str = "\x1b[31m";

const SURUM: &str = env!("CARGO_PKG_VERSION");

/// Renk kararı (çalışma-anı): boru/NO_COLOR/dumb uçta ANSI kapat.
fn renk_acik() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        use std::io::IsTerminal;
        std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
            && std::io::stdout().is_terminal()
    })
}

struct Pal {
    b: &'static str,
    cy: &'static str,
    mg: &'static str,
    yl: &'static str,
    dm: &'static str,
    gn: &'static str,
    rd: &'static str,
    rst: &'static str,
}

fn pal() -> Pal {
    if renk_acik() {
        Pal { b: C_B, cy: C_CY, mg: C_MG, yl: C_YL, dm: C_DM, gn: C_GN, rd: C_RD, rst: C_RST }
    } else {
        Pal { b: "", cy: "", mg: "", yl: "", dm: "", gn: "", rd: "", rst: "" }
    }
}

/// Terminal genişliği (COLUMNS yoksa 80), kartlar buna göre dizilir.
fn term_w() -> usize {
    std::env::var("COLUMNS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(80).clamp(64, 110)
}

fn kar_say(s: &str) -> usize {
    s.chars().count()
}

/// Terminal kaçış dizilerini (CSI, OSC, DCS/SOS/PM/APC, 2-bayt ESC) ve güvensiz
/// kontrol / bidi karakterlerini temizler.
fn sanitize_term(s: &str, allow_newlines: bool) -> String {
    const MAX_CSI_LEN: usize = 64;
    const MAX_OSC_LEN: usize = 512;
    const MAX_ESC_INTER: usize = 8;

    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;

    while i < len {
        let ch = chars[i];

        // 7-bit CSI (\x1b[) veya 8-bit CSI (\u{009B})
        if (ch == '\x1b' && chars.get(i + 1) == Some(&'[')) || ch == '\u{009b}' {
            let mut j = if ch == '\x1b' { i + 2 } else { i + 1 };
            let mut steps = 0usize;
            while j < len && steps < MAX_CSI_LEN {
                let c = chars[j];
                if matches!(c, '\x20'..='\x3f') {
                    j += 1;
                    steps += 1;
                } else if matches!(c, '\x40'..='\x7e') {
                    j += 1;
                    break;
                } else {
                    break;
                }
            }
            i = j;
            continue;
        }

        // 7-bit OSC/DCS/SOS/PM/APC (\x1b], \x1bP, \x1bX, \x1b^, \x1b_)
        // veya 8-bit karşılıkları (\u{009D}, \u{0090}, \u{0098}, \u{009E}, \u{009F})
        let is_7bit_str = ch == '\x1b' && matches!(chars.get(i + 1), Some(&']' | &'P' | &'X' | &'^' | &'_'));
        let is_8bit_str = matches!(ch, '\u{009d}' | '\u{0090}' | '\u{0098}' | '\u{009e}' | '\u{009f}');
        if is_7bit_str || is_8bit_str {
            let mut j = if is_7bit_str { i + 2 } else { i + 1 };
            let mut steps = 0usize;
            while j < len && steps < MAX_OSC_LEN {
                let c = chars[j];
                if c == '\x07' || c == '\u{009c}' {
                    j += 1;
                    break;
                }
                if c == '\x1b' && chars.get(j + 1) == Some(&'\\') {
                    j += 2;
                    break;
                }
                if c == '\n' {
                    break;
                }
                j += 1;
                steps += 1;
            }
            i = j;
            continue;
        }

        // Diğer ESC dizileri: 2-bayt ESC (\x1bc, \x1b7, vb.) veya ara baytlı (\x1b(B)
        if ch == '\x1b' {
            let mut j = i + 1;
            let mut steps = 0usize;
            while j < len && steps < MAX_ESC_INTER && matches!(chars[j], '\x20'..='\x2f') {
                j += 1;
                steps += 1;
            }
            if j < len && matches!(chars[j], '\x30'..='\x7e') {
                j += 1;
            }
            i = j;
            continue;
        }

        i += 1;

        if allow_newlines && ch == '\n' {
            out.push('\n');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        // Görsel URL aldatmacasını önlemek için Unicode bidi kontrol karakterlerini at.
        if matches!(
            ch,
            '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{061c}'
        ) {
            continue;
        }
        out.push(ch);
    }

    out
}

/// Uzunsa … ile kırp (Türkçe-güvenli: karakter sayar).
fn kisalt(s: &str, n: usize) -> String {
    if kar_say(s) <= n {
        return s.to_string();
    }
    let mut k: String = s.chars().take(n.saturating_sub(1)).collect();
    k.push('…');
    k
}

/// Kelime-bazlı satırlara böl (uzun tek kelimeyi kırpar).
fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut sat = Vec::new();
    let mut cur = String::new();
    let mut n = 0usize;
    for kel in s.split_whitespace() {
        let kl = kar_say(kel);
        if kl >= w {
            if !cur.is_empty() {
                sat.push(std::mem::take(&mut cur));
                n = 0;
            }
            sat.push(kisalt(kel, w));
            continue;
        }
        if n > 0 && n + 1 + kl > w {
            sat.push(std::mem::take(&mut cur));
            n = 0;
        }
        if n > 0 {
            cur.push(' ');
            n += 1;
        }
        cur.push_str(kel);
        n += kl;
    }
    if !cur.is_empty() {
        sat.push(cur);
    }
    sat
}

/// 10 hücreli skor çubuğu: ████████░░
fn skor_bar(s: f64) -> String {
    let dolu = (s.clamp(0.0, 1.0) * 10.0).round() as usize;
    "█".repeat(dolu) + &"░".repeat(10usize.saturating_sub(dolu))
}

fn skor_renk(p: &Pal, s: f64) -> &'static str {
    if s >= 0.7 {
        p.gn
    } else if s >= 0.4 {
        p.yl
    } else {
        p.rd
    }
}

/// Kutu gövde satırı: `│ içerik (sağa boşluklu) │`. `duz` renksiz uzunluktur.
fn kutu_satir_to(out: &mut impl std::io::Write, p: &Pal, ic: usize, duz: usize, renkli: &str) {
    let bos = " ".repeat(ic.saturating_sub(1 + duz));
    let _ = writeln!(out, "{}│{} {}{}{}│{}", p.b, p.rst, renkli, bos, p.b, p.rst);
}

fn kutu_satir(p: &Pal, ic: usize, duz: usize, renkli: &str) {
    kutu_satir_to(&mut std::io::stdout().lock(), p, ic, duz, renkli);
}

/// Başlıklı kutu: üstte `╭─ başlık ──╮`, altta `╰──╯`.
fn panel(p: &Pal, w: usize, baslik: &str, satirlar: &[String]) {
    let ic = w.saturating_sub(2);
    let temiz_baslik = sanitize_term(baslik, false);
    let b = kisalt(&temiz_baslik, ic.saturating_sub(4));
    let duz = format!("╭─ {} ", b);
    let dolgu = "─".repeat(ic.saturating_sub(kar_say(&duz)));
    println!("{}╭─ {}{}{} {}{}╮{}", p.b, p.cy, b, p.b, dolgu, p.rst, p.rst);
    for s in satirlar {
        let temiz = sanitize_term(s, false);
        kutu_satir(p, ic, kar_say(&temiz), &temiz);
    }
    println!("{}╰{}╯{}", p.b, "─".repeat(ic), p.rst);
}

/// Virgüllü liste kutusuz yazılır (en_cok satırı aşarsa toplamı söyler).
fn liste(p: &Pal, w: usize, etiket: &str, items: &[String], en_cok: usize) {
    if items.is_empty() {
        return;
    }
    let temiz_etiket = sanitize_term(etiket, false);
    let temiz_items: Vec<String> = items.iter().map(|it| sanitize_term(it, false)).collect();
    let girinti = " ".repeat(kar_say(&temiz_etiket) + 2);
    let satirlar = wrap(&temiz_items.join(" · "), w.saturating_sub(kar_say(&temiz_etiket) + 4));
    for (i, s) in satirlar.iter().take(en_cok).enumerate() {
        if i == 0 {
            println!("{}{}:{} {}", p.dm, temiz_etiket, p.rst, s);
        } else {
            println!("{}{}", girinti, s);
        }
    }
    if satirlar.len() > en_cok {
        println!("{}{}… (toplam {})", girinti, p.dm, items.len());
    }
}

fn banner() {
    let p = pal();
    println!("{mg}{b}  ███╗   ██╗{cy} ██████╗ ██████╗  █████╗ ██╗     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ████╗  ██║{cy}██╔═══██╗██╔══██╗██╔══██╗██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██╔██╗ ██║{cy}██║   ██║██████╔╝███████║██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██║╚██╗██║{cy}██║   ██║██╔══██╗██╔══██║██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██║ ╚████║{cy}╚██████╔╝██║  ██║██║  ██║███████╗{rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ╚═╝  ╚═══╝{cy} ╚═════╝ ╚═╝  ╚═╝╚═╝  ╚═╝╚══════╝{rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{dm}  ── nöral araştırma motoru · 70+ canlı kaynak · MLP sıralayıcı · v{SURUM} ──{rst}", dm = p.dm, rst = p.rst);
}

/// Spinner yalnızca stderr bir terminal ise ve TERM="dumb" değilse çalışır.
fn spinner_acik_mi(stderr_is_tty: bool, term: Option<&str>) -> bool {
    stderr_is_tty && term != Some("dumb")
}

fn spinner_etkin() -> bool {
    use std::io::IsTerminal;
    let term = std::env::var("TERM").ok();
    spinner_acik_mi(std::io::stderr().is_terminal(), term.as_deref())
}

/// Bekleme imleci koruyucusu: kapalıysa thread açmadan no-op döner.
struct Spinner {
    handle: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Spinner {
    fn disabled() -> Self {
        Self {
            handle: None,
            stop: Arc::new(AtomicBool::new(true)),
        }
    }

    #[cfg(test)]
    fn is_active(&self) -> bool {
        self.handle.is_some()
    }

    fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Animasyonlu bekleme imleci (süre sayaçlı, stderr'e yazar). Kapalıysa no-op döner.
fn spin_if(enabled: bool, mesaj: &str) -> Spinner {
    if !enabled {
        return Spinner::disabled();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let m = mesaj.to_string();
    let h = std::thread::spawn(move || {
        let p = pal();
        let t0 = std::time::Instant::now();
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            eprint!(
                "\r{cy}{frm}{rst} {msg} {dm}{sn}sn{rst}",
                cy = p.cy,
                frm = frames[i % frames.len()],
                rst = p.rst,
                msg = m,
                dm = p.dm,
                sn = t0.elapsed().as_secs()
            );
            let _ = std::io::Write::flush(&mut std::io::stderr());
            std::thread::sleep(Duration::from_millis(80));
            i += 1;
        }
        eprint!("\r\x1b[2K");
        let _ = std::io::Write::flush(&mut std::io::stderr());
    });
    Spinner {
        handle: Some(h),
        stop,
    }
}

fn spin(mesaj: &str) -> Spinner {
    spin_if(spinner_etkin(), mesaj)
}

fn has_non_empty_host(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if host_port.is_empty() {
        return false;
    }
    if host_port.starts_with('[') {
        matches!(host_port.find(']'), Some(end) if end > 1)
    } else {
        let host = host_port.split(':').next().unwrap_or("");
        !host.is_empty()
    }
}

/// Yalnızca geçerli `http://` veya `https://` URL'lerine izin verir.
/// Kontrol karakterlerini, iç boşlukları ve Unicode satır ayırıcılarını reddeder.
fn validate_open_url(u: &str) -> Result<&str, &'static str> {
    if u.chars()
        .any(|c| c.is_ascii_control() || c.is_control() || c == '\u{2028}' || c == '\u{2029}')
    {
        return Err("kontrol karakteri veya satır ayırıcı yasak");
    }
    let trimmed = u.trim();
    if trimmed.is_empty() {
        return Err("boş URL");
    }
    if trimmed.chars().any(|c| c.is_whitespace()) {
        return Err("URL içinde boşluk yasak");
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &trimmed[7..]
    } else if lower.starts_with("https://") {
        &trimmed[8..]
    } else {
        return Err("yalnızca http:// ve https:// desteklenir");
    };
    if !has_non_empty_host(rest) {
        return Err("geçersiz veya boş sunucu adı");
    }
    Ok(trimmed)
}

fn open_url_command_for_os<'a>(
    url: &'a str,
    target_os: &str,
) -> (&'static str, Vec<&'a str>) {
    match target_os {
        "windows" => ("rundll32", vec!["url.dll,FileProtocolHandler", url]),
        "macos" => ("open", vec!["--", url]),
        _ => ("xdg-open", vec![url]),
    }
}

fn open_url(u: &str) -> Result<(), String> {
    let trimmed = validate_open_url(u).map_err(|e| e.to_string())?;
    let validated = fetch::validate_http_url(trimmed).map_err(|e| e.to_string())?;
    let (program, args) = open_url_command_for_os(&validated, std::env::consts::OS);
    std::process::Command::new(program)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Tek sonuç kartı: başlıklı üst çizgi + başlık + url/kaynak + 3 satıra kadar özet.
fn kart_to(out: &mut impl std::io::Write, p: &Pal, no: usize, r: &research::Ranked, w: usize) {
    let ic = w.saturating_sub(2);
    let skor = format!("{:.2}", r.score);
    let bar = skor_bar(r.score);
    let rk = skor_renk(p, r.score);
    let duz = format!("╭─ {} ─ [{}] {} ", no, skor, bar);
    let dolgu = "─".repeat(ic.saturating_sub(kar_say(&duz)));
    let _ = writeln!(
        out,
        "{b}╭─ {yl}{b}{no}{rst}{b} ─ [{rk}{skor}{rst}{b}] {rk}{bar}{rst}{b} {dolgu}╮{rst}",
        b = p.b, yl = p.yl, no = no, rst = p.rst, rk = rk, skor = skor, bar = bar, dolgu = dolgu
    );
    let title = sanitize_term(&r.title, false);
    let url = sanitize_term(&r.url, false);
    let source = sanitize_term(&r.source, false);
    let snippet = sanitize_term(&r.snippet, false);
    let baslik = kisalt(&title, ic.saturating_sub(1));
    kutu_satir_to(out, p, ic, kar_say(&baslik), &format!("{}{}{}{}", p.b, p.cy, baslik, p.rst));
    let url_duz = kisalt(&url, ic.saturating_sub(kar_say(&source) + 6));
    let url_renkli = format!("{}{}{} · {}{}{}", p.dm, url_duz, p.rst, p.mg, source, p.rst);
    kutu_satir_to(out, p, ic, kar_say(&format!("{} · {}", url_duz, source)), &url_renkli);
    for s in wrap(&snippet, ic.saturating_sub(1)).into_iter().take(3) {
        kutu_satir_to(out, p, ic, kar_say(&s), &s);
    }
    let _ = writeln!(out, "{}╰{}╯{}", p.b, "─".repeat(ic), p.rst);
}

fn kart(p: &Pal, no: usize, r: &research::Ranked, w: usize) {
    kart_to(&mut std::io::stdout().lock(), p, no, r, w);
}

/// Sonuç açma istemi: numara → tarayıcıda aç, Enter/q → geri.
fn open_prompt(results: &[research::Ranked]) {
    use std::io::{BufRead, IsTerminal};
    if results.is_empty() || !std::io::stdin().is_terminal() {
        return;
    }
    let p = pal();
    loop {
        print!("{yl}❯{rst} no ile aç · Enter ile kapat: ", yl = p.yl, rst = p.rst);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let t = line.trim();
        if t.is_empty() || t == "q" {
            return;
        }
        match t.parse::<usize>() {
            Ok(n) if n >= 1 && n <= results.len() => {
                match open_url(&results[n - 1].url) {
                    Ok(()) => println!("{gn}✓ açıldı:{rst} {}", results[n - 1].url, gn = p.gn, rst = p.rst),
                    Err(e) => println!("{rd}✗ açılamadı:{rst} {} ({})", results[n - 1].url, e, rd = p.rd, rst = p.rst),
                }
            }
            _ => println!("{rd}1-{len} arası bir numara yaz{rst}", rd = p.rd, len = results.len(), rst = p.rst),
        }
    }
}

fn yardim() {
    let p = pal();
    println!("{mg}{b}noral-cli{rst} {dm}v{SURUM} — nöral araştırma motoru (terminal){rst}", mg = p.mg, b = p.b, rst = p.rst, dm = p.dm);
    panel(&p, 72, "kullanım", &[
        "noral \"sorgu\" [--fast] [--apx0|--apx1|--apx2] [--limit N] [--json]".to_string(),
        "noral --agent \"soru\" [--osint]".to_string(),
        "noral --testmode".to_string(),
    ]);
    panel(&p, 72, "notlar", &[
        "Araştırma: 70+ canlı kaynak → MLP sıralama → kartlar.".to_string(),
        "Ajan: NIM anahtarı gerekir (NIM_KEY env veya anahtar dosyası).".to_string(),
    ]);
}

fn arastir(query: &str, deep: bool, apx: u8, limit: usize, json: bool) {
    use std::time::Instant;
    let t0 = Instant::now();
    let spinner = if json {
        // JSON çıktısında animasyon kapalıdır (thread açılmaz).
        Spinner::disabled()
    } else {
        spin("kaynaklar taranıyor…")
    };
    let snap = neural::load_or_train();
    let (cands, sources, silent, cost) = fetch::live_search(query, deep, apx);
    let raw_candidates = cands.len();
    let results = research::rank(&research::NeuralRank, &snap.net, query, cands);
    spinner.stop();
    if json {
        let rep = serde_json::json!({
            "query": query,
            "candidates": raw_candidates,
            "sources": sources,
            "silent": silent,
            "elapsed_ms": t0.elapsed().as_millis(),
            "cost_usd": cost,
            "results": results.iter().take(limit).map(|r| serde_json::json!({
                "title": r.title, "url": r.url, "snippet": r.snippet,
                "source": r.source, "score": r.score,
                "neural": r.detail.neural, "classic": r.detail.classic_norm,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
        return;
    }
    let p = pal();
    let w = term_w();
    let gosteren = results.len().min(limit);
    let ms = t0.elapsed().as_millis();
    let sure = if ms < 1000 {
        format!("{}ms", ms)
    } else {
        format!("{:.1}sn", ms as f64 / 1000.0)
    };
    let ucret = if cost > 0.0 { format!("~${:.4}", cost) } else { "ücretsiz".to_string() };
    let temiz_sorgu = sanitize_term(query, false);
    panel(&p, w, &format!("\"{}\"", kisalt(&temiz_sorgu, w / 2)), &[format!(
        "{} sonuç · {} aday · {} kaynak · {} · {}",
        results.len(),
        raw_candidates,
        sources.len(),
        sure,
        ucret
    )]);
    liste(&p, w, "kaynaklar", &sources, 2);
    if !silent.is_empty() {
        liste(&p, w, "suskun", &silent, 1);
    }
    println!();
    for (i, r) in results.iter().take(limit).enumerate() {
        kart(&p, i + 1, r, w);
    }
    if gosteren > 0 {
        println!(
            "{dm}gösteriliyor: {g}/{t}{rst}",
            dm = p.dm,
            g = gosteren,
            t = results.len(),
            rst = p.rst
        );
    }
    open_prompt(&results[..gosteren]);
}

fn testmodu() {
    let p = pal();
    let s = neural::load_or_train();
    let probes = neural::self_test(&s.net);
    let pass = probes.iter().filter(|pr| pr.pass).count();
    panel(&p, 64, "çekirdek testi", &[
        format!("{} · {} parametre · prob {}/{}", s.net.arch, s.net.params, pass, probes.len()),
        format!("eğitim: {} çift · model v{} · {} tıklama", neural::BASE_PAIRS.len(), s.version, s.clicks),
    ]);
    for pr in &probes {
        let isaret = if pr.pass {
            format!("{}✓{}", p.gn, p.rst)
        } else {
            format!("{}✗{}", p.rd, p.rst)
        };
        println!("  {} {} → {} ({})", isaret, pr.name, pr.output, pr.expect);
    }
}

const MAX_TOOL_WORKERS: usize = 3;

#[derive(Debug, Default)]
struct ToolOutcome {
    out: String,
    evidence: Vec<String>,
}

enum CliNetJob {
    WebSearch { query: String },
    FetchPage { url: String },
}

/// Bağımsız ağ işlerini en fazla `max_workers` scoped thread ile paralel yürütür.
/// Tek iş varsa thread açmadan doğrudan çağıran thread üzerinde çalıştırır.
fn run_jobs_bounded<J, R, F>(jobs: Vec<J>, max_workers: usize, exec: F) -> Vec<R>
where
    J: Send,
    R: Send,
    F: Fn(J) -> R + Sync,
{
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let cap = max_workers.max(1).min(total);
    if cap == 1 {
        return jobs.into_iter().map(exec).collect();
    }
    let queue = std::sync::Mutex::new(jobs.into_iter().enumerate());
    let results: std::sync::Mutex<Vec<Option<R>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());

    std::thread::scope(|s| {
        for _ in 0..cap {
            let queue = &queue;
            let results = &results;
            let exec = &exec;
            s.spawn(move || loop {
                let item = {
                    let mut guard = queue.lock().unwrap();
                    guard.next()
                };
                let Some((pos, job)) = item else {
                    break;
                };
                let res = exec(job);
                let mut out_guard = results.lock().unwrap();
                out_guard[pos] = Some(res);
            });
        }
    });

    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("her iş sonuç üretmeli"))
        .collect()
}

/// Bir CLI ajan turunun araç çağrılarını üç aşamada yürütür:
/// 1) Plan (sıralı): seen_q güncellenir, tekrar sorgular ve desteklenmeyen yerel araçlar çözülür.
/// 2) Paralel yürütme (en fazla 3 işçi): web_search ve fetch_page paralel koşar.
/// 3) Sıralı işleme: evidence (<10) ve tool mesajları özgün sırada yazılır.
fn execute_cli_turn<ExecNet>(
    tool_calls: &[nim::ToolCall],
    seen_q: &mut std::collections::HashSet<String>,
    evidence: &mut Vec<String>,
    messages: &mut Vec<nim::Msg>,
    exec_net: ExecNet,
) where
    ExecNet: Fn(CliNetJob) -> ToolOutcome + Sync,
{
    let mut slots: Vec<Option<ToolOutcome>> = (0..tool_calls.len()).map(|_| None).collect();
    let mut net_jobs: Vec<(usize, CliNetJob)> = Vec::new();

    // 1) Plan aşaması.
    for (idx, tc) in tool_calls.iter().enumerate() {
        match tc.name.as_str() {
            "web_search" => {
                let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                if !seen_q.insert(qn) {
                    slots[idx] = Some(ToolOutcome {
                        out: serde_json::json!({"error": "bu sorguyu zaten aradın."}).to_string(),
                        evidence: Vec::new(),
                    });
                } else {
                    net_jobs.push((idx, CliNetJob::WebSearch { query: q.to_string() }));
                }
            }
            "fetch_page" => {
                let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                net_jobs.push((idx, CliNetJob::FetchPage { url: u.to_string() }));
            }
            _ => {
                slots[idx] = Some(ToolOutcome {
                    out: serde_json::json!({"note": "CLI'de sekme/harvest yok; URL'leri yanıtta listele."}).to_string(),
                    evidence: Vec::new(),
                });
            }
        }
    }

    // 2) Sınırlı paralel yürütme aşaması (en fazla MAX_TOOL_WORKERS = 3 işçi).
    let net_outcomes = run_jobs_bounded(net_jobs, MAX_TOOL_WORKERS, |(idx, job)| {
        (idx, exec_net(job))
    });
    for (idx, outcome) in net_outcomes {
        slots[idx] = Some(outcome);
    }

    // 3) Sıralı işleme aşaması.
    for (tc, slot) in tool_calls.iter().zip(slots.into_iter()) {
        let outcome = slot.expect("her araç çağrısı sonuç üretmeli");
        for ev in outcome.evidence {
            if evidence.len() < 10 {
                evidence.push(ev);
            }
        }
        messages.push(nim::Msg {
            role: "tool".into(),
            content: outcome.out,
            tool_calls: None,
            tool_call_id: Some(tc.id.clone()),
        });
    }
}

fn ajan(message: &str, mode: &str) {
    let key = match nim::nim_key() {
        Some(k) => k,
        None => {
            return Err(CliError::MissingKey(
                "NIM anahtarı yok: NIM_KEY env ver ya da masaüstünden kaydet.".to_string(),
            ));
        }
    };
    let snap = neural::load_or_train();
    let p = pal();
    let mut sys = nim::sys_prompt(mode);
    sys.push_str("\nCLI NOTU: harvest ve sekme araçları YOK; open_tab yerine URL'leri yanıtta KANIT LİNKLERİ olarak listele, fetch_page ile oku.");
    let mut messages = vec![nim::Msg {
        role: "system".into(),
        content: sys,
        tool_calls: None,
        tool_call_id: None,
    }];
    messages.push(nim::Msg {
        role: "user".into(),
        content: message.chars().take(2000).collect(),
        tool_calls: None,
        tool_call_id: None,
    });
    let tools = nim::tools_schema(false);
    let mut evidence: Vec<String> = Vec::new();
    let mut seen_q = std::collections::HashSet::new();
    let mut adim = 0usize;
    for _step in 0..6 {
        let (sh, ss) = spin("model düşünüyor…");
        let sonuc = nim::chat(&key, nim::DEFAULT_MODEL, &messages, &tools, None);
        ss.store(true, Ordering::Relaxed);
        let _ = sh.join();
        let reply = match sonuc {
            Ok(r) => r,
            Err(e) => {
                eprintln!("model hatası: {}", sanitize_term(&e, false));
                break;
            }
        };
        if reply.tool_calls.is_empty() {
            if reply.content.trim().is_empty() && !evidence.is_empty() {
                println!("{}{}── bulgular ──{}", p.b, p.cy, p.rst);
                println!("{}", sanitize_term(&evidence.join("\n"), true));
            } else {
                println!("{}", sanitize_term(&reply.content, true));
            }
            return Ok(());
        }
        adim += 1;
        eprintln!(
            "{}◆ adım {}:{} {}",
            p.cy,
            adim,
            p.rst,
            reply
                .tool_calls
                .iter()
                .map(|t| sanitize_term(&t.name, false))
                .collect::<Vec<_>>()
                .join(" + ")
        );
        messages.push(nim::Msg {
            role: "assistant".into(),
            content: reply.content.clone(),
            tool_calls: Some(reply.tool_calls.iter().map(|t| t.to_out()).collect()),
            tool_call_id: None,
        });
        for tc in &reply.tool_calls {
            let out = if let Some(err) = &tc.parse_error {
                serde_json::json!({"error": format!("geçersiz araç argümanı: {}", err)}).to_string()
            } else {
                match tc.name.as_str() {
                "web_search" => {
                    let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                    let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                    if !seen_q.insert(qn) {
                        serde_json::json!({"error": "bu sorguyu zaten aradın."}).to_string()
                    } else {
                        let (cands, _, _, _) = fetch::live_search(q, false, 1);
                        let ranked = research::rank(&research::NeuralRank, &snap.net, q, cands);
                        for c in ranked.iter().take(5) {
                            if evidence.len() < 10 {
                                evidence.push(format!(
                                    "- {} ({})",
                                    c.title.chars().take(90).collect::<String>(),
                                    c.url
                                ));
                            }
                        }
                        let top: Vec<serde_json::Value> = ranked
                            .into_iter()
                            .take(12)
                            .map(|c| {
                                serde_json::json!({
                                    "title": c.title,
                                    "url": c.url,
                                    "snippet": c.snippet.chars().take(220).collect::<String>(),
                                })
                            })
                            .collect();
                        serde_json::json!({ "results": top }).to_string()
                    }
                }
                "fetch_page" => {
                    let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                    match fetch::fetch_page(u) {
                        Some(p) => {
                            if evidence.len() < 10 {
                                evidence.push(format!(
                                    "- SAYFA {}: {}",
                                    p.title.chars().take(80).collect::<String>(),
                                    p.text.chars().take(300).collect::<String>()
                                ));
                            }
                            serde_json::json!({
                                "title": c.title,
                                "url": c.url,
                                "snippet": c.snippet.chars().take(220).collect::<String>(),
                            })
                        })
                        .collect();
                    ToolOutcome {
                        out: serde_json::json!({ "results": top }).to_string(),
                        evidence: ev,
                    }
                }
                _ => serde_json::json!({"note": "CLI'de sekme/harvest yok; URL'leri yanıtta listele."}).to_string(),
                }
            };
            messages.push(nim::Msg {
                role: "tool".into(),
                content: out,
                tool_calls: None,
                tool_call_id: Some(tc.id.clone()),
            });
        }
    }
    if !evidence.is_empty() {
        println!("{}{}── bulgular ──{}", p.b, p.cy, p.rst);
        println!("{}", sanitize_term(&evidence.join("\n"), true));
    }
    Ok(())
}

/// Etkileşimli menü: düz `noral` yazınca açılır (arama kutulu mini arayüz).
fn menu() {
    use std::io::{BufRead, IsTerminal};
    if !std::io::stdin().is_terminal() {
        yardim();
        return;
    }
    banner();
    let p = pal();
    panel(&p, 58, "noral", &[
        "[1] Araştır    70+ canlı kaynakta tara".to_string(),
        "[2] Ajan       NIM ile derin soru-cevap".to_string(),
        "[3] Ağ testi   model + çekirdek kontrolü".to_string(),
        "[q] Çık".to_string(),
    ]);
    loop {
        print!("{cy}noral{rst} ❯ ", cy = p.cy, rst = p.rst);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        match line.trim() {
            "1" => {
                print!("{cy}sorgu{rst} ❯ ", cy = p.cy, rst = p.rst);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                let mut q = String::new();
                if std::io::stdin().lock().read_line(&mut q).unwrap_or(0) == 0 {
                    return;
                }
                let q = q.trim();
                if !q.is_empty() {
                    arastir(q, true, 1, 10, false);
                }
            }
            "2" => {
                print!("{cy}soru{rst} ❯ ", cy = p.cy, rst = p.rst);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                let mut m = String::new();
                if std::io::stdin().lock().read_line(&mut m).unwrap_or(0) == 0 {
                    return;
                }
                let m = m.trim();
                if !m.is_empty() {
                    if let Err(err) = ajan(m, "arastirma") {
                        eprintln!("{}", err);
                    }
                }
            }
            "3" => testmodu(),
            "q" | "Q" | "quit" | "exit" => return,
            "" => {}
            diger => {
                // Sayı değilse direkt sorgu say (hızlı yol).
                arastir(diger, true, 1, 10, false);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Menu,
    Version,
    Help,
    TestMode,
    Agent {
        message: String,
        mode: &'static str,
    },
    Search {
        query: String,
        deep: bool,
        apx: u8,
        limit: usize,
        json: bool,
    },
}

fn parse_limit_val(val: &str) -> Result<usize, CliError> {
    let n = val
        .parse::<usize>()
        .map_err(|_| CliError::Usage(format!("geçersiz --limit değeri: {}", val)))?;
    Ok(n.clamp(1, 50))
}

fn parse_args<S: AsRef<str>>(args: &[S]) -> Result<Command, CliError> {
    if args.is_empty() {
        return Ok(Command::Menu);
    }

    let mut deep = true;
    let mut apx = 1u8;
    let mut limit = 10usize;
    let mut json = false;
    let mut is_agent = false;
    let mut osint = false;
    let mut testmode = false;
    let mut only_positional = false;
    let mut positionals: Vec<&str> = Vec::new();

    let mut iter = args.iter().map(|s| s.as_ref());
    while let Some(arg) = iter.next() {
        if only_positional {
            positionals.push(arg);
            continue;
        }
        match arg {
            "--" => only_positional = true,
            "--version" | "-V" => return Ok(Command::Version),
            "--help" | "-h" => return Ok(Command::Help),
            "--testmode" => testmode = true,
            "--agent" => is_agent = true,
            "--osint" => osint = true,
            "--fast" => deep = false,
            "--apx0" => apx = 0,
            "--apx1" => apx = 1,
            "--apx2" => apx = 2,
            "--json" => json = true,
            "--limit" => {
                let val = iter.next().ok_or_else(|| {
                    CliError::Usage("--limit sayısal bir değer gerektirir (1-50).".to_string())
                })?;
                limit = parse_limit_val(val)?;
            }
            s if s.starts_with("--limit=") => {
                let val = &s["--limit=".len()..];
                limit = parse_limit_val(val)?;
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(CliError::Usage(format!(
                    "bilinmeyen bayrak: {} (kullanım için --help)",
                    s
                )));
            }
            pos => positionals.push(pos),
        }
    }

    if testmode {
        return Ok(Command::TestMode);
    }

    let query = positionals.join(" ");
    if is_agent {
        if query.trim().is_empty() {
            return Err(CliError::Usage(
                "kullanım: noral-cli --agent \"soru\" [--osint]".to_string(),
            ));
        }
        let mode = if osint { "osint" } else { "arastirma" };
        return Ok(Command::Agent { message: query, mode });
    }

    if query.trim().is_empty() {
        return Err(CliError::Usage(
            "sorgu gerekli (kullanım için --help)".to_string(),
        ));
    }

    Ok(Command::Search {
        query,
        deep,
        apx,
        limit,
        json,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match parse_args(&args) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("{}", err);
            std::process::exit(err.exit_code());
        }
    };
    match cmd {
        Command::Version => println!("noral-cli v{SURUM}"),
        Command::Menu => menu(),
        Command::Help => yardim(),
        Command::TestMode => testmodu(),
        Command::Agent { message, mode } => {
            if let Err(err) = ajan(&message, mode) {
                eprintln!("{}", err);
                std::process::exit(err.exit_code());
            }
        }
        Command::Search {
            query,
            deep,
            apx,
            limit,
            json,
        } => {
            arastir(&query, deep, apx, limit, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty_returns_menu() {
        let empty: [&str; 0] = [];
        assert_eq!(parse_args(&empty), Ok(Command::Menu));
    }

    #[test]
    fn parse_version_help_and_testmode() {
        assert_eq!(parse_args(&["--version"]), Ok(Command::Version));
        assert_eq!(parse_args(&["-V"]), Ok(Command::Version));
        assert_eq!(parse_args(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_args(&["-h"]), Ok(Command::Help));
        assert_eq!(parse_args(&["--testmode"]), Ok(Command::TestMode));
    }

    #[test]
    fn parse_limit_before_query_does_not_swallow_query() {
        let cmd = parse_args(&["--limit", "5", "rust", "async"]).unwrap();
        assert_eq!(
            cmd,
            Command::Search {
                query: "rust async".to_string(),
                deep: true,
                apx: 1,
                limit: 5,
                json: false,
            }
        );
    }

    #[test]
    fn parse_flags_in_any_order_and_multiword_query() {
        let cmd = parse_args(&["--fast", "neural", "--apx2", "search", "--json", "--limit=7"]).unwrap();
        assert_eq!(
            cmd,
            Command::Search {
                query: "neural search".to_string(),
                deep: false,
                apx: 2,
                limit: 7,
                json: true,
            }
        );

        let cmd_apx0 = parse_args(&["query", "--apx0"]).unwrap();
        assert_eq!(
            cmd_apx0,
            Command::Search {
                query: "query".to_string(),
                deep: true,
                apx: 0,
                limit: 10,
                json: false,
            }
        );

        let cmd_apx1 = parse_args(&["--apx0", "--apx1", "query"]).unwrap();
        assert_eq!(
            cmd_apx1,
            Command::Search {
                query: "query".to_string(),
                deep: true,
                apx: 1,
                limit: 10,
                json: false,
            }
        );
    }

    #[test]
    fn parse_double_dash_treats_following_tokens_as_positional() {
        let cmd = parse_args(&["--limit", "3", "--", "--limit", "5", "--help"]).unwrap();
        assert_eq!(
            cmd,
            Command::Search {
                query: "--limit 5 --help".to_string(),
                deep: true,
                apx: 1,
                limit: 3,
                json: false,
            }
        );
    }

    #[test]
    fn parse_limit_bounds_and_invalid_values() {
        assert_eq!(
            parse_args(&["--limit", "0", "q"]).unwrap(),
            Command::Search {
                query: "q".to_string(),
                deep: true,
                apx: 1,
                limit: 1,
                json: false,
            }
        );
        assert_eq!(
            parse_args(&["--limit", "999", "q"]).unwrap(),
            Command::Search {
                query: "q".to_string(),
                deep: true,
                apx: 1,
                limit: 50,
                json: false,
            }
        );

        for bad in [
            &["--limit"][..],
            &["--limit", "abc", "q"][..],
            &["--limit", "-5", "q"][..],
            &["--limit=", "q"][..],
        ] {
            let err = parse_args(bad).unwrap_err();
            assert!(matches!(err, CliError::Usage(_)));
            assert_eq!(err.exit_code(), 2);
        }
    }

    #[test]
    fn parse_unknown_flags_and_missing_query_fail_with_code_2() {
        for bad in [
            &["--unknown", "q"][..],
            &["-x", "q"][..],
            &["--fast"][..],
            &["--json"][..],
            &["--"][..],
        ] {
            let err = parse_args(bad).unwrap_err();
            assert!(matches!(err, CliError::Usage(_)));
            assert_eq!(err.exit_code(), 2);
        }
    }

    #[test]
    fn parse_agent_and_osint() {
        assert_eq!(
            parse_args(&["--agent", "deep", "question"]).unwrap(),
            Command::Agent {
                message: "deep question".to_string(),
                mode: "arastirma",
            }
        );
        assert_eq!(
            parse_args(&["--osint", "--agent", "target", "info"]).unwrap(),
            Command::Agent {
                message: "target info".to_string(),
                mode: "osint",
            }
        );
        let err = parse_args(&["--agent", "--osint"]).unwrap_err();
        assert!(matches!(err, CliError::Usage(_)));
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn cli_error_exit_codes_and_display() {
        let u = CliError::Usage("bad flag".into());
        let k = CliError::MissingKey("no key".into());
        let m = CliError::ModelError("timeout".into());
        assert_eq!(u.exit_code(), 2);
        assert_eq!(k.exit_code(), 2);
        assert_eq!(m.exit_code(), 1);
        assert_eq!(u.to_string(), "bad flag");
        assert_eq!(k.to_string(), "no key");
        assert_eq!(m.to_string(), "timeout");
    }

    #[test]
    fn disabled_spinner_is_noop_and_respects_tty_and_term() {
        assert!(!spinner_acik_mi(false, Some("xterm-256color")));
        assert!(!spinner_acik_mi(false, None));
        assert!(!spinner_acik_mi(true, Some("dumb")));
        assert!(spinner_acik_mi(true, Some("xterm-256color")));
        assert!(spinner_acik_mi(true, None));

        let s1 = Spinner::disabled();
        assert!(!s1.is_active());
        s1.stop();

        let s2 = spin_if(false, "test");
        assert!(!s2.is_active());
        s2.stop();
    }
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[test]
    fn accepts_valid_http_and_https_urls() {
        assert_eq!(validate_open_url("http://example.com"), Ok("http://example.com"));
        assert_eq!(
            validate_open_url("  https://example.com/path?a=1&b=2#frag  "),
            Ok("https://example.com/path?a=1&b=2#frag")
        );
        assert_eq!(validate_open_url("HTTP://EXAMPLE.COM:8080/x"), Ok("HTTP://EXAMPLE.COM:8080/x"));
        assert_eq!(validate_open_url("https://[::1]:8443/"), Ok("https://[::1]:8443/"));
    }

    #[test]
    fn rejects_dangerous_schemes_and_missing_hosts() {
        for bad in [
            "",
            "   ",
            "about:blank",
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "file:///etc/passwd",
            "FILE:///C:/Windows/win.ini",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "http://",
            "https://",
            "http:///path",
            "https://?query=1",
            "http://:80/path",
            "http://user@/path",
            "http://[]/path",
        ] {
            assert!(validate_open_url(bad).is_err(), "expected rejection for {bad:?}");
            assert!(open_url(bad).is_err(), "expected open_url rejection for {bad:?}");
        }
    }

    #[test]
    fn rejects_control_chars_whitespace_and_unicode_line_separators() {
        for bad in [
            "https://example.com/\nalert(1)",
            "https://example.com/\r\ncalc.exe",
            "https://example.com/\tfoo",
            "https://example.com/\0foo",
            "https://example.com/\x1fbad",
            "https://example.com/\x7fbad",
            "https://example.com/with space",
            "https://example.com/\u{2028}break",
            "https://example.com/\u{2029}break",
            "https://example.com\n",
            "\nhttps://example.com",
        ] {
            assert!(validate_open_url(bad).is_err(), "expected rejection for {bad:?}");
        }
    }

    #[test]
    fn windows_launcher_avoids_cmd_shell_for_metacharacter_payloads() {
        // Space-separated Windows cmd injection payload is rejected outright.
        assert!(validate_open_url("https://example.com/ & calc.exe").is_err());
        assert!(validate_open_url("https://example.com/ | calc.exe").is_err());

        // Even when a valid URL contains '&' (normal query separator) or '^',
        // Windows invokes rundll32 directly rather than cmd /C start.
        let payload = "https://example.com/?a=1&calc.exe";
        let valid = validate_open_url(payload).expect("valid query URL");
        let (prog, args) = open_url_command_for_os(valid, "windows");
        assert_eq!(prog, "rundll32");
        assert_ne!(prog, "cmd");
        assert_eq!(args, vec!["url.dll,FileProtocolHandler", payload]);

        // macOS passes '--' before the URL to prevent option injection.
        let (mac_prog, mac_args) = open_url_command_for_os(valid, "macos");
        assert_eq!(mac_prog, "open");
        assert_eq!(mac_args, vec!["--", payload]);

        // Linux passes the validated URL directly to xdg-open.
        let (lin_prog, lin_args) = open_url_command_for_os(valid, "linux");
        assert_eq!(lin_prog, "xdg-open");
        assert_eq!(lin_args, vec![payload]);
    }

    fn plain_pal() -> Pal {
        Pal { b: "", cy: "", mg: "", yl: "", dm: "", gn: "", rd: "", rst: "" }
    }

    fn color_pal() -> Pal {
        Pal { b: C_B, cy: C_CY, mg: C_MG, yl: C_YL, dm: C_DM, gn: C_GN, rd: C_RD, rst: C_RST }
    }

    #[test]
    fn sanitize_strips_csi_osc_and_controls() {
        // 7-bit CSI
        assert_eq!(sanitize_term("Safe\x1b[31mINJECTED\x1b[0m!", false), "SafeINJECTED!");
        assert_eq!(sanitize_term("\x1b[?25lhidden\x1b[?25h", false), "hidden");

        // 8-bit CSI (\u{009B})
        assert_eq!(sanitize_term("ab\u{009b}31mcd", false), "abcd");

        // OSC terminated with BEL and ST
        assert_eq!(sanitize_term("pre\x1b]0;CANARY_TITLE\x07post", false), "prepost");
        assert_eq!(sanitize_term("pre\x1b]52;c;SGVsbG8=\x1b\\post", false), "prepost");
        assert_eq!(sanitize_term("pre\u{009d}0;CANARY\u{009c}post", false), "prepost");

        // 2-byte and intermediate ESC sequences
        assert_eq!(sanitize_term("\x1bcReset\x1b(BText\x1b7!", false), "ResetText!");

        // Raw control characters (\r, \x07, \x00, \x7f)
        assert_eq!(sanitize_term("foo\rbar\x07baz\x00qux\x7f", false), "foobarbazqux");

        // Newlines: stripped when allow_newlines=false, preserved when true
        assert_eq!(sanitize_term("satir1\r\nsatir2\nsatir3", false), "satir1satir2satir3");
        assert_eq!(sanitize_term("satir1\r\nsatir2\nsatir3", true), "satir1\nsatir2\nsatir3");

        // Unicode bidi override characters (URL spoofing)
        assert_eq!(sanitize_term("https://example.com/\u{202e}fdp.exe", false), "https://example.com/fdp.exe");
    }

    #[test]
    fn sanitize_preserves_turkish_and_punctuation() {
        let tr = "ğüşıöçĞÜŞİÖÇ — NöralWeb: (test), [1/2], https://ornek.com/?a=1&b=2!";
        assert_eq!(sanitize_term(tr, false), tr);
        assert_eq!(sanitize_term(tr, true), tr);
    }

    #[test]
    fn sanitize_handles_unterminated_sequences_bounded() {
        // Unterminated OSC stops at newline so subsequent lines survive
        let s = "ilk\x1b]0;unterminated\nikinci";
        assert_eq!(sanitize_term(s, true), "ilk\nikinci");

        // Unterminated OSC at EOF does not panic and strips payload
        assert_eq!(sanitize_term("ok\x1b]0;CANARY", false), "ok");

        // Unterminated CSI at EOF does not panic
        assert_eq!(sanitize_term("ok\x1b[31;1", false), "ok");

        // Lone ESC at EOF does not panic
        assert_eq!(sanitize_term("ok\x1b", false), "ok");

        // Excessively long unterminated OSC stops after bound instead of consuming entire input
        let long_osc = format!("start\x1b]0;{}TAIL", "a".repeat(600));
        let cleaned = sanitize_term(&long_osc, false);
        assert!(cleaned.starts_with("start"));
        assert!(cleaned.ends_with("TAIL"));
        assert!(!cleaned.contains('\x1b'));
    }

    #[test]
    fn kart_regression_strips_untrusted_escapes_no_color() {
        let cand = research::Candidate {
            title: "Safe\x1b[31mINJECTED_ESC\x1b[0m".to_string(),
            url: "https://example.com/?ref=\x1b]0;CANARY_URL\x07".to_string(),
            snippet: "Snippet text\x1b]0;CANARY_TITLE\x07".to_string(),
            source: "mock-src".to_string(),
            depth: 0,
            page: String::new(),
        };
        let net = neural::net();
        let ranked = research::rank(&research::NeuralRank, &net, "Safe", vec![cand]);
        assert_eq!(ranked.len(), 1);

        let mut buf = Vec::new();
        kart_to(&mut buf, &plain_pal(), 1, &ranked[0], 80);
        let out = String::from_utf8(buf).expect("valid utf-8");

        assert!(out.contains("Safe"), "stdout should contain Safe: {out}");
        assert!(out.contains("mock-src"), "stdout should contain mock-src: {out}");
        assert!(!out.contains("CANARY_URL"), "OSC URL payload leaked: {out}");
        assert!(!out.contains("CANARY_TITLE"), "OSC title payload leaked: {out}");
        assert!(!out.contains("[31m"), "CSI parameter leaked: {out}");
        assert!(!out.as_bytes().contains(&b'\x1b'), "ESC byte found in output: {out:?}");
        assert!(!out.as_bytes().contains(&b'\x07'), "BEL byte found in output: {out:?}");
    }

    #[test]
    fn kart_preserves_own_palette_colors() {
        let cand = research::Candidate {
            title: "Türkçe Başlık \x1b]0;EVIL\x07".to_string(),
            url: "https://ornek.com".to_string(),
            snippet: "ğüşıöçĞÜŞİÖÇ".to_string(),
            source: "wiki".to_string(),
            depth: 0,
            page: String::new(),
        };
        let net = neural::net();
        let ranked = research::rank(&research::NeuralRank, &net, "Türkçe", vec![cand]);

        let mut buf = Vec::new();
        kart_to(&mut buf, &color_pal(), 1, &ranked[0], 80);
        let out = String::from_utf8(buf).expect("valid utf-8");

        assert!(out.contains(C_CY), "own palette cyan should be preserved");
        assert!(out.contains(C_RST), "own palette reset should be preserved");
        assert!(out.contains("ğüşıöçĞÜŞİÖÇ"), "Turkish UTF-8 should be preserved");
        assert!(!out.contains("EVIL"), "untrusted OSC payload must be stripped");
        assert!(!out.as_bytes().contains(&b'\x07'), "BEL byte must be stripped");
    }

    #[test]
    fn open_url_rejects_non_http_and_control_chars() {
        for bad in [
            "file:///etc/hosts",
            "custom-scheme://marker",
            "javascript:alert(1)",
            "https://example.com/\r\nfoo",
            "https://example.com/\n",
            "https://example.com/\0",
            "http://",
            "https:///no-host",
            "",
        ] {
            assert!(open_url(bad).is_err(), "expected rejection for {:?}", bad);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn open_url_and_pipeline_mock_xdg_open() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = std::env::temp_dir().join(format!("noral_cli_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let log_path = tmp.join("xdg_open.log");
        let mock_bin = tmp.join("xdg-open");
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"{}\"\n", log_path.display());
        std::fs::write(&mock_bin, script).unwrap();
        let mut perms = std::fs::metadata(&mock_bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_bin, perms).unwrap();

        let old_path = std::env::var_os("PATH");
        let new_path = match &old_path {
            Some(p) => format!("{}:{}", tmp.display(), p.to_string_lossy()),
            None => tmp.display().to_string(),
        };
        std::env::set_var("PATH", &new_path);

        // 1) Direct rejection must never invoke xdg-open.
        assert!(open_url("file:///etc/hosts").is_err());
        assert!(open_url("custom-scheme://marker").is_err());
        assert!(open_url("javascript:alert(1)").is_err());
        assert!(open_url("https://example.com/?a=1\r\n&b=2").is_err());

        // 2) End-to-end offline pipeline: candidates -> filter_and_dedup -> rank -> open_url.
        let mut cands = vec![
            research::Candidate {
                title: "File".into(),
                url: "file:///etc/hosts".into(),
                snippet: "c".into(),
                source: "searxng".into(),
                depth: 0,
                page: String::new(),
            },
            research::Candidate {
                title: "Custom".into(),
                url: "custom-scheme://marker".into(),
                snippet: "c".into(),
                source: "searxng".into(),
                depth: 0,
                page: String::new(),
            },
            research::Candidate {
                title: "Safe Query".into(),
                url: "https://example.com/?a=1&echo+NORAL_CANARY".into(),
                snippet: "safe query example".into(),
                source: "searxng".into(),
                depth: 0,
                page: String::new(),
            },
            research::Candidate {
                title: "Uppercase Scheme".into(),
                url: "HTTPS://EXAMPLE.COM/?a=1&b=2&c=%20".into(),
                snippet: "uppercase scheme example".into(),
                source: "wiby".into(),
                depth: 0,
                page: String::new(),
            },
        ];
        fetch::filter_and_dedup_candidates(&mut cands);
        assert_eq!(cands.len(), 2);

        let net = neural::net();
        let ranked = research::rank(&research::NeuralRank, &net, "example", cands);
        assert_eq!(ranked.len(), 2);
        for r in &ranked {
            assert!(open_url(&r.url).is_ok(), "expected ok for {}", r.url);
        }

        // Wait briefly for the spawned mock xdg-open processes to flush logs.
        let mut log_content = String::new();
        for _ in 0..50 {
            log_content = std::fs::read_to_string(&log_path).unwrap_or_default();
            if log_content.lines().count() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        if let Some(p) = old_path {
            std::env::set_var("PATH", p);
        } else {
            std::env::remove_var("PATH");
        }
        let _ = std::fs::remove_dir_all(&tmp);

        assert!(!log_content.contains("file:///etc/hosts"));
        assert!(!log_content.contains("custom-scheme://marker"));
        assert!(!log_content.contains("javascript:alert(1)"));
        assert!(
            log_content.lines().any(|l| l == "https://example.com/?a=1&echo+NORAL_CANARY"),
            "missing canary query URL in log: {:?}",
            log_content
        );
        assert!(
            log_content.lines().any(|l| l == "https://example.com/?a=1&b=2&c=%20"),
            "missing normalized uppercase URL in log: {:?}",
            log_content
        );
    }
}

#[cfg(test)]
mod cli_agent_batch_tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn mk_tc(id: &str, name: &str, args: serde_json::Value) -> nim::ToolCall {
        nim::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            args,
        }
    }

    #[test]
    fn cli_ordered_commit_duplicates_and_evidence_cap() {
        let tool_calls = vec![
            mk_tc("c-1", "web_search", serde_json::json!({"query": "  Noral  Web "})),
            mk_tc("c-2", "open_tab", serde_json::json!({"url": "https://example.com"})),
            mk_tc("c-3", "web_search", serde_json::json!({"query": "noral web"})), // intra-turn dup
            mk_tc("c-4", "fetch_page", serde_json::json!({"url": "https://example.com/1"})),
        ];

        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();
        let net_calls = AtomicUsize::new(0);

        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |job| {
            net_calls.fetch_add(1, Ordering::SeqCst);
            match job {
                CliNetJob::WebSearch { query } => {
                    std::thread::sleep(Duration::from_millis(60));
                    ToolOutcome {
                        out: serde_json::json!({"q": query}).to_string(),
                        evidence: (0..7).map(|i| format!("- WS-{i}")).collect(),
                    }
                }
                CliNetJob::FetchPage { url } => ToolOutcome {
                    out: serde_json::json!({"url": url}).to_string(),
                    evidence: (0..6).map(|i| format!("- FP-{i}")).collect(),
                },
            }
        });

        assert_eq!(net_calls.load(Ordering::SeqCst), 2);
        assert_eq!(messages.len(), 4);
        let ids: Vec<&str> = messages.iter().map(|m| m.tool_call_id.as_deref().unwrap()).collect();
        assert_eq!(ids, vec!["c-1", "c-2", "c-3", "c-4"]);
        assert!(messages[1].content.contains("CLI'de sekme/harvest yok"));
        assert_eq!(
            messages[2].content,
            serde_json::json!({"error": "bu sorguyu zaten aradın."}).to_string()
        );
        assert_eq!(evidence.len(), 10);
        assert_eq!(evidence[6], "- WS-6");
        assert_eq!(evidence[7], "- FP-0");
        assert_eq!(evidence[9], "- FP-2");

        // Cross-turn duplicate must not invoke network runner.
        let turn2 = vec![mk_tc("c-5", "web_search", serde_json::json!({"query": "NORAL web"}))];
        execute_cli_turn(&turn2, &mut seen_q, &mut evidence, &mut messages, |_| {
            panic!("duplicate query must not invoke network runner")
        });
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[4].tool_call_id.as_deref(), Some("c-5"));
        assert!(messages[4].content.contains("bu sorguyu zaten aradın."));
    }

    #[test]
    fn cli_single_network_call_runs_on_calling_thread() {
        let caller = std::thread::current().id();
        let tool_calls = vec![mk_tc("c-1", "fetch_page", serde_json::json!({"url": "https://example.com"}))];
        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();

        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |_| {
            assert_eq!(std::thread::current().id(), caller);
            ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
        });
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn cli_bounded_worker_cap_and_speedup() {
        let tool_calls: Vec<nim::ToolCall> = (0..6)
            .map(|i| mk_tc(&format!("c-{i}"), "web_search", serde_json::json!({"query": format!("cli q {i}")})))
            .collect();
        let in_flight = AtomicUsize::new(0);
        let max_in_flight = AtomicUsize::new(0);
        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();
        let latency = Duration::from_millis(250);

        let t0 = Instant::now();
        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |_| {
            let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            max_in_flight.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(latency);
            in_flight.fetch_sub(1, Ordering::SeqCst);
            ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
        });
        let elapsed = t0.elapsed();
        let serial = latency * 6;
        let speedup = serial.as_secs_f64() / elapsed.as_secs_f64();
        let peak = max_in_flight.load(Ordering::SeqCst);

        eprintln!("cli 6x250ms (cap=3): serial={:?} parallel={:?} speedup={:.2}x peak={}", serial, elapsed, speedup, peak);
        assert!(peak >= 2 && peak <= MAX_TOOL_WORKERS, "unexpected peak workers: {peak}");
        assert!(speedup >= 2.5, "expected >=2.5x speedup on 6-call batch, got {speedup:.2}x");
        assert_eq!(messages.len(), 6);
    }
}
