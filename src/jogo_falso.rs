//! Um UNO de mentira desenhado em imagem, que recebe os cliques do bot. O bot só vê pixels,
//! igual no jogo de verdade.
use std::cell::RefCell;
use std::rc::Rc;

use fastrand::Rng;
use serde_json::json;

use crate::cerebro::turno_heuristico;
use crate::imagem::*;
use crate::motor::*;
use crate::tela::Tela;
use crate::util::{agora, Res};
use crate::visao::Perfil;

const BGR: [[u8; 3]; 4] = [[40, 40, 220], [20, 200, 250], [70, 170, 60], [200, 110, 20]];
const BRANCO: [u8; 3] = [255; 3];
const W: usize = 1280;
const H: usize = 720;

/// Texto centrado, com o algarismo da altura pedida.
fn escrever(im: &mut Img, s: &str, cx: i32, cy: i32, alt: f32) {
    let tam = alt / medir_texto(s, 100.0).1 * 100.0;
    let w = medir_texto(s, tam).0;
    im.texto(s, cx - (w / 2.0) as i32, cy + (alt / 2.0) as i32, tam, alt / 16.0, BRANCO);
}

fn glifo(im: &mut Img, s: u8, cx: i32, cy: i32, e: f32) {
    let (g, r) = (((3.0 * e) as i32).max(2), (9.0 * e) as i32);
    match s {
        PULA => {
            im.anel(cx, cy, r, g, BRANCO);
            im.risco((cx - r + 3, cy + r - 3), (cx + r - 3, cy - r + 3), g, BRANCO);
        }
        INVERTE => {
            im.seta((cx - r, cy + r / 2), (cx + r, cy - r), g, BRANCO);
            im.seta((cx + r, cy + r / 3), (cx - r, cy + r + 4), g, BRANCO);
        }
        S_CORINGA => {
            for (k, cor) in BGR.iter().enumerate() {
                im.setor(cx, cy, r, 90.0 * k as f32, 90.0 * (k + 1) as f32, *cor);
            }
            im.anel(cx, cy, r, (g / 2).max(1), BRANCO);
        }
        _ => {
            escrever(im, SIMBOLOS[s as usize], cx, cy, 17.0 * e);
            if s == 6 || s == 9 {
                let y = cy + (13.0 * e) as i32;
                im.risco((cx - r / 2, y), (cx + r / 2, y), g / 2, BRANCO);
            }
        }
    }
}

fn desenhar_carta(c: Carta) -> Img {
    let mut im = Img::nova(114, 170, BRANCO);
    im.pintar(5, 5, 109, 165, if c >= 52 { [25; 3] } else { BGR[c as usize / 13] });
    glifo(&mut im, simbolo_de(c), 26, 26, 0.95);
    glifo(&mut im, simbolo_de(c), 57, 92, 2.0);
    im
}

fn colar(tela: &mut Img, im: &Img, x: i32, y: i32, ang: f64) {
    if ang == 0.0 {
        for l in 0..im.h {
            let (a, w) = ((y as usize + l) * tela.w + x as usize, im.w.min(tela.w - x as usize));
            tela.d[a..a + w].copy_from_slice(&im.linha(l)[..w]);
        }
        return;
    }
    // quadro com folga pra carta girada caber
    let f = 40;
    let mut m = matriz_rotacao(im.w as f64 / 2.0, im.h as f64 / 2.0, ang);
    m[0][2] += f as f64;
    m[1][2] += f as f64;
    let (w, h) = (im.w + 2 * f, im.h + 2 * f);
    let cobre = transformar(&Cinza::nova(im.w, im.h, [255]), &m, w, h, Some([0]));
    let g = transformar(im, &m, w, h, Some([0; 3]));
    for (i, (c, p)) in cobre.d.iter().zip(&g.d).enumerate() {
        if c[0] > 128 {
            tela.d[(y as usize - f + i / w) * tela.w + x as usize - f + i % w] = *p;
        }
    }
}

