//! Celular ou emulador pelo adb.
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::Tela;
use crate::imagem::{decodificar, Img};
use crate::util::{Erro, Res};

pub struct TelaADB;

/// Roda o adb e desiste se ele travar.
fn adb(args: &[&str], limite: u64) -> Res<Output> {
    let mut f = Command::new("adb")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Erro::Fatal("Não achei o adb. Instala o 'platform-tools' do Android e põe no PATH.".into()))?;
    let (mut o, mut e) = (f.stdout.take().unwrap(), f.stderr.take().unwrap());
    let ler_o = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = o.read_to_end(&mut b);
        b
    });
    let ler_e = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = e.read_to_end(&mut b);
        b
    });
    let inicio = Instant::now();
    let status = loop {
        match f.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if inicio.elapsed() > Duration::from_secs(limite) => {
                let _ = f.kill();
                let _ = f.wait();
                return Err(Erro::Tela("o adb demorou demais pra responder".into()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(3)),
            Err(e) => return Err(Erro::Tela(format!("adb: {e}"))),
        }
    };
    Ok(Output { status, stdout: ler_o.join().unwrap_or_default(), stderr: ler_e.join().unwrap_or_default() })
}

impl TelaADB {
    pub fn nova() -> Res<Self> {
        let r = adb(&["get-state"], 15)?;
        let (o, e) = (String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
        if o.trim() != "device" {
            let t = if e.trim().is_empty() { o.trim() } else { e.trim() };
            return Err(Erro::Fatal(format!("O adb não vê o celular/emulador: {t}")));
        }
        Ok(TelaADB)
    }
}

impl Tela for TelaADB {
    fn captura(&mut self) -> Res<Img> {
        let r = adb(&["exec-out", "screencap", "-p"], 20)?;
        decodificar(&r.stdout)
            .ok_or_else(|| Erro::Tela("o adb não devolveu imagem (celular bloqueado ou desconectado?)".into()))
    }

    fn clicar(&mut self, x: i32, y: i32) -> Res<()> {
        adb(&["shell", "input", "tap", &x.to_string(), &y.to_string()], 15).map(|_| ())
    }

    fn descansar(&mut self, _: i32, _: i32) -> Res<()> {
        Ok(())
    }
}
