//! Transforma uma imagem da tela em: mão, carta da mesa, cor atual, monte, botão UNO e sinal de vez.
use crate::imagem::*;
use crate::motor::*;
use crate::olho::*;
use crate::util::{agora, mediana};

pub type Ponto = (i32, i32);
/// Retângulo x0, y0, x1, y1.
pub type Zona = [f64; 4];

const NUNCA: f64 = -1e9;

/// Mancha lisa de uma cor UNO.
#[derive(Clone, Copy, Debug)]
struct Cor {
    k: u8,
    area: f64,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn mancha_cores(im: &Img, bordas: bool) -> Vec<Cor> {
    let hv = im.hsv();
    // separa mancha azul de fundo azul pelo contorno
    let grad = bordas.then(|| gradiente(im));
    let cor: Vec<Option<u8>> = hv
        .d
        .iter()
        .enumerate()
        .map(|(i, [h, s, v])| {
            let lisa = grad.as_ref().is_none_or(|g| g.d[i][0] < 28);
            if *s > 95 && *v > 110 && lisa { faixa_cor(*h) } else { None }
        })
        .collect();
    let mut r = Vec::new();
    for k in 0..4u8 {
        let m: Vec<bool> = cor.iter().map(|c| *c == Some(k)).collect();
        r.extend(manchas(im.w, im.h, &m, false).into_iter().filter_map(|s| {
            let f = s.w as f64 / s.h as f64;
            let bloco = 0.4 < f && f < 2.5 && s.area as f64 > 0.4 * (s.w * s.h) as f64;
            bloco.then_some(Cor { k, area: s.area as f64, x: s.cx as i32, y: s.cy as i32, w: s.w, h: s.h })
        }));
    }
    r
}

/// 4 manchas, uma de cada cor, do mesmo tamanho e juntas: a janela de escolher cor.
/// g = altura do símbolo pequeno da mão (dá a escala do jogo).
pub fn achar_seletor(im: &Img, g: f64, antes: Option<&Img>) -> Option<[Ponto; 4]> {
    let teto = 0.12 * (im.h * im.w) as f64;
    let mut m: Vec<Cor> =
        mancha_cores(im, false).into_iter().filter(|m| m.area >= 1.5 * g * g && m.area <= teto).collect();
    m.sort_by(|a, b| b.area.total_cmp(&a.area));
    m.truncate(240);
    let antes = antes.filter(|a| a.mesma_forma(im)); // a janela tem que ter aparecido agora
    let novo = |a: &Img, m: &Cor| {
        let d = ((g / 4.0) as i32).max(2);
        let z = |i: &Img| i.faixa(m.x - d, m.y - d, m.x + d, m.y + d);
        dif_media(&z(a), &z(im)) > 18.0
    };
    let por: [Vec<Cor>; 4] = std::array::from_fn(|k| m.iter().copied().filter(|m| m.k as usize == k).collect());
    let mut melhor: Option<(f64, [Ponto; 4])> = None;
    'base: for base in &por[0] {
        let mut q = vec![*base];
        for p in &por[1..] {
            let c = p
                .iter()
                .filter(|m| 0.55 < m.area / base.area && m.area / base.area < 1.8)
                .min_by_key(|m| (m.x - base.x).pow(2) + (m.y - base.y).pow(2));
            match c {
                Some(c) => q.push(*c),
                None => continue 'base,
            }
        }
        // na janela só tem um botão de cada cor; versos de carta em fileira repetem
        // (só vizinhança: site cheio de miniatura colorida do lado não pode atrapalhar)
        let lado = base.area.sqrt();
        let mx = q.iter().map(|m| m.x as f64).sum::<f64>() / 4.0;
        let my = q.iter().map(|m| m.y as f64).sum::<f64>() / 4.0;
        let dist = |m: &Cor| (m.x as f64 - mx).abs().max((m.y as f64 - my).abs());
        let raio = 1.2 * q.iter().map(dist).fold(0.0, f64::max) + lado;
        let repetidas = q
            .iter()
            .filter(|b| {
                let iguais = por[b.k as usize].iter().filter(|m| {
                    let f = m.area / b.area;
                    0.7 < f && f < 1.4 && dist(m) < raio
                });
                iguais.count() > 1
            })
            .count();
        if repetidas >= 2 {
            continue;
        }
        // pelo menos 2 das 4 são novas: um botão pode abrir em cima de carta da mesma cor
        if antes.is_some_and(|a| q.iter().filter(|m| novo(a, m)).count() < 2) {
            continue;
        }
        let vao = |f: fn(&Cor) -> i32| q.iter().map(f).max().unwrap() - q.iter().map(f).min().unwrap();
        let esp = vao(|m| m.x).max(vao(|m| m.y)) as f64;
        if esp < 2.4 * lado && base.area < 5.0 * g * g {
            continue; // é o desenho do coringa, não a janela
        }
        if esp < 9.0 * lado && melhor.is_none_or(|m| base.area > m.0) {
            melhor = Some((base.area, std::array::from_fn(|i| (q[i].x, q[i].y))));
        }
    }
    melhor.map(|m| m.1)
}