pub struct JogoFalso {
    pub p: Partida,
    ang: f64,
    /// coringa esperando a escolha de cor
    pub sel: Option<Carta>,
    comprada: Option<Carta>,
    pub jogadas: u32,
    pub recusas: u32,
    prox: f64,
    rng: Rng,
}

impl JogoFalso {
    pub fn novo(n: usize, semente: u64) -> Self {
        let mut rng = Rng::with_seed(semente);
        let p = Partida::nova(n, &mut rng);
        JogoFalso { p, ang: 0.0, sel: None, comprada: None, jogadas: 0, recusas: 0, prox: agora(), rng }
    }

    fn pos(&self) -> Vec<(i32, i32)> {
        let q = self.p.maos[0].len();
        let passo = 120.min(1000 / q.max(1)) as i32;
        (0..q as i32).map(|i| (140 + i * passo, 520)).collect()
    }

    fn entortar(&mut self) {
        self.ang = self.rng.i32(-25..=25) as f64;
    }

    /// Os adversários jogam sozinhos com o tempo.
    fn bots(&mut self) {
        if self.p.vencedor.is_none() && self.p.vez != 0 && agora() > self.prox {
            let d = self.p.descarte.len();
            turno_heuristico(&mut self.p, &mut self.rng);
            if self.p.descarte.len() != d {
                self.entortar();
            }
            self.prox = agora() + 0.12;
        }
    }

    pub fn desenhar(&mut self) -> Img {
        self.bots();
        let mut t = Img::nova(W, H, [0; 3]);
        for p in &mut t.d {
            let r = self.rng.u32(..);
            *p = [90 + (r % 9) as u8, 60 + (r / 9 % 9) as u8, 40 + (r / 81 % 9) as u8];
        }
        self.p.maos[0].sort_unstable();
        for (c, (x, y)) in self.p.maos[0].iter().zip(self.pos()) {
            colar(&mut t, &desenhar_carta(*c), x, y, 0.0);
        }
        colar(&mut t, &desenhar_carta(*self.p.descarte.last().unwrap()), 583, 250, self.ang);
        t.disco(800, 330, 30, BGR[self.p.cor as usize]);
        t.pintar(420, 250, 535, 421, [20; 3]);
        t.disco(60, 600, 25, if self.p.vez == 0 { [0, 255, 0] } else { [60; 3] });
        for i in 1..self.p.n() {
            contador(&mut t, 200 * i as i32, 40, self.p.maos[i].len());
        }
        if self.sel.is_some() {
            for (k, cor) in BGR.iter().enumerate() {
                let x = 900 + 80 * k as i32;
                t.pintar(x, 200, x + 71, 271, *cor);
            }
        }
        t
    }

    fn soltar(&mut self, c: Carta, cor: u8) {
        self.p.jogar(c, cor, &mut self.rng);
        self.entortar();
        self.comprada = None;
        self.jogadas += 1;
        self.prox = agora() + 0.4;
    }

