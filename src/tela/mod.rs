//! Olhos e mãos: captura a tela e clica. PC (Windows, X11 ou Wayland) ou Android (ADB).
use crate::imagem::Img;
use crate::leitor::Ponto;
use crate::util::{dormir, Erro, Res};

mod adb;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub(crate) use wayland::{monitor_principal, Memoria, Rato};
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

pub trait Tela {
    fn captura(&mut self) -> Res<Img>;
    fn clicar(&mut self, x: i32, y: i32) -> Res<()>;
    /// Tira o mouse de cima das cartas (senão o hover levanta elas).
    fn descansar(&mut self, x: i32, y: i32) -> Res<()>;
    /// Canto do monitor capturado, em coordenadas da área de trabalho.
    fn origem(&self) -> Ponto {
        (0, 0)
    }
    /// Onde está o mouse, se der pra saber.
    fn posicao(&mut self) -> Option<Ponto> {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modo {
    Pc,
    Adb,
}

impl Modo {
    pub fn chave(self) -> &'static str {
        match self {
            Modo::Pc => "pc",
            Modo::Adb => "adb",
        }
    }
}

/// O que cada sistema precisa saber fazer. Coordenadas relativas ao monitor capturado.
trait Sistema {
    fn captura(&mut self) -> Res<Img>;
    fn ir(&mut self, x: i32, y: i32) -> Res<()>;
    fn botao(&mut self, apertado: bool) -> Res<()>;
    fn posicao(&mut self) -> Option<Ponto>;
    fn origem(&self) -> Ponto;
    fn tamanho(&self) -> (i32, i32);
}

struct TelaPC<S> {
    s: S,
    ultimo: Ponto,
    #[cfg(target_os = "linux")]
    limpador: crate::moldura::Limpador,
}

impl<S: Sistema> TelaPC<S> {
    fn nova(s: S) -> Self {
        let (w, h) = s.tamanho();
        TelaPC {
            s,
            ultimo: (w / 2, h / 2),
            #[cfg(target_os = "linux")]
            limpador: Default::default(),
        }
    }

    /// Mouse num canto da tela = para tudo.
    fn conferir(&mut self) -> Res<()> {
        let (w, h) = self.s.tamanho();
        match self.s.posicao() {
            Some((x, y)) if (x <= 0 || x >= w - 1) && (y <= 0 || y >= h - 1) => Err(Erro::FailSafe),
            _ => Ok(()),
        }
    }

    fn mover(&mut self, x: i32, y: i32, duracao: f64) -> Res<()> {
        self.conferir()?;
        let a = self.s.posicao().unwrap_or(self.ultimo);
        let passos = (duracao / 0.012) as i32;
        for i in 1..=passos {
            let f = i as f64 / passos as f64;
            let em = |a: i32, b: i32| (a as f64 + (b - a) as f64 * f).round() as i32;
            self.s.ir(em(a.0, x), em(a.1, y))?;
            dormir(0.012);
        }
        self.ultimo = (x, y);
        Ok(())
    }
}

impl<S: Sistema> Tela for TelaPC<S> {
    #[cfg(not(target_os = "linux"))]
    fn captura(&mut self) -> Res<Img> {
        self.s.captura()
    }

    #[cfg(target_os = "linux")]
    fn captura(&mut self) -> Res<Img> {
        let antes = crate::moldura::Limpador::antes();
        let mut im = self.s.captura()?;
        self.limpador.depois(antes, &mut im, self.s.origem());
        Ok(im)
    }

    fn clicar(&mut self, x: i32, y: i32) -> Res<()> {
        self.mover(x, y, 0.15)?;
        dormir(0.08);
        self.conferir()?;
        self.s.botao(true)?;
        dormir(0.06);
        self.s.botao(false)
    }

    fn descansar(&mut self, x: i32, y: i32) -> Res<()> {
        self.mover(x, y, 0.1)
    }

    fn origem(&self) -> Ponto {
        self.s.origem()
    }

    fn posicao(&mut self) -> Option<Ponto> {
        self.s.posicao()
    }
}

/// Evita clique torto com a escala do Windows em 125% ou 150%. Chamar antes de abrir qualquer janela.
pub fn preparar() {
    #[cfg(windows)]
    windows::preparar();
}

/// UNO_TELA=x11 força o X11 numa sessão Wayland.
#[cfg(target_os = "linux")]
pub(crate) fn no_wayland() -> bool {
    !std::env::var("UNO_TELA").is_ok_and(|v| v == "x11") && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

pub fn abrir(modo: Modo) -> Res<Box<dyn Tela>> {
    if modo == Modo::Adb {
        return Ok(Box::new(adb::TelaADB::nova()?));
    }
    preparar();
    #[cfg(windows)]
    return Ok(Box::new(TelaPC::nova(windows::Win::novo()?)));
    #[cfg(target_os = "linux")]
    {
        if no_wayland() {
            Ok(Box::new(TelaPC::nova(wayland::Wayland::novo()?)))
        } else {
            Ok(Box::new(TelaPC::nova(x11::X11::novo()?)))
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    Err(Erro::Fatal("neste sistema só funciona o modo ADB".into()))
}

/// Pixels de 4 bytes (com `pulo` bytes por linha) -> imagem. `rgb`: vermelho primeiro.
fn de_4_bytes(b: &[u8], w: usize, h: usize, pulo: usize, rgb: bool) -> Img {
    let d = b
        .chunks(pulo)
        .take(h)
        .flat_map(|l| l[..w * 4].chunks_exact(4))
        .map(|p| if rgb { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] })
        .collect();
    Img { w, h, d }
}

/// Retângulo da barra de tarefas (o ícone do Windows parece um coringa). Em tela cheia não esconde nada.
pub fn barra_do_windows() -> Option<[i32; 4]> {
    #[cfg(windows)]
    return windows::barra();
    #[cfg(not(windows))]
    None
}
