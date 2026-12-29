//! Miudezas usadas por todo mundo: relógio, erros, pastas e perguntas no terminal.
use std::fmt;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Erro {
    /// A captura ou o clique falhou: vale tentar de novo.
    Tela(String),
    /// Mouse num canto da tela: para tudo.
    FailSafe,
    /// O painel foi fechado.
    Parado,
    /// Sem conserto.
    Fatal(String),
}

pub type Res<T> = Result<T, Erro>;

impl fmt::Display for Erro {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Erro::Tela(s) | Erro::Fatal(s) => f.write_str(s),
            Erro::FailSafe => f.write_str("mouse no canto da tela"),
            Erro::Parado => f.write_str("parado"),
        }
    }
}

/// Segundos desde que o programa abriu.
pub fn agora() -> f64 {
    static INICIO: OnceLock<Instant> = OnceLock::new();
    INICIO.get_or_init(Instant::now).elapsed().as_secs_f64()
}

pub fn dormir(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
}

/// Nome único pra arquivo.
pub fn carimbo() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// Pasta onde ficam aprendido.json, painel.json, perfis/ e popups/.
/// É a do projeto (rodando pelo cargo) ou a do executável; UNO_DIR manda nas duas.
pub fn pasta() -> PathBuf {
    static P: OnceLock<PathBuf> = OnceLock::new();
    P.get_or_init(|| {
        if let Some(d) = std::env::var_os("UNO_DIR") {
            return d.into();
        }
        let exe = std::env::current_exe().unwrap_or_default();
        exe.ancestors()
            .skip(1)
            .take(5)
            .find(|d| d.join("aprendido.json").exists() || d.join("Cargo.toml").exists())
            .or(exe.parent())
            .map(PathBuf::from)
            .unwrap_or_default()
    })
    .clone()
}

/// Pergunta no terminal. None = a entrada acabou (terminal fechado).
pub fn perguntar_opt(msg: &str) -> Option<String> {
    print!("{msg}");
    let _ = std::io::stdout().flush();
    let mut b = Vec::new();
    match std::io::stdin().lock().read_until(b'\n', &mut b) {
        Ok(n) if n > 0 => Some(String::from_utf8_lossy(&b).trim().to_string()),
        _ => None,
    }
}

pub fn perguntar(msg: &str) -> String {
    perguntar_opt(msg).unwrap_or_default()
}

pub fn pct(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

pub fn mediana(v: impl IntoIterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = v.into_iter().collect();
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    (v[(n - 1) / 2] + v[n / 2]) / 2.0
}

/// 12345 -> "12.345"
pub fn milhar(n: u64) -> String {
    let t = n.to_string();
    let mut r = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            r.push('.');
        }
        r.push(c);
    }
    r
}

/// Hora local, pro registro do painel.
pub fn relogio() -> String {
    #[cfg(windows)]
    // SAFETY: preenche e devolve uma estrutura local
    let (h, m, s) = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        (t.wHour as i32, t.wMinute as i32, t.wSecond as i32)
    };
    #[cfg(target_os = "linux")]
    // SAFETY: idem
    let (h, m, s) = unsafe {
        let agora = libc::time(std::ptr::null_mut());
        let mut t = std::mem::zeroed();
        libc::localtime_r(&agora, &mut t);
        (t.tm_hour, t.tm_min, t.tm_sec)
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let (h, m, s) = {
        let t = (carimbo() / 1_000_000_000) as u64;
        (t / 3600 % 24, t / 60 % 60, t % 60)
    };
    format!("{h:02}:{m:02}:{s:02}")
}
