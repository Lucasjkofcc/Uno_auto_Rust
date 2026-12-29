//! O olho automático: acha e lê símbolos de carta em qualquer tela, sem calibrar.
//!
//! 1) procura manchas claras do tamanho de um símbolo (propostas)
//! 2) uma rede neural pequena (modelo.onnx) diz o que é cada uma, ou "nada"
//! 3) a cor sai do fundo em volta do símbolo
use std::collections::BTreeSet;

use rayon::prelude::*;

use crate::imagem::*;
use crate::motor::*;
use crate::rede::Rede;

const LADO: usize = 32;
/// Os 15 símbolos + "nada".
const CLASSES: usize = 16;

/// Faixas de matiz das 4 cores: vermelho, amarelo, verde, azul.
pub fn faixa_cor(h: u8) -> Option<u8> {
    match h {
        0..=10 | 169..=255 => Some(0),
        14..=35 => Some(1),
        36..=87 => Some(2),
        88..=127 => Some(3),
        _ => None,
    }
}

/// Caixas de possíveis símbolos claros.
pub fn propostas(im: &Img, hmin: i32, hmax: i32) -> Vec<Ret> {
    let m = im.minimo();
    let (fmin, fmax) = (hmin as f64, hmax as f64);
    let partes: Vec<Vec<Ret>> = [205u8, 160, 105]
        .into_par_iter()
        .map(|lim| {
            let mut peq: Vec<Ret> = manchas(m.w, m.h, &mascara_de(&m, |v| v > lim), true)
                .into_iter()
                .filter(|s| s.h <= hmax && s.w as f64 <= fmax * 1.3 && s.w.max(s.h) as f64 >= (fmin * 0.5).max(5.0) && s.area >= 6)
                .map(|s| [s.x, s.y, s.w, s.h])
                .collect();
            if peq.len() > 1500 {
                // textura demais: fica com as maiores
                peq.sort_by_key(|b| -b[2] * b[3]);
                peq.truncate(1500);
            }
            let mut todas: Vec<Ret> = peq.iter().copied().filter(|b| b[3] >= hmin).collect();
            // junta pedaços vizinhos: "+" com "2", o risco do 6/9, as duas setas do inverte
            for (i, a) in peq.iter().enumerate() {
                let t = 0.35 * a[2].max(a[3]) as f64;
                let viz = peq[i + 1..].iter().filter(|b| {
                    let gx = b[0].max(a[0]) - (b[0] + b[2]).min(a[0] + a[2]);
                    let gy = b[1].max(a[1]) - (b[1] + b[3]).min(a[1] + a[3]);
                    (gx as f64) < t && (gy as f64) < t
                });
                for b in viz.take(8) {
                    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
                    let (w, h) = ((a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y);
                    if hmin <= h && h <= hmax && w as f64 <= 1.9 * h as f64 && h as f64 <= 2.2 * w as f64 + 8.0 {
                        todas.push([x, y, w, h]);
                    }
                }
            }
            todas
        })
        .collect();
    let todas: BTreeSet<Ret> = partes.into_iter().flatten().collect();
    todas
        .into_iter()
        .filter(|b| {
            let r = b[2] as f64 / b[3] as f64;
            0.16 < r && r < 2.0
        })
        .collect()
}

/// Quadrado 32x32 em volta da caixa, com um pouco do que tem em volta.
pub fn recortar(im: &Img, b: Ret) -> Img {
    let [x, y, w, h] = b.map(f64::from);
    let e = LADO as f64 / (w.max(h) * 1.55);
    let m = [[e, 0.0, 16.0 - (x + w / 2.0) * e], [0.0, e, 16.0 - (y + h / 2.0) * e]];
    transformar(im, &m, LADO, LADO, None)
}

/// Pixels -> números que a rede entende.
fn normalizar(c: &Img) -> Vec<f32> {
    let mx = c.d.iter().flatten().max().copied().unwrap_or(0).max(60) as f32;
    c.d.iter().flatten().map(|v| *v as f32 / mx - 0.5).collect()
}

/// 0-3 = cor UNO, 4 = preto, None = nenhuma. Olha só em volta/dentro do símbolo.
pub fn cor_fundo(im: &Img, b: Ret) -> Option<u8> {
    let [x, y, w, h] = b;
    let f = (0.22 * w.max(h) as f64) as i32 + 1;
    let r = im.faixa(x - f, y - f, x + w + f, y + h + f);
    let (mut q, mut preto) = ([0usize; 4], 0usize);
    for p in &r.d {
        let [h, s, v] = hsv(*p);
        if s > 95 && v > 60 {
            if let Some(k) = faixa_cor(h) {
                q[k as usize] += 1;
            }
        }
        preto += (v < 60) as usize;
    }
    let i = primeiro_maior(&q);
    let (n, soma) = (r.d.len() as f64, q.iter().sum::<usize>() as f64);
    if q[i] as f64 > 0.22 * n && q[i] as f64 > 0.7 * soma {
        Some(i as u8)
    } else if preto as f64 > 0.22 * n {
        Some(4)
    } else {
        None
    }
}

pub fn primeiro_maior<T: PartialOrd + Copy>(q: &[T]) -> usize {
    let mut m = 0;
    for (i, v) in q.iter().enumerate() {
        if *v > q[m] {
            m = i;
        }
    }
    m
}

/// Um símbolo encontrado na tela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Simbolo {
    /// índice em SIMBOLOS
    pub s: u8,
    /// 0-3, ou 4 = preto
    pub cor: Option<u8>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub p: f64,
}