    pub fn clique(&mut self, x: i32, y: i32) {
        if self.p.vez != 0 || self.p.vencedor.is_some() {
            return;
        }
        if let Some(c) = self.sel {
            for k in 0..4 {
                if (900 + 80 * k..=970 + 80 * k).contains(&x) && (200..=270).contains(&y) {
                    self.sel = None;
                    self.soltar(c, k as u8);
                    return;
                }
            }
            return;
        }
        let pode = jogaveis(&self.p.maos[0], self.p.cor, self.p.valor, false);
        if (420..=534).contains(&x) && (250..=420).contains(&y) && self.comprada.is_none() {
            self.comprada = self.p.comprar(0, 1, &mut self.rng).first().copied();
            let serve = jogaveis(&self.p.maos[0], self.p.cor, self.p.valor, false);
            if !self.comprada.is_some_and(|c| serve.contains(&c)) {
                self.comprada = None;
                self.p.passar();
                self.prox = agora() + 0.4;
            }
            return;
        }
        if (1100..=1200).contains(&x) && (340..=400).contains(&y) && self.comprada.is_some() {
            self.comprada = None;
            self.p.passar();
            return;
        }
        let pos = self.pos();
        let alvo = (0..pos.len()).rev().find(|&i| {
            let (cx, cy) = pos[i];
            (cx..=cx + 114).contains(&x) && (cy..=cy + 170).contains(&y)
        });
        if let Some(c) = alvo.map(|i| self.p.maos[0][i]) {
            if !pode.contains(&c) || self.comprada.is_some_and(|k| k != c) {
                self.recusas += 1;
            } else if c >= 52 && self.p.maos[0].len() > 1 {
                self.sel = Some(c);
            } else {
                self.soltar(c, 0);
            }
        }
    }
}

fn contador(t: &mut Img, x: i32, y: i32, n: usize) {
    t.pintar(x, y, x + 71, y + 51, [0; 3]);
    escrever(t, &n.to_string(), x + 35, y + 25, 24.0);
}

/// O jogo visto pelo bot, com uma ponta pra quem está testando.
#[derive(Clone)]
pub struct Ligado(pub Rc<RefCell<JogoFalso>>);

impl Tela for Ligado {
    fn captura(&mut self) -> Res<Img> {
        Ok(self.0.borrow_mut().desenhar())
    }
    fn clicar(&mut self, x: i32, y: i32) -> Res<()> {
        self.0.borrow_mut().clique(x, y);
        Ok(())
    }
    fn descansar(&mut self, _: i32, _: i32) -> Res<()> {
        Ok(())
    }
}

/// Um perfil calibrado pro jogo falso, na pasta perfis/_teste<k>.
pub fn perfil(n: usize, k: usize) -> Result<Perfil, String> {
    let nome = format!("_teste{k}");
    let _ = std::fs::remove_dir_all(Perfil::novo(&nome).dir);
    let mut p = Perfil::novo(&nome);
    p.d["adversarios"] = json!(n - 1);
    p.d["tempo_pensar"] = json!(0.25);
    p.d["pausa_apos_jogar"] = json!(0.1);
    p.d["pausa_seletor"] = json!(0.05);
    p.d["tela"] = json!([W, H]);
    p.d["regioes"] = json!({"mao": [135, 522, 1120, 50], "mesa": [583, 275, 114, 122], "turno": [35, 575, 50, 50],
                            "cor_ativa": [785, 315, 30, 30]});
    for i in 1..n {
        p.d["regioes"][format!("contador{}", i - 1)] = json!([200 * i, 40, 70, 50]);
    }
    for q in 1..30 {
        let mut t = Img::nova(70, 50, [0; 3]);
        contador(&mut t, 0, 0, q);
        p.add_molde("contador", &q.to_string(), &t)?;
    }
    p.d["pontos"] = json!({"comprar": [477, 335], "passar": [1150, 370], "cor0": [935, 235], "cor1": [1015, 235],
                           "cor2": [1095, 235], "cor3": [1175, 235]});
    for (s, rot) in SIMBOLOS.iter().enumerate() {
        // um molde por símbolo, tudo em vermelho
        let c = desenhar_carta(carta_com(s as u8, 0));
        p.add_molde("mao", rot, &c.faixa(8, 10, 45, 43))?;
        p.add_molde("mesa", rot, &c.faixa(0, 25, 114, 147))?;
    }
    for (rot, cor) in [("meu", [0, 255, 0]), ("outro", [60; 3])] {
        let mut t = Img::nova(50, 50, [90, 60, 40]);
        t.disco(25, 25, 25, cor);
        p.add_molde("turno", rot, &t)?;
    }
    p.salvar()?;
    Ok(p)
}