/// Fileira de cartas viradas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fileira {
    pub quantas: usize,
    pub x: i32,
    pub y: i32,
    pub largura: i32,
    pub altura: i32,
}

/// Acha as fileiras pela borda: n cartas em leque têm n + 1 linhas verticais do mesmo tamanho.
pub fn fileiras(im: &Img, lw: f64, lh: f64) -> Vec<Fileira> {
    let (w, h) = (im.w, im.h);
    let b: Vec<bool> = variacao_x(im).into_iter().map(|v| v > 40).collect();
    let b = dilatar(w, h, &b, 3, 1);
    let b = fechar(w, h, &b, 1, 5);
    let b = abrir(w, h, &b, 1, ((0.42 * lh) as usize).max(8));
    let mut t: Vec<(i32, i32, i32)> = manchas(w, h, &b, true)
        .into_iter()
        .filter(|s| 0.45 * lh < s.h as f64 && (s.h as f64) < 1.15 * lh && (s.w as f64) < 0.2 * lw)
        .map(|s| (s.x + s.w / 2, s.y, s.h))
        .collect();
    t.sort_unstable();
    let mut usado = vec![false; t.len()];
    let mut r = Vec::new();
    for i in 0..t.len() {
        if usado[i] {
            continue;
        }
        let (x, y, hh) = t[i];
        let (mut l, mut ult) = (vec![x], x);
        for j in i + 1..t.len() {
            let (x2, y2, h2) = t[j];
            if (x2 - ult) as f64 > 1.2 * lw {
                break;
            }
            let meio = (y2 as f64 + h2 as f64 / 2.0 - y as f64 - hh as f64 / 2.0).abs();
            if meio < 0.06 * lh && ((h2 - hh).abs() as f64) < 0.12 * lh {
                l.push(x2);
                usado[j] = true;
                ult = x2;
            }
        }
        let mut xs: Vec<i32> = Vec::new();
        for x in l {
            // a borda tem dois lados: junta
            if xs.last().is_none_or(|u| (x - u) as f64 > 0.07 * lw) {
                xs.push(x);
            }
        }
        if xs.len() < 2 {
            continue;
        }
        let mut d: Vec<i32> = xs.windows(2).map(|p| p[1] - p[0]).collect();
        let (n, m) = (d.len(), primeiro_maior(&d));
        let f = d[m] as f64 / hh as f64;
        if !(0.52 < f && f < 0.95) || (m != 0 && m != n - 1) {
            continue; // uma carta aparece inteira, numa das pontas
        }
        let maior = d.remove(m) as f64;
        if let (Some(a), Some(b)) = (d.iter().min(), d.iter().max()) {
            if (b - a) as f64 > (0.12 * lw).max(6.0) || *b as f64 > 0.97 * maior {
                continue; // leque ainda se mexendo
            }
        }
        r.push(Fileira { quantas: n, x: xs[0], y, largura: xs[xs.len() - 1] - xs[0], altura: hh });
    }
    r
}

/// Quantas cartas o adversário do 1x1 tem. None se não dá pra ver com certeza.
pub fn contar_viradas(im: &Img, lw: f64, lh: f64, y_mesa: f64, x_mesa: f64) -> Option<usize> {
    let z = im.faixa(0, 0, im.w as i32, ((y_mesa - 0.6 * lh) as i32).max(1));
    let f: Vec<Fileira> = fileiras(&z, lw, lh)
        .into_iter()
        .filter(|f| (f.x as f64 + f.largura as f64 / 2.0 - x_mesa).abs() < 3.5 * lw)
        .collect();
    if f.len() == 1 { Some(f[0].quantas) } else { None }
}

/// Manchinha lisa de cor cercada de preto: é o canto do coringa em jogos tipo 4 Colors.
#[derive(Clone, Copy)]
struct Pontinho {
    d: Simbolo,
    k: u8,
}

fn pontinhos(im: &Img, cores: &[Cor], g: f64) -> Vec<Pontinho> {
    let mut r = Vec::new();
    for m in cores {
        let (w, h) = (m.w as f64, m.h as f64);
        let cabe = |v: f64| 0.45 * g < v && v < 1.4 * g;
        if m.area < 0.12 * g * g || m.area > 1.3 * g * g || !cabe(w) || !cabe(h) {
            continue;
        }
        let f = ((0.16 * g) as i32).max(2);
        let (x0, y0, x1, y1) = (m.x - m.w / 2 - f, m.y - m.h / 2 - f, m.x + m.w / 2 + f, m.y + m.h / 2 + f);
        if x0 < 0 || y0 < 0 {
            continue;
        }
        let z = im.faixa(x0, y0, x1, y1).maximo();
        if z.vazia() {
            continue;
        }
        let topo = z.linha(0).iter().chain(z.linha(z.h - 1)).map(|p| p[0]);
        let lados = (0..z.h).flat_map(|y| [z.em(0, y)[0], z.em(z.w - 1, y)[0]]);
        let escuros = topo.chain(lados).filter(|v| *v < 85).count();
        if escuros as f64 > 0.6 * (2 * (z.w + z.h)) as f64 {
            let d = Simbolo {
                s: S_CORINGA,
                cor: Some(4),
                x: (m.x - m.w / 2) as f64,
                y: (m.y - m.h / 2) as f64,
                w,
                h,
                p: 0.9,
            };
            r.push(Pontinho { d, k: m.k });
        }
    }
    r
}