impl Simbolo {
    pub fn mx(&self) -> f64 {
        self.x + self.w / 2.0
    }
    pub fn my(&self) -> f64 {
        self.y + self.h / 2.0
    }
    pub fn coringa(&self) -> bool {
        self.s >= S_CORINGA
    }
    pub fn carta(&self) -> Carta {
        carta_com(self.s, self.cor.unwrap_or(0))
    }
}

pub struct Olho {
    rede: Rede,
}

impl Default for Olho {
    fn default() -> Self {
        Olho { rede: Rede::ler(include_bytes!("../modelo.onnx")).expect("modelo.onnx embutido") }
    }
}

impl Olho {
    pub fn classificar(&self, cs: &[Img]) -> Vec<[f32; CLASSES]> {
        let xs: Vec<Vec<f32>> = cs.par_iter().map(normalizar).collect();
        self.rede
            .rodar(&xs, LADO, LADO, 3)
            .into_iter()
            .map(|z| {
                let mx = z.iter().copied().fold(f32::MIN, f32::max);
                let e: Vec<f32> = z.iter().map(|v| (v - mx).exp()).collect();
                let s: f32 = e.iter().sum();
                std::array::from_fn(|i| e[i] / s)
            })
            .collect()
    }

    pub fn ver(&self, im: &Img) -> Vec<Simbolo> {
        let h = im.h as i32;
        self.ver_com(im, 0.8, (h / 75).max(9), h / 8)
    }

    /// Símbolos sem repetição, do mais certo pro menos.
    pub fn ver_com(&self, im: &Img, limiar: f32, hmin: i32, hmax: i32) -> Vec<Simbolo> {
        let bs = propostas(im, hmin, hmax);
        let cs: Vec<Img> = bs.par_iter().map(|b| recortar(im, *b)).collect();
        let mut ach = Vec::new();
        for (b, p) in bs.iter().zip(self.classificar(&cs)) {
            let k = primeiro_maior(&p[..CLASSES - 1]);
            if p[k] < limiar {
                continue;
            }
            let (s, cor) = (k as u8, cor_fundo(im, *b));
            if (s < S_CORINGA && !matches!(cor, Some(0..=3))) || (s == S_MAIS4 && cor != Some(4)) {
                continue;
            }
            let [x, y, w, h] = b.map(f64::from);
            ach.push(Simbolo { s, cor, x, y, w, h, p: p[k] as f64 });
        }
        // empate de confiança: fica a caixa maior (o "+2" inteiro ganha do "2")
        ach.sort_by_key(|a| -((a.p * 10.0).round() * 1e6 + a.w * a.h) as i64);
        let mut fim: Vec<Simbolo> = Vec::new();
        for a in ach {
            if fim.iter().all(|o| {
                (a.mx() - o.mx()).abs() > 0.4 * (a.w + o.w) || (a.my() - o.my()).abs() > 0.4 * (a.h + o.h)
            }) {
                fim.push(a);
            }
        }
        fim
    }
}

// ---------------------------------------------------------------- palavra "UNO"
/// Três letras vizinhas de altura parecida: candidatos a 'UNO'.
pub fn trios(im: &Img) -> Vec<Ret> {
    let (m, mx, hv) = (im.minimo(), im.maximo(), im.hsv());
    let mascaras: [Vec<bool>; 4] = [
        mascara_de(&m, |v| v > 200),
        mascara_de(&m, |v| v > 140),
        hv.d.iter().map(|[h, s, v]| *h > 15 && *h < 36 && *s > 90 && *v > 150).collect(),
        mascara_de(&mx, |v| v < 60),
    ];
    let partes: Vec<Vec<Ret>> = mascaras
        .par_iter()
        .map(|mk| {
            let mut p: Vec<[f64; 4]> = manchas(im.w, im.h, mk, false)
                .into_iter()
                .filter(|s| (10..=110).contains(&s.h) && s.w < 2 * s.h && s.w as f64 > 0.3 * s.h as f64)
                .map(|s| [s.x, s.y, s.w, s.h].map(f64::from))
                .collect();
            if p.len() > 1200 {
                return vec![];
            }
            p.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let vizinho = |a: &[f64; 4]| {
                p.iter().find(|b| {
                    let dx = b[0] - (a[0] + a[2]);
                    let dy = (b[1] + b[3] / 2.0 - a[1] - a[3] / 2.0).abs();
                    dx > -0.35 * a[3] && dx < 0.6 * a[3] && b[0] > a[0] + 0.3 * a[2] && dy < 0.4 * a[3]
                        && b[3] > 0.65 * a[3] && b[3] < 1.5 * a[3]
                })
            };
            p.iter()
                .filter_map(|a| {
                    let b = vizinho(a)?;
                    let c = vizinho(b)?;
                    let y0 = a[1].min(b[1]).min(c[1]);
                    let y1 = (a[1] + a[3]).max(b[1] + b[3]).max(c[1] + c[3]);
                    Some([a[0], y0, c[0] + c[2] - a[0], y1 - y0].map(|v| v as i32))
                })
                .collect()
        })
        .collect();
    partes.into_iter().flatten().collect::<BTreeSet<_>>().into_iter().collect()
}

pub struct OlhoUno {
    rede: Rede,
}

impl Default for OlhoUno {
    fn default() -> Self {
        OlhoUno { rede: Rede::ler(include_bytes!("../modelo_uno.onnx")).expect("modelo_uno.onnx embutido") }
    }
}

impl OlhoUno {
    /// Caixas onde está escrito UNO.
    pub fn ver(&self, im: &Img, limiar: f32) -> Vec<Ret> {
        let bs = trios(im);
        let xs: Vec<Vec<f32>> = bs
            .par_iter()
            .map(|b| {
                let [x, y, w, h] = b.map(f64::from);
                let (ex, ey) = (56.0 / w, 26.0 / h);
                let m = [[ex, 0.0, 32.0 - (x + w / 2.0) * ex], [0.0, ey, 16.0 - (y + h / 2.0) * ey]];
                normalizar(&transformar(im, &m, 64, 32, None))
            })
            .collect();
        let mut ps: Vec<(f32, Ret)> =
            self.rede.rodar(&xs, 64, 32, 3).iter().zip(bs).map(|(z, b)| (1.0 / (1.0 + (z[0] - z[1]).exp()), b)).collect();
        ps.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut fim: Vec<Ret> = Vec::new();
        for (p, b) in ps {
            let meio = |b: &Ret| (b[0] as f64 + b[2] as f64 / 2.0, b[1] as f64 + b[3] as f64 / 2.0);
            let m = meio(&b);
            if p > limiar
                && fim.iter().all(|o| {
                    let n = meio(o);
                    (m.0 - n.0).abs() > 0.5 * o[2] as f64 || (m.1 - n.1).abs() > 0.7 * o[3] as f64
                })
            {
                fim.push(b);
            }
        }
        fim
    }
}