/// Carta da minha mão: onde clicar e quanta certeza.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NaMao {
    pub c: Carta,
    pub x: i32,
    pub y: i32,
    pub p: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mesa {
    pub s: u8,
    pub cor: Option<u8>,
    pub x: f64,
    pub y: f64,
    /// O mesmo símbolo no outro canto da carta.
    pub par: Option<(f64, f64)>,
}

impl Mesa {
    pub fn coringa(&self) -> bool {
        self.s >= S_CORINGA
    }
    pub fn carta(&self) -> Carta {
        carta_com(self.s, self.cor.unwrap_or(0))
    }
    /// (símbolo, cor), sem cor nos coringas.
    pub fn chave(&self) -> (u8, Option<u8>) {
        (self.s, if self.coringa() { None } else { self.cor })
    }
    fn de(d: &Simbolo, par: Option<&Simbolo>) -> Mesa {
        Mesa { s: d.s, cor: d.cor, x: d.x, y: d.y, par: par.map(|p| (p.x, p.y)) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leitura {
    pub mao: Vec<NaMao>,
    pub mesa: Option<Mesa>,
    pub cor: Option<u8>,
}

impl Leitura {
    pub fn cartas(&self) -> Vec<Carta> {
        self.mao.iter().map(|m| m.c).collect()
    }
}

#[derive(Default)]
pub struct Leitor {
    olho: Olho,
    uno: OlhoUno,
    /// Linha dos símbolos da mão e altura deles (a escala de tudo).
    pub y_mao: Option<f64>,
    pub g: f64,
    pub pos_mesa: Option<(f64, f64)>,
    /// linha da mão já confirmada (y, g)
    firme: Option<(f64, f64)>,
    seguidas: u32,
    /// desde quando procuro a mão e não acho
    perdida: Option<f64>,
    /// lugar da carta da mesa, idem
    mesa_ok: Option<(f64, f64)>,
    mesa_ant: Option<(f64, f64)>,
    mesa_seg: u32,
    mesa_vista: Option<f64>,
}

/// Quanto o tamanho de um símbolo da mão pode variar.
const TAMANHO: std::ops::Range<f64> = 0.72..1.4;

impl Leitor {
    /// Largura e altura de uma carta, estimadas pelo tamanho do símbolo.
    pub fn y(&self) -> f64 {
        self.y_mao.unwrap_or(0.0)
    }

    pub fn ler(&mut self, im: &Img) -> Option<Leitura> {
        let d = self.olho.ver(im);
        let cores = mancha_cores(im, false);
        let sumida = self.perdida.map_or(0.0, |p| agora() - p);
        let mut mao = self.achar_mao(&d, im.h as f64, self.firme.map(|f| f.1));
        if mao.is_empty() && self.firme.is_some() && sumida > 8.0 {
            mao = self.achar_mao(&d, im.h as f64, None); // o jogo pode ter mudado de tamanho
        }
        let g0 = if mao.is_empty() { self.g } else { mediana(mao.iter().map(|d| d.h)) };
        if g0 > 0.0 {
            // soma os coringas sem símbolo branco na mesma fileira
            let y0 = if mao.is_empty() { self.y() + g0 / 2.0 } else { mediana(mao.iter().map(Simbolo::my)) };
            for p in pontinhos(im, &cores, g0) {
                let d = p.d;
                if (d.my() - y0).abs() < 0.8 * g0
                    && mao.iter().all(|o| (d.x - o.x).abs() > 0.9 * g0)
                    && canto_esquerdo(im, &d, g0)
                {
                    mao.push(Simbolo { h: g0, ..d });
                }
            }
            mao.sort_by(|a, b| a.x.total_cmp(&b.x));
        }
        if mao.is_empty() {
            self.perdida.get_or_insert_with(agora);
            return None;
        }
        let (g, y) = (mediana(mao.iter().map(|d| d.h)), mediana(mao.iter().map(|d| d.y)));
        // a mão não pula de lugar: outra fileira (ícones da barra do Windows, por exemplo) só vale
        // se a mão de verdade sumiu faz tempo
        // e poucos símbolos soltos (o "1" de "PLAYER 1", o botão UNO) convencem menos que uma mão inteira
        if self.firme.is_some_and(|f| (y - f.0).abs() > 1.5 * f.1 || !TAMANHO.contains(&(g / f.1))) {
            if sumida < if mao.len() >= 3 { 8.0 } else { 20.0 } {
                self.perdida.get_or_insert_with(agora);
                return None;
            }
            self.firme = None;
            self.seguidas = 0;
        }
        self.seguidas = if self.y_mao.is_some_and(|u| (y - u).abs() < g) { self.seguidas + 1 } else { 0 };
        if self.seguidas >= 4 && mao.len() >= 3 {
            self.firme = Some((y, g));
        }
        self.perdida = None;
        (self.g, self.y_mao) = (g, Some(y));
        let extra: Vec<Pontinho> = pontinhos(im, &cores, g)
            .into_iter()
            .filter(|p| d.iter().all(|o| (p.d.x - o.x).abs() > 0.8 * g || (p.d.y - o.y).abs() > 0.8 * g))
            .collect();
        let mesa = self.mesa_firme(im, &d, g, &extra);
        let cor = mesa.and_then(|m| if m.coringa() { indicador(im, &m, g) } else { m.cor });
        let mao = mao
            .iter()
            .map(|d| NaMao { c: d.carta(), x: d.mx() as i32, y: (d.y + 1.4 * d.h) as i32, p: d.p })
            .collect();
        Some(Leitura { mao, mesa, cor })
    }

    /// Fileira de símbolos do mesmo tamanho na parte de baixo; em empate, a de cima
    /// (o canto de baixo da última carta também tem símbolo).
    fn achar_mao(&self, d: &[Simbolo], alt: f64, conhecida: Option<f64>) -> Vec<Simbolo> {
        // já conheço a mão: símbolo de outro tamanho é texto ou botão (o "1" de "PLAYER 1", por exemplo)
        let mut c: Vec<Simbolo> = d
            .iter()
            .copied()
            .filter(|d| d.y > 0.5 * alt && conhecida.is_none_or(|g| TAMANHO.contains(&(d.h / g))))
            .collect();
        c.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut usado = vec![false; c.len()];
        let mut melhor: (f64, Vec<Simbolo>) = (f64::MIN, vec![]);
        for i in 0..c.len() {
            if usado[i] {
                continue;
            }
            usado[i] = true;
            let (mut fila, mut g) = (vec![i], vec![c[i]]);
            while let Some(a) = fila.pop() {
                let a = c[a];
                for (j, b) in c.iter().enumerate() {
                    let f = a.h / b.h;
                    if !usado[j]
                        && (a.my() - b.my()).abs() < 1.3 * a.h
                        && (a.x - b.x).abs() < 12.0 * a.h
                        && 0.6 < f
                        && f < 1.65
                    {
                        usado[j] = true;
                        g.push(*b);
                        fila.push(j);
                    }
                }
            }
            let y = mediana(g.iter().map(|d| d.y));
            let escala = if self.g > 0.0 { self.g } else { 20.0 };
            let perto = self.y_mao.is_some_and(|u| (y - u).abs() < 2.5 * escala);
            let nota = g.len() as f64 + if perto { 2.5 } else { 0.0 } - y / alt;
            if nota > melhor.0 {
                melhor = (nota, g);
            }
        }
        let mut m = melhor.1;
        m.sort_by(|a, b| a.x.total_cmp(&b.x));
        m
    }

    /// A carta da mesa também não pula de lugar. Sem isto, a mãozinha que aponta o monte em alguns jogos
    /// fazia o verso do monte virar "coringa na mesa" várias vezes por segundo.
    fn mesa_firme(&mut self, im: &Img, d: &[Simbolo], g: f64, extra: &[Pontinho]) -> Option<Mesa> {
        let mut m = self.achar_mesa(im, d, g, extra);
        if let (Some(a), Some(ok)) = (m, self.mesa_ok) {
            let longe = |x: f64, y: f64| (x - ok.0).abs() > 3.0 * g || (y - ok.1).abs() > 3.0 * g;
            if longe(a.x, a.y) {
                let perto: Vec<Simbolo> = d.iter().copied().filter(|d| !longe(d.x, d.y)).collect();
                let e2: Vec<Pontinho> = extra.iter().copied().filter(|p| !longe(p.d.x, p.d.y)).collect();
                let m2 = if perto.is_empty() { None } else { self.achar_mesa(im, &perto, g, &e2) };
                if let Some(b) = m2.filter(|b| !longe(b.x, b.y)) {
                    m = Some(b);
                } else if agora() - self.mesa_vista.unwrap_or(NUNCA) < 6.0 {
                    return None;
                } else {
                    self.mesa_ok = None;
                }
            }
        }
        if let Some(m) = &m {
            let parada = self.mesa_ant.is_some_and(|u| (m.x - u.0).abs() + (m.y - u.1).abs() < g);
            self.mesa_seg = if parada { self.mesa_seg + 1 } else { 0 };
            self.mesa_ant = Some((m.x, m.y));
            if self.mesa_seg >= 4 && self.mesa_ok.is_none() {
                self.mesa_ok = self.mesa_ant;
            }
            self.mesa_vista = Some(agora());
        }
        m
    }

    fn achar_mesa(&self, im: &Img, d: &[Simbolo], g: f64, extra: &[Pontinho]) -> Option<Mesa> {
        let (w, h) = (im.w as f64, im.h as f64);
        let lim = (0.68 * h).min(self.y() - 2.0 * g);
        let (x0, y0, x1, y1) = ((0.25 * w).floor(), (0.18 * h).floor(), (0.75 * w).floor(), lim.floor());
        let mut c: Vec<Simbolo> =
            d.iter().copied().filter(|d| x0 < d.x && d.x < x1 && y0 < d.y && d.y + d.h < y1).collect();
        if c.is_empty() {
            // coringa só com 4 pontinhos nos cantos
            let q: Vec<&Pontinho> =
                extra.iter().filter(|p| x0 < p.d.x && p.d.x < x1 && y0 < p.d.y && p.d.y < y1).collect();
            for a in &q {
                let viz: Vec<&&Pontinho> = q
                    .iter()
                    .filter(|b| {
                        let (dx, dy) = (b.d.x - a.d.x, b.d.y - a.d.y);
                        -g < dx && dx < 6.5 * g && -g < dy && dy < 10.0 * g
                    })
                    .collect();
                if (0..4).filter(|k| viz.iter().any(|b| b.k == *k)).count() >= 3 {
                    let par = viz.iter().max_by(|a, b| (a.d.x + a.d.y).total_cmp(&(b.d.x + b.d.y)));
                    return Some(Mesa::de(&a.d, par.map(|p| &p.d)));
                }
            }
        }
        if c.is_empty() {
            // carta torta na mesa: gira o miolo da tela
            let sub = im.faixa(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
            if sub.vazia() {
                return None;
            }
            for a in [-22.0f64, 22.0, -45.0, 45.0, 180.0, 158.0, 202.0, 90.0, -90.0] {
                let m = matriz_rotacao(sub.w as f64 / 2.0, sub.h as f64 / 2.0, a);
                let gir = transformar(&sub, &m, sub.w, sub.h, Some([0; 3]));
                let v = self.olho.ver_com(&gir, 0.9, ((0.5 * g) as i32).max(8), (4.5 * g) as i32);
                let inv = inverter(&m);
                let achou = !v.is_empty();
                c.extend(v.into_iter().map(|d| {
                    let p = aplicar(&inv, d.mx(), d.my());
                    Simbolo { x: p.0 + x0 - d.w / 2.0, y: p.1 + y0 - d.h / 2.0, ..d }
                }));
                if achou && (a.abs() == 22.0 || a.abs() == 45.0) {
                    break;
                }
            }
        }
        let igual = |a: &Simbolo, b: &Simbolo| a.s == b.s && a.cor == b.cor;
        let nota = |i: usize| {
            let d = &c[i];
            let alvo = self.pos_mesa.unwrap_or((w / 2.0, 0.47 * h));
            let dist = (d.mx() - alvo.0).hypot(d.my() - alvo.1);
            let par = c.iter().enumerate().any(|(j, o)| j != i && igual(o, d));
            d.p + (d.h / g).min(3.0) * 0.5 + if par { 0.5 } else { 0.0 } - dist / (10.0 * g)
        };
        let notas: Vec<f64> = (0..c.len()).map(nota).collect();
        if notas.is_empty() {
            return None;
        }
        let m = c[primeiro_maior(&notas)];
        // o canto de cima serve de referência melhor que o de baixo
        let i = (0..c.len())
            .filter(|&i| igual(&c[i], &m) && 0.7 < c[i].h / m.h && c[i].h / m.h < 1.4)
            .min_by(|a, b| c[*a].y.total_cmp(&c[*b].y))?;
        let par = (0..c.len()).find(|&j| j != i && igual(&c[j], &c[i]));
        Some(Mesa::de(&c[i], par.map(|j| &c[j])))
    }

    // ---------- botões ----------
    /// Palpites de onde fica o monte, do mais provável pro menos.
    pub fn monte(&self, im: &Img, mesa: Option<&Mesa>) -> Vec<Ponto> {
        let g = self.g;
        let (w, h) = (5.1 * g, 8.0 * g);
        let mut colado: Vec<Ponto> = vec![];
        if let Some(m) = mesa {
            let (cx, cy) = match m.par {
                Some(p) if (p.1 - m.y).abs() > 3.0 * g && (p.0 - m.x).abs() > 1.5 * g => {
                    ((p.0 + m.x + g) / 2.0, (p.1 + m.y + g) / 2.0)
                }
                _ => (m.x + w / 2.0 - 0.4 * g, m.y + h / 2.0 - 0.5 * g),
            };
            colado = vec![((cx - 1.05 * w) as i32, cy as i32), ((cx + 1.05 * w) as i32, cy as i32)];
        }
        let lim = self.y() - 3.0 * g;
        let meios = |bs: Vec<Ret>| -> Vec<Ponto> {
            bs.iter().filter(|b| sozinho(b, &bs)).map(|b| (b[0] + b[2] / 2, b[1] + b[3] / 2)).collect()
        };
        let us = self.uno.ver(im, 0.6).into_iter().filter(|b| (b[1] as f64) < lim && (b[3] as f64) < 4.0 * g);
        let mut longe = meios(us.collect());
        // versos de carta: bloco escuro do tamanho de uma carta, sem irmãos colados
        let k = ((0.8 * g) as usize) | 1; // emenda o verso cortado pelo logotipo
        let esc = fechar(im.w, im.h, &mascara_de(&im.maximo(), |v| v < 70), k, k);
        let b = manchas(im.w, im.h, &esc, false).into_iter().filter(|s| {
            let (sw, sh) = (s.w as f64, s.h as f64);
            0.4 * w < sw && sw < 1.4 * w && 0.2 * h < sh && sh < 1.4 * h && s.area as f64 > 0.2 * sw * sh && (s.y as f64) < lim
        });
        longe.extend(meios(b.map(|s| [s.x, s.y, s.w, s.h]).collect()));
        let c = self.pos_mesa.unwrap_or((im.w as f64 / 2.0, 0.45 * im.h as f64));
        longe.sort_by(|a, b| {
            let d = |p: &Ponto| (p.0 as f64 - c.0).abs() + (p.1 as f64 - c.1).abs();
            d(a).total_cmp(&d(b))
        });
        // parece verso: tem bastante preto em volta
        let eh_verso = |p: &Ponto| {
            let (x, y) = (p.0 as f64, p.1 as f64);
            let z = im.faixa((x - 0.4 * w) as i32, (y - 0.4 * h) as i32, (x + 0.4 * w) as i32, (y + 0.4 * h) as i32);
            let preto = z.d.iter().filter(|p| *p.iter().max().unwrap() < 75).count();
            preto as f64 > 0.25 * z.d.len() as f64
        };
        let (bons, ruins): (Vec<Ponto>, Vec<Ponto>) = colado.into_iter().partition(eh_verso);
        let mut r: Vec<Ponto> = Vec::new();
        for p in bons.into_iter().chain(longe).chain(ruins) {
            let na_mesa = self.pos_mesa.is_some()
                && (p.0 as f64 - c.0).abs() < 0.3 * w
                && (p.1 as f64 - c.1).abs() < 0.3 * h;
            if !na_mesa && r.iter().all(|q| ((p.0 - q.0).abs() + (p.1 - q.1).abs()) as f64 > 2.0 * g) {
                r.push(p);
            }
        }
        r.truncate(6);
        r
    }

    /// Botão UNO (ou o '1' colorido do 4 Colors) e se é certeza.
    /// antes = tela de quando eu tinha 3+ cartas.
    pub fn botao_uno(&self, im: &Img, antes: Option<&Img>) -> Option<(Ponto, bool)> {
        let (g, h, w) = (self.g, im.h as f64, im.w as f64);
        let b: Vec<Ret> = propostas(im, ((0.7 * g) as i32).max(8), (3.0 * g) as i32)
            .into_iter()
            .filter(|b| (b[1] as f64) < self.y() - g || b[0] as f64 > 0.7 * w)
            .collect();
        // pinta o fundo de vermelho: a rede só conhece símbolo em carta de uma cor
        let cs: Vec<Img> = b
            .iter()
            .map(|b| recortar(im, *b).mapear(|p| if *p.iter().min().unwrap() > 170 { p } else { [35, 30, 200] }))
            .collect();
        let mut p: Vec<(f32, Ret)> = self.olho.classificar(&cs).iter().map(|p| p[1]).zip(b).collect();
        p.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, b) in p.into_iter().take_while(|p| p.0 >= 0.5) {
            let f = (1.2 * g) as i32;
            let z = im.faixa(b[0] - f, b[1] - f, b[0] + b[2] + f, b[1] + b[3] + f);
            let mut n = [0usize; 4];
            for px in &z.d {
                let [h, s, v] = hsv(*px);
                if s > 95 && v > 60 {
                    if let Some(k) = faixa_cor(h) {
                        n[k as usize] += 1;
                    }
                }
            }
            // em volta do botão é mesa; em volta do desenho de 4 cores do verso das cartas é preto
            let preto = z.d.iter().filter(|p| p.iter().max().unwrap() < &50).count();
            if *n.iter().min().unwrap() as f64 > 0.04 * z.d.len() as f64 && preto * 4 < z.d.len() {
                // o '1' de 4 cores não se confunde com verso de carta
                return Some(((b[0] + b[2] / 2, b[1] + b[3] / 2), true));
            }
        }
        let antes = antes.filter(|a| a.mesma_forma(im));
        self.uno
            .ver(im, 0.85)
            .into_iter()
            .filter_map(|r| {
                let [x, y, bw, bh] = r;
                let novo = antes.is_some_and(|a| dif_media(&a.recorte(r), &im.recorte(r)) > 25.0);
                let na_mesa = self.pos_mesa.is_some_and(|p| {
                    (x as f64 + bw as f64 / 2.0 - p.0).abs() < 6.0 * g && (y as f64 - p.1).abs() < 6.0 * g
                });
                (!na_mesa && (novo || y as f64 > 0.5 * h)).then_some((novo, y, (x + bw / 2, y + bh / 2)))
            })
            .max()
            .map(|c| (c.2, false))
    }
}

/// A beirada da carta tem que estar logo à esquerda (canto direito do coringa não conta).
fn canto_esquerdo(im: &Img, d: &Simbolo, g: f64) -> bool {
    let y = d.my() as i32;
    let z = im.faixa((d.x - g) as i32, y - 2, (d.x - 0.25 * g) as i32, y + 3);
    z.d.iter().flatten().any(|v| *v > 90)
}

/// Mancha lisa de uma cor só perto da mesa, sem irmã de outra cor do mesmo tamanho.
fn indicador(im: &Img, mesa: &Mesa, g: f64) -> Option<u8> {
    let (cx, cy, mut g) = (mesa.x, mesa.y, g);
    let v = |a: f64| a.max(0.0) as i32;
    let mut z = im.faixa(v(cx - 12.0 * g), v(cy - 8.0 * g), (cx + 12.0 * g) as i32, (cy + 10.0 * g) as i32);
    if z.vazia() {
        return None;
    }
    if g > 23.0 {
        // resolução alta: reduz pra escala em que os contornos são nítidos
        let t = |n: usize| ((n as f64 * 20.0 / g).round() as usize).max(1);
        z = redimensionar(&z, t(z.w), t(z.h));
        g = 20.0;
    }
    let roxo = |m: &Cor| {
        // botão roxo do lado do losango não é "azul"
        let p = z.faixa(m.x - m.w / 3, m.y - m.h / 3, m.x + m.w / 3 + 1, m.y + m.h / 3 + 1);
        let h: Vec<f64> = p.d.iter().map(|p| hsv(*p)).filter(|p| p[1] > 120).map(|p| p[0] as f64).collect();
        m.k == 3 && mediana(h) > 121.0
    };
    let m: Vec<Cor> = mancha_cores(&z, true)
        .into_iter()
        .filter(|m| m.area >= 1.6 * g * g && m.area <= 40.0 * g * g && !roxo(m))
        .collect();
    let so: Vec<&Cor> = m
        .iter()
        .filter(|a| !m.iter().any(|o| o.k != a.k && 0.6 < o.area / a.area && o.area / a.area < 1.6))
        .collect();
    let areas: Vec<f64> = so.iter().map(|m| m.area).collect();
    (!so.is_empty()).then(|| so[primeiro_maior(&areas)].k)
}

/// As cartas viradas dos adversários vêm em fileira; o monte vem sozinho.
fn sozinho(b: &Ret, todos: &[Ret]) -> bool {
    !todos.iter().any(|o| {
        o != b && (b[0] - o[0]).abs() < 2 * b[2] && ((b[1] - o[1]).abs() as f64) < 0.6 * b[3] as f64 + 4.0
    })
}

/// Descobre que pedaços da tela acompanham a cor da mesa (losango, seta, moldura, brilho...).
/// Com carta normal na mesa a cor é conhecida; quando sai um coringa, pergunta pra esses pedaços.
#[derive(Clone)]
pub struct CorAprendida {
    certo: Vec<[u32; 4]>,
    total: [u32; 4],
}

impl Default for CorAprendida {
    fn default() -> Self {
        CorAprendida { certo: vec![[0; 4]; Self::LG * Self::AG], total: [0; 4] }
    }
}

impl CorAprendida {
    const LG: usize = 160;
    const AG: usize = 90;

    fn mapa(&self, im: &Img, y_mao: f64, carta: Zona) -> Vec<Option<u8>> {
        let mut m: Vec<Option<u8>> = redimensionar(im, Self::LG, Self::AG)
            .d
            .iter()
            .map(|p| {
                let [h, s, v] = hsv(*p);
                if s > 80 && v > 60 { faixa_cor(h) } else { None }
            })
            .collect();
        // a minha mão não conta
        let y = ((y_mao / im.h as f64 * Self::AG as f64) as usize).saturating_sub(1).min(Self::AG);
        m[y * Self::LG..].fill(None);
        // nem a carta da mesa: o coringa tem as 4 cores nela
        let (fx, fy) = (Self::LG as f64 / im.w as f64, Self::AG as f64 / im.h as f64);
        let c = |v: f64, f: f64, n: usize| ((v.trunc() * f).max(0.0) as usize).min(n);
        let (x0, x1) = (c(carta[0], fx, Self::LG), (c(carta[2], fx, Self::LG) + 1).min(Self::LG));
        for y in c(carta[1], fy, Self::AG)..(c(carta[3], fy, Self::AG) + 1).min(Self::AG) {
            m[y * Self::LG + x0..(y * Self::LG + x1).max(y * Self::LG + x0)].fill(None);
        }
        m
    }

    pub fn aprender(&mut self, im: &Img, y_mao: f64, cor: u8, carta: Zona) {
        for (i, k) in self.mapa(im, y_mao, carta).into_iter().enumerate() {
            self.certo[i][cor as usize] += (k == Some(cor)) as u32;
        }
        self.total[cor as usize] += 1;
    }

    pub fn ler(&self, im: &Img, y_mao: f64, carta: Zona) -> Option<u8> {
        let vistas: Vec<usize> = (0..4).filter(|&k| self.total[k] >= 2).collect();
        if vistas.len() < 2 {
            return None;
        }
        let mut q = [0usize; 4];
        for (c, k) in self.certo.iter().zip(self.mapa(im, y_mao, carta)) {
            if let Some(k) = k {
                q[k as usize] += vistas.iter().all(|&v| c[v] as f64 >= 0.8 * self.total[v] as f64) as usize;
            }
        }
        let votos: usize = q.iter().sum();
        let i = primeiro_maior(&q);
        (votos >= 2 && q[i] as f64 >= 0.7 * votos as f64).then_some(i as u8)
    }
}

/// Descobre sozinho o sinal de "sua vez" do jogo: nome que acende, botão que apaga, brilho...
/// Compara a tela de quando uma jogada minha FOI aceita com a de logo depois, quando a vez é do outro.
#[derive(Default)]
pub struct VezAprendida {
    minha: Vec<Vec<[f32; 3]>>,
    outro: Vec<Vec<[f32; 3]>>,
    /// pedaços que servem de sinal: (posição, média na minha vez, média na do outro)
    celulas: Option<Vec<(usize, [f32; 3], [f32; 3])>>,
}

impl VezAprendida {
    const LG: usize = 192;
    const AG: usize = 108;

    fn mapa(im: &Img) -> Vec<[f32; 3]> {
        redimensionar(im, Self::LG, Self::AG).d.iter().map(|p| p.map(f32::from)).collect()
    }

    /// fora = retângulos que mudam por outro motivo (mão, mesa): não servem de sinal.
    pub fn anotar(&mut self, im: &Img, minha: bool, fora: &[Zona]) {
        let mut m = Self::mapa(im);
        let (fx, fy) = (Self::LG as f64 / im.w as f64, Self::AG as f64 / im.h as f64);
        for z in fora {
            let ini = |v: f64| (v as i32 - 1).max(0) as usize;
            let fim = |v: f64, n: usize| (v as i32 + 2).clamp(0, n as i32) as usize;
            let (x0, x1) = (ini(z[0] * fx), fim(z[2] * fx, Self::LG));
            for y in ini(z[1] * fy)..fim(z[3] * fy, Self::AG) {
                if x0 < x1 {
                    m[y * Self::LG + x0..y * Self::LG + x1].fill([f32::NAN; 3]);
                }
            }
        }
        let l = if minha { &mut self.minha } else { &mut self.outro };
        l.push(m);
        if l.len() > 14 {
            l.remove(0);
        }
        self.celulas = None;
    }

    fn aprender(&self) -> Vec<(usize, [f32; 3], [f32; 3])> {
        let resumo = |l: &[Vec<[f32; 3]>], i: usize| -> ([f32; 3], [f32; 3]) {
            let n = l.len() as f32;
            let me: [f32; 3] = std::array::from_fn(|k| l.iter().map(|m| m[i][k]).sum::<f32>() / n);
            let dp = std::array::from_fn(|k| (l.iter().map(|m| (m[i][k] - me[k]).powi(2)).sum::<f32>() / n).sqrt());
            (me, dp)
        };
        (0..Self::LG * Self::AG)
            .filter_map(|i| {
                let ((a, sa), (b, sb)) = (resumo(&self.minha, i), resumo(&self.outro, i));
                if a[0].is_nan() || b[0].is_nan() {
                    return None;
                }
                // o sinal tem que ser firme: diferença grande perto do quanto varia dentro de cada caso
                let dif: [f32; 3] = std::array::from_fn(|k| (a[k] - b[k]).abs());
                let forca = (0..3).map(|k| dif[k] / (sa[k] + sb[k] + 3.0)).fold(0.0, f32::max);
                (forca > 2.2 && dif.iter().any(|d| *d > 9.0)).then_some((i, a, b))
            })
            .collect()
    }

    /// Some(true) = minha vez, Some(false) = vez de outro, None = ainda não sei.
    pub fn ler(&mut self, im: &Img) -> Option<bool> {
        if self.minha.len() < 3 || self.outro.len() < 3 {
            return None;
        }
        if self.celulas.is_none() {
            self.celulas = Some(self.aprender());
        }
        let cel = self.celulas.as_ref().unwrap();
        if cel.len() < 3 {
            return None;
        }
        let m = Self::mapa(im);
        let d = |p: &[f32; 3], q: &[f32; 3]| (0..3).map(|k| (p[k] - q[k]).abs()).sum::<f32>();
        let perto = cel.iter().filter(|(i, a, b)| d(&m[*i], a) < d(&m[*i], b)).count();
        let f = perto as f64 / cel.len() as f64;
        if f > 0.85 {
            Some(true)
        } else if f < 0.15 {
            Some(false)
        } else {
            None
        }
    }
}
