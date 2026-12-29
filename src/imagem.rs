//! O pedaço do OpenCV que o bot usa, em Rust puro. Imagens coloridas são BGR, como no original,
//! e os resultados foram conferidos contra o OpenCV de verdade.
use std::path::Path;
use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use rayon::prelude::*;

/// Imagem com C bytes por pixel.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mat<const C: usize> {
    pub w: usize,
    pub h: usize,
    pub d: Vec<[u8; C]>,
}

/// Colorida (BGR).
pub type Img = Mat<3>;
/// Um canal só.
pub type Cinza = Mat<1>;

/// Retângulo x, y, largura, altura.
pub type Ret = [i32; 4];

/// Transformação afim 2x3.
pub type Afim = [[f64; 3]; 2];

impl<const C: usize> Mat<C> {
    pub fn nova(w: usize, h: usize, cor: [u8; C]) -> Self {
        Mat { w, h, d: vec![cor; w * h] }
    }

    #[inline]
    pub fn em(&self, x: usize, y: usize) -> [u8; C] {
        self.d[y * self.w + x]
    }

    #[inline]
    pub fn linha(&self, y: usize) -> &[[u8; C]] {
        &self.d[y * self.w..(y + 1) * self.w]
    }

    pub fn mesma_forma(&self, o: &Self) -> bool {
        self.w == o.w && self.h == o.h
    }

    pub fn vazia(&self) -> bool {
        self.d.is_empty()
    }

    /// Recorte de [x0, x1) por [y0, y1), já aparado nas bordas (pode sair vazio).
    pub fn faixa(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        let l = |v: i32, m: usize| v.clamp(0, m as i32) as usize;
        let (x0, x1, y0, y1) = (l(x0, self.w), l(x1, self.w), l(y0, self.h), l(y1, self.h));
        if x1 <= x0 || y1 <= y0 {
            return Mat { w: 0, h: 0, d: vec![] };
        }
        let mut d = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            d.extend_from_slice(&self.linha(y)[x0..x1]);
        }
        Mat { w: x1 - x0, h: y1 - y0, d }
    }

    pub fn recorte(&self, r: Ret) -> Self {
        self.faixa(r[0], r[1], r[0] + r[2], r[1] + r[3])
    }

    /// Pinta o retângulo [x0, x1) por [y0, y1), aparando nas bordas.
    pub fn pintar(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, cor: [u8; C]) {
        let l = |v: i32, m: usize| v.clamp(0, m as i32) as usize;
        let (x0, x1, y0, y1) = (l(x0, self.w), l(x1, self.w), l(y0, self.h), l(y1, self.h));
        if x1 <= x0 {
            return;
        }
        for y in y0..y1 {
            self.d[y * self.w + x0..y * self.w + x1].fill(cor);
        }
    }

    /// Aplica f pixel a pixel.
    pub fn mapear<const N: usize>(&self, f: impl Fn([u8; C]) -> [u8; N] + Sync) -> Mat<N> {
        let mut r = Mat::nova(self.w, self.h, [0; N]);
        if self.w > 0 {
            r.d.par_chunks_mut(self.w * 32).zip(self.d.par_chunks(self.w * 32)).for_each(|(o, i)| {
                for (o, i) in o.iter_mut().zip(i) {
                    *o = f(*i);
                }
            });
        }
        r
    }

    pub fn desvio(&self) -> f64 {
        let n = (self.d.len() * C).max(1) as f64;
        let v = || self.d.iter().flatten().map(|v| *v as f64);
        let m = v().sum::<f64>() / n;
        (v().map(|x| (x - m) * (x - m)).sum::<f64>() / n).sqrt()
    }
}

/// Diferença média entre duas imagens do mesmo tamanho.
pub fn dif_media<const C: usize>(a: &Mat<C>, b: &Mat<C>) -> f64 {
    if a.d.is_empty() {
        return 0.0;
    }
    let s: u64 = a.d.iter().flatten().zip(b.d.iter().flatten()).map(|(x, y)| x.abs_diff(*y) as u64).sum();
    s as f64 / (a.d.len() * C) as f64
}

impl Img {
    pub fn minimo(&self) -> Cinza {
        self.mapear(|p| [p[0].min(p[1]).min(p[2])])
    }

    pub fn maximo(&self) -> Cinza {
        self.mapear(|p| [p[0].max(p[1]).max(p[2])])
    }

    pub fn cinza(&self) -> Cinza {
        self.mapear(|p| [((p[0] as u32 * 3735 + p[1] as u32 * 19235 + p[2] as u32 * 9798 + (1 << 14)) >> 15) as u8])
    }

    pub fn hsv(&self) -> Img {
        self.mapear(hsv)
    }
}

/// BGR -> HSV de 8 bits (matiz de 0 a 179), com as mesmas contas inteiras do OpenCV.
#[inline]
pub fn hsv(p: [u8; 3]) -> [u8; 3] {
    static TAB: OnceLock<([i32; 256], [i32; 256])> = OnceLock::new();
    let (sdiv, hdiv) = TAB.get_or_init(|| {
        let (mut s, mut h) = ([0; 256], [0; 256]);
        for i in 1..256 {
            s[i] = ((255 << 12) as f64 / i as f64).round_ties_even() as i32;
            h[i] = ((180 << 12) as f64 / (6.0 * i as f64)).round_ties_even() as i32;
        }
        (s, h)
    });
    let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
    let v = b.max(g).max(r);
    let dif = v - b.min(g).min(r);
    let s = (dif * sdiv[v as usize] + (1 << 11)) >> 12;
    let h = if v == r {
        g - b
    } else if v == g {
        b - r + 2 * dif
    } else {
        r - g + 4 * dif
    };
    let h = (h * hdiv[dif as usize] + (1 << 11)) >> 12;
    [(if h < 0 { h + 180 } else { h }) as u8, s as u8, v as u8]
}

// ---------- arquivos ----------
pub fn decodificar(b: &[u8]) -> Option<Img> {
    let i = image::load_from_memory(b).ok()?.to_rgb8();
    let (w, h) = (i.width() as usize, i.height() as usize);
    Some(Mat { w, h, d: i.pixels().map(|p| [p.0[2], p.0[1], p.0[0]]).collect() })
}

pub fn ler_img(cam: &Path) -> Option<Img> {
    decodificar(&std::fs::read(cam).ok()?)
}

pub fn gravar_img(cam: &Path, im: &Img) -> Result<(), String> {
    let b: Vec<u8> = im.d.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
    image::save_buffer(cam, &b, im.w as u32, im.h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("não consegui gravar {}: {e}", cam.display()))
}

// ---------- manchas ----------
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mancha {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub area: i32,
    pub cx: f64,
    pub cy: f64,
}

/// Componentes conectados (sem o fundo), na mesma ordem do OpenCV. `oito` = vizinhança de 8.
pub fn manchas(w: usize, h: usize, m: &[bool], oito: bool) -> Vec<Mancha> {
    // trechos horizontais + união dos que se tocam entre linhas vizinhas
    struct Trecho {
        y: u32,
        a: u32,
        b: u32,
    }
    fn raiz(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    let mut t: Vec<Trecho> = Vec::new();
    let mut pai: Vec<u32> = Vec::new();
    let (mut ini_ant, mut fim_ant) = (0, 0);
    let folga = oito as u32;
    for y in 0..h {
        let l = &m[y * w..(y + 1) * w];
        let ini = t.len();
        let mut k = ini_ant;
        let mut x = 0;
        while x < w {
            if !l[x] {
                x += 1;
                continue;
            }
            let a = x;
            while x < w && l[x] {
                x += 1;
            }
            let (a, b) = (a as u32, x as u32);
            let eu = t.len() as u32;
            pai.push(eu);
            t.push(Trecho { y: y as u32, a, b });
            while k < fim_ant && t[k].b + folga <= a {
                k += 1;
            }
            let mut j = k;
            while j < fim_ant && t[j].a < b + folga {
                let (p, q) = (raiz(&mut pai, eu), raiz(&mut pai, j as u32));
                let (p, q) = (p.min(q), p.max(q));
                pai[q as usize] = p;
                j += 1;
            }
        }
        (ini_ant, fim_ant) = (ini, t.len());
    }
    struct Soma {
        chave: u64,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
        n: u64,
        sx: u64,
        sy: u64,
    }
    let mut id = vec![u32::MAX; t.len()];
    let mut s: Vec<Soma> = Vec::new();
    for i in 0..t.len() {
        let r = raiz(&mut pai, i as u32) as usize;
        let Trecho { y, a, b } = t[i];
        if id[r] == u32::MAX {
            id[r] = s.len() as u32;
            s.push(Soma { chave: u64::MAX, x0: a, y0: y, x1: b, y1: y, n: 0, sx: 0, sy: 0 });
        }
        let c = &mut s[id[r] as usize];
        // com 8 vizinhos o OpenCV numera por blocos de 2x2
        let k = if oito { (y as u64 / 2) << 32 | (a as u64 / 2) } else { (y as u64) << 32 | a as u64 };
        let n = (b - a) as u64;
        c.chave = c.chave.min(k);
        c.x0 = c.x0.min(a);
        c.x1 = c.x1.max(b);
        c.y1 = y;
        c.n += n;
        c.sx += n * (a + b - 1) as u64; // dobro da soma dos x
        c.sy += n * y as u64;
    }
    s.sort_by_key(|c| c.chave);
    s.iter()
        .map(|c| Mancha {
            x: c.x0 as i32,
            y: c.y0 as i32,
            w: (c.x1 - c.x0) as i32,
            h: (c.y1 - c.y0 + 1) as i32,
            area: c.n as i32,
            cx: c.sx as f64 / 2.0 / c.n as f64,
            cy: c.sy as f64 / c.n as f64,
        })
        .collect()
}

pub fn mascara_de(m: &Cinza, f: impl Fn(u8) -> bool) -> Vec<bool> {
    m.d.iter().map(|p| f(p[0])).collect()
}

/// Dilata (ou encolhe) uma máscara com um retângulo kw x kh, âncora no meio como no OpenCV.
fn morf1(w: usize, h: usize, m: &[bool], kw: usize, kh: usize, dilata: bool) -> Vec<bool> {
    // encolher = dilatar o contrário; fora da imagem não conta em nenhum dos dois
    let passo = |m: &[bool], n: usize, k: usize, salto: usize, linhas: usize, entre: usize| -> Vec<bool> {
        if k == 1 {
            return m.to_vec();
        }
        let (antes, depois) = (k / 2, k - 1 - k / 2);
        let mut r = vec![false; m.len()];
        for l in 0..linhas {
            let o = l * entre;
            let mut cont = 0i32;
            for i in 0..depois.min(n) {
                cont += m[o + i * salto] as i32;
            }
            for i in 0..n {
                if i + depois < n {
                    cont += m[o + (i + depois) * salto] as i32;
                }
                if i > antes {
                    cont -= m[o + (i - antes - 1) * salto] as i32;
                }
                r[o + i * salto] = cont > 0;
            }
        }
        r
    };
    let e: Vec<bool> = if dilata { m.to_vec() } else { m.iter().map(|v| !v).collect() };
    let e = passo(&e, w, kw, 1, h, w);
    let e = passo(&e, h, kh, w, w, 1);
    if dilata { e } else { e.into_iter().map(|v| !v).collect() }
}

pub fn dilatar(w: usize, h: usize, m: &[bool], kw: usize, kh: usize) -> Vec<bool> {
    morf1(w, h, m, kw, kh, true)
}

pub fn encolher(w: usize, h: usize, m: &[bool], kw: usize, kh: usize) -> Vec<bool> {
    morf1(w, h, m, kw, kh, false)
}

pub fn abrir(w: usize, h: usize, m: &[bool], kw: usize, kh: usize) -> Vec<bool> {
    dilatar(w, h, &encolher(w, h, m, kw, kh), kw, kh)
}

pub fn fechar(w: usize, h: usize, m: &[bool], kw: usize, kh: usize) -> Vec<bool> {
    encolher(w, h, &dilatar(w, h, m, kw, kh), kw, kh)
}

/// Contorno: máximo - mínimo em volta (3x3), o maior entre os canais.
pub fn gradiente(im: &Img) -> Cinza {
    let (w, h) = (im.w, im.h);
    let mut r = Cinza::nova(w, h, [0]);
    if w == 0 {
        return r;
    }
    r.d.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        let ls = im.linha(y.saturating_sub(1)).iter().zip(im.linha(y)).zip(im.linha((y + 1).min(h - 1)));
        let mm: Vec<([u8; 3], [u8; 3])> = ls
            .map(|((a, b), c)| {
                (std::array::from_fn(|k| a[k].min(b[k]).min(c[k])), std::array::from_fn(|k| a[k].max(b[k]).max(c[k])))
            })
            .collect();
        for (x, o) in o.iter_mut().enumerate() {
            let v = &mm[x.saturating_sub(1)..(x + 2).min(w)];
            o[0] = (0..3)
                .map(|k| v.iter().map(|p| p.1[k]).max().unwrap() - v.iter().map(|p| p.0[k]).min().unwrap())
                .max()
                .unwrap();
        }
    });
    r
}

/// Borda espelhada sem repetir o pixel da ponta (padrão do OpenCV nos filtros).
#[inline]
fn espelho(i: i32, n: usize) -> usize {
    let n = n as i32;
    if n == 1 {
        return 0;
    }
    (if i < 0 { -i } else if i >= n { 2 * n - 2 - i } else { i }) as usize
}

/// Borrão gaussiano 3x3 (1-2-1).
pub fn borrar3(m: &Cinza) -> Cinza {
    let (w, h) = (m.w, m.h);
    let mut r = Cinza::nova(w, h, [0]);
    for y in 0..h {
        let l = [m.linha(espelho(y as i32 - 1, h)), m.linha(y), m.linha(espelho(y as i32 + 1, h))];
        let col = |x: usize| l[0][x][0] as u32 + 2 * l[1][x][0] as u32 + l[2][x][0] as u32;
        for x in 0..w {
            let s = col(espelho(x as i32 - 1, w)) + 2 * col(x) + col(espelho(x as i32 + 1, w));
            r.d[y * w + x] = [((s + 8) >> 4) as u8];
        }
    }
    r
}

/// |variação horizontal| depois de um borrão 3x1; o maior entre os canais.
pub fn variacao_x(im: &Img) -> Vec<i32> {
    let (w, h) = (im.w, im.h);
    let mut r = vec![0; w * h];
    if w == 0 {
        return r;
    }
    r.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        let l = im.linha(y);
        let g: Vec<[i32; 3]> = (0..w)
            .map(|x| {
                let (a, b, c) = (l[espelho(x as i32 - 1, w)], l[x], l[espelho(x as i32 + 1, w)]);
                std::array::from_fn(|k| (a[k] as i32 + 2 * b[k] as i32 + c[k] as i32 + 2) >> 2)
            })
            .collect();
        for x in 1..w.saturating_sub(1) {
            o[x] = (0..3).map(|k| (g[x + 1][k] - g[x - 1][k]).abs()).max().unwrap();
        }
    });
    r
}

// ---------- mudar tamanho e girar ----------
/// Reduz pela média da área; se for aumentar, vira interpolação linear (igual ao INTER_AREA).
pub fn redimensionar<const C: usize>(im: &Mat<C>, w: usize, h: usize) -> Mat<C> {
    if im.w >= w && im.h >= h {
        return por_area(im, w, h).mapear_f();
    }
    let pesos = |n0: usize, n: usize| -> Vec<(usize, usize, f32)> {
        let (e, inv) = (n0 as f64 / n as f64, n as f64 / n0 as f64);
        (0..n)
            .map(|d| {
                let s = (d as f64 * e).floor();
                let f = (d as f64 + 1.0) - (s + 1.0) * inv;
                let f = if f <= 0.0 { 0.0 } else { f - f.floor() };
                let s = s as usize;
                if s + 1 >= n0 { (n0 - 1, n0 - 1, 0.0) } else { (s, s + 1, f as f32) }
            })
            .collect()
    };
    bilinear(im, w, h, &pesos(im.w, w), &pesos(im.h, h))
}

/// Interpolação linear comum (INTER_LINEAR).
pub fn ampliar<const C: usize>(im: &Mat<C>, w: usize, h: usize) -> Mat<C> {
    let pesos = |n0: usize, n: usize| -> Vec<(usize, usize, f32)> {
        let e = n0 as f64 / n as f64;
        (0..n)
            .map(|d| {
                let f = ((d as f64 + 0.5) * e - 0.5).clamp(0.0, (n0 - 1) as f64);
                (f as usize, (f as usize + 1).min(n0 - 1), f.fract() as f32)
            })
            .collect()
    };
    bilinear(im, w, h, &pesos(im.w, w), &pesos(im.h, h))
}

fn bilinear<const C: usize>(im: &Mat<C>, w: usize, h: usize, px: &[(usize, usize, f32)], py: &[(usize, usize, f32)]) -> Mat<C> {
    let mut r = Mat::nova(w, h, [0; C]);
    for (y, &(y0, y1, fy)) in py.iter().enumerate() {
        for (x, &(x0, x1, fx)) in px.iter().enumerate() {
            let (a, b, c, d) = (im.em(x0, y0), im.em(x1, y0), im.em(x0, y1), im.em(x1, y1));
            r.d[y * w + x] = std::array::from_fn(|k| {
                let s = a[k] as f32 + (b[k] as f32 - a[k] as f32) * fx;
                let i = c[k] as f32 + (d[k] as f32 - c[k] as f32) * fx;
                (s + (i - s) * fy + 0.5) as u8
            });
        }
    }
    r
}

/// Imagem reduzida ainda em ponto flutuante.
pub struct MatF<const C: usize> {
    pub w: usize,
    pub h: usize,
    pub d: Vec<[f32; C]>,
}

impl<const C: usize> MatF<C> {
    fn mapear_f(&self) -> Mat<C> {
        let d = self.d.iter().map(|p| p.map(|v| v.round_ties_even() as u8)).collect();
        Mat { w: self.w, h: self.h, d }
    }
}

fn por_area<const C: usize>(im: &Mat<C>, w: usize, h: usize) -> MatF<C> {
    let pesos = |n0: usize, n: usize| -> Vec<(usize, Vec<f32>)> {
        let e = n0 as f64 / n as f64;
        (0..n)
            .map(|d| {
                let (a, b) = (d as f64 * e, ((d + 1) as f64 * e).min(n0 as f64));
                let (i, f) = ((a + 1e-9).floor() as usize, ((b - 1e-9).ceil() as usize).min(n0));
                let v = (i..f).map(|s| ((b.min(s as f64 + 1.0) - a.max(s as f64)) / (b - a)) as f32).collect();
                (i, v)
            })
            .collect()
    };
    let (px, py) = (pesos(im.w, w), pesos(im.h, h));
    let mut r = MatF { w, h, d: vec![[0f32; C]; w * h] };
    if w == 0 {
        return r;
    }
    r.d.par_chunks_mut(w).zip(&py).for_each(|(o, (y0, vy))| {
        for (k, fy) in vy.iter().enumerate() {
            let l = im.linha(y0 + k);
            for (o, (x0, vx)) in o.iter_mut().zip(&px) {
                let mut s = [0f32; C];
                for (p, fx) in l[*x0..].iter().zip(vx) {
                    for c in 0..C {
                        s[c] += p[c] as f32 * fx;
                    }
                }
                for c in 0..C {
                    o[c] += s[c] * fy;
                }
            }
        }
    });
    r
}

pub fn matriz_rotacao(cx: f64, cy: f64, graus: f64) -> Afim {
    let (s, c) = graus.to_radians().sin_cos();
    [[c, s, (1.0 - c) * cx - s * cy], [-s, c, s * cx + (1.0 - c) * cy]]
}

pub fn inverter(m: &Afim) -> Afim {
    let [[a, b, c], [d, e, f]] = *m;
    let k = 1.0 / (a * e - b * d);
    let (a2, b2, d2, e2) = (e * k, -b * k, -d * k, a * k);
    [[a2, b2, -a2 * c - b2 * f], [d2, e2, -d2 * c - e2 * f]]
}

pub fn aplicar(m: &Afim, x: f64, y: f64) -> (f64, f64) {
    (m[0][0] * x + m[0][1] * y + m[0][2], m[1][0] * x + m[1][1] * y + m[1][2])
}

/// Transforma a imagem (interpolação linear). `fora`: cor de fora dela; None repete a borda.
pub fn transformar<const C: usize>(im: &Mat<C>, m: &Afim, w: usize, h: usize, fora: Option<[u8; C]>) -> Mat<C> {
    let inv = inverter(m).map(|l| l.map(|v| v as f32));
    let mut r = Mat::nova(w, h, [0; C]);
    let (mw, mh) = (im.w as i32, im.h as i32);
    let pega = |x: i32, y: i32| -> [u8; C] {
        match fora {
            Some(c) if x < 0 || y < 0 || x >= mw || y >= mh => c,
            _ => im.em(x.clamp(0, mw - 1) as usize, y.clamp(0, mh - 1) as usize),
        }
    };
    for y in 0..h {
        for x in 0..w {
            let sx = inv[0][0] * x as f32 + inv[0][1] * y as f32 + inv[0][2];
            let sy = inv[1][0] * x as f32 + inv[1][1] * y as f32 + inv[1][2];
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let (a, b, c, d) = (pega(x0, y0), pega(x0 + 1, y0), pega(x0, y0 + 1), pega(x0 + 1, y0 + 1));
            r.d[y * w + x] = std::array::from_fn(|k| {
                let s = a[k] as f32 + (b[k] as f32 - a[k] as f32) * fx;
                let i = c[k] as f32 + (d[k] as f32 - c[k] as f32) * fx;
                (s + (i - s) * fy).round_ties_even() as u8
            });
        }
    }
    r
}

/// Gira em volta do centro, mantendo o tamanho.
pub fn girar<const C: usize>(m: &Mat<C>, ang: f64) -> Mat<C> {
    if ang == 0.0 {
        return m.clone();
    }
    transformar(m, &matriz_rotacao(m.w as f64 / 2.0, m.h as f64 / 2.0, ang), m.w, m.h, None)
}

// ---------- procurar um molde ----------
/// Semelhança (-1 a 1) do molde em cada posição.
pub struct Mapa {
    pub w: usize,
    pub h: usize,
    pub d: Vec<f32>,
}

impl Mapa {
    /// (valor, x, y) do melhor lugar.
    pub fn maximo(&self) -> (f64, i32, i32) {
        let mut m = (f32::MIN, 0);
        for (i, v) in self.d.iter().enumerate() {
            if *v > m.0 {
                m = (*v, i);
            }
        }
        (m.0 as f64, (m.1 % self.w) as i32, (m.1 / self.w) as i32)
    }
}

/// O mesmo que matchTemplate com TM_CCOEFF_NORMED. O molde tem que caber na imagem.
pub fn casar_molde<const C: usize>(im: &Mat<C>, t: &Mat<C>) -> Mapa {
    let (w, h) = (im.w + 1 - t.w, im.h + 1 - t.h);
    let n = (t.w * t.h) as f64;
    let media: [f64; C] = std::array::from_fn(|k| t.d.iter().map(|p| p[k] as f64).sum::<f64>() / n);
    let var_t: f64 =
        (0..C).map(|k| t.d.iter().map(|p| (p[k] as f64 - media[k]).powi(2)).sum::<f64>()).sum();
    let norma_t = var_t.sqrt();
    // somas acumuladas: valor e valor² de qualquer janela em 4 contas
    let l = im.w + 1;
    let mut ac = vec![([0u32; C], 0u64); l * (im.h + 1)];
    for y in 0..im.h {
        let mut s = ([0u32; C], 0u64);
        for x in 0..im.w {
            let p = im.em(x, y);
            for k in 0..C {
                s.0[k] = s.0[k].wrapping_add(p[k] as u32);
                s.1 += (p[k] as u64) * p[k] as u64;
            }
            let c = ac[y * l + x + 1];
            ac[(y + 1) * l + x + 1] = (std::array::from_fn(|k| c.0[k].wrapping_add(s.0[k])), c.1 + s.1);
        }
    }
    let mut r = vec![0f32; w * h];
    r.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        let mut cruz = vec![0u32; w];
        for ty in 0..t.h {
            let li = im.linha(y + ty).as_flattened();
            let lt = t.linha(ty).as_flattened();
            for (x, c) in cruz.iter_mut().enumerate() {
                *c += li[x * C..x * C + lt.len()].iter().zip(lt).map(|(a, b)| *a as u32 * *b as u32).sum::<u32>();
            }
        }
        for (x, o) in o.iter_mut().enumerate() {
            let (a, b) = (ac[y * l + x], ac[y * l + x + t.w]);
            let (c, d) = (ac[(y + t.h) * l + x], ac[(y + t.h) * l + x + t.w]);
            let (mut num, mut m2) = (cruz[x] as f64, 0.0);
            for k in 0..C {
                let s = d.0[k].wrapping_sub(b.0[k]).wrapping_sub(c.0[k]).wrapping_add(a.0[k]) as f64;
                num -= s * media[k];
                m2 += s * s / n;
            }
            let var = ((d.1 + a.1 - b.1 - c.1) as f64 - m2).max(0.0);
            let den = var.sqrt() * norma_t;
            *o = if num.abs() < den {
                (num / den) as f32
            } else if num.abs() < den * 1.125 {
                num.signum() as f32
            } else {
                0.0
            };
        }
    });
    Mapa { w, h, d: r }
}

// ---------- desenhar ----------
fn misturar(p: &mut [u8; 3], cor: [u8; 3], a: f32) {
    for k in 0..3 {
        p[k] = (p[k] as f32 + (cor[k] as f32 - p[k] as f32) * a.clamp(0.0, 1.0)).round() as u8;
    }
}

impl Img {
    /// Pinta o que `cobre` disser (1 = tudo, 0 = nada) dentro do retângulo.
    fn cobrir(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, cor: [u8; 3], cobre: impl Fn(f32, f32) -> f32) {
        for y in y0.floor().max(0.0) as i32..=(y1.ceil() as i32).min(self.h as i32 - 1) {
            for x in x0.floor().max(0.0) as i32..=(x1.ceil() as i32).min(self.w as i32 - 1) {
                let a = cobre(x as f32, y as f32);
                if a > 0.0 {
                    misturar(&mut self.d[y as usize * self.w + x as usize], cor, a);
                }
            }
        }
    }

    pub fn disco(&mut self, cx: i32, cy: i32, r: i32, cor: [u8; 3]) {
        self.setor(cx, cy, r, 0.0, 360.0, cor);
    }

    /// Fatia de pizza, ângulos em graus no sentido do relógio.
    pub fn setor(&mut self, cx: i32, cy: i32, r: i32, a0: f32, a1: f32, cor: [u8; 3]) {
        let (cx, cy, r) = (cx as f32, cy as f32, r as f32);
        self.cobrir(cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0, cor, |x, y| {
            let g = (y - cy).atan2(x - cx).to_degrees().rem_euclid(360.0);
            if g < a0 || g > a1 { 0.0 } else { r + 0.5 - (x - cx).hypot(y - cy) }
        });
    }

    pub fn anel(&mut self, cx: i32, cy: i32, r: i32, esp: i32, cor: [u8; 3]) {
        let (cx, cy, r, e) = (cx as f32, cy as f32, r as f32, esp as f32 / 2.0);
        let f = r + e + 1.0;
        self.cobrir(cx - f, cy - f, cx + f, cy + f, cor, |x, y| e + 0.5 - ((x - cx).hypot(y - cy) - r).abs());
    }

    pub fn risco(&mut self, a: (i32, i32), b: (i32, i32), esp: i32, cor: [u8; 3]) {
        let (ax, ay, bx, by, e) = (a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32, esp as f32 / 2.0);
        let (dx, dy) = (bx - ax, by - ay);
        let l2 = (dx * dx + dy * dy).max(1e-6);
        let f = e + 1.0;
        self.cobrir(ax.min(bx) - f, ay.min(by) - f, ax.max(bx) + f, ay.max(by) + f, cor, |x, y| {
            let t = (((x - ax) * dx + (y - ay) * dy) / l2).clamp(0.0, 1.0);
            e + 0.5 - (x - ax - t * dx).hypot(y - ay - t * dy)
        });
    }

    pub fn seta(&mut self, a: (i32, i32), b: (i32, i32), esp: i32, cor: [u8; 3]) {
        self.risco(a, b, esp, cor);
        let (dx, dy) = ((a.0 - b.0) as f32 * 0.5, (a.1 - b.1) as f32 * 0.5);
        for g in [45f32, -45.0] {
            let (s, c) = g.to_radians().sin_cos();
            let p = (b.0 + (dx * c - dy * s).round() as i32, b.1 + (dx * s + dy * c).round() as i32);
            self.risco(b, p, esp, cor);
        }
    }

    /// Só o contorno.
    pub fn moldura(&mut self, r: Ret, esp: i32, cor: [u8; 3]) {
        let [x, y, w, h] = r;
        for (a, b) in [((x, y), (x + w, y)), ((x, y + h), (x + w, y + h)), ((x, y), (x, y + h)), ((x + w, y), (x + w, y + h))] {
            self.risco(a, b, esp, cor);
        }
    }

    /// Texto com a base da linha em (x, y). `negrito` engrossa o traço, em pixels.
    pub fn texto(&mut self, t: &str, x: i32, y: i32, tam: f32, negrito: f32, cor: [u8; 3]) {
        let f = fonte().as_scaled(PxScale::from(tam));
        let mut cx = x as f32;
        for ch in t.chars() {
            let id = f.glyph_id(ch);
            let voltas: &[(f32, f32)] =
                if negrito > 0.0 { &[(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] } else { &[(0.0, 0.0)] };
            for (ox, oy) in voltas {
                let g = id.with_scale_and_position(tam, ab_glyph::point(cx + ox * negrito, y as f32 + oy * negrito));
                if let Some(o) = f.outline_glyph(g) {
                    let b = o.px_bounds();
                    o.draw(|gx, gy, a| {
                        let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                        if px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h {
                            misturar(&mut self.d[py as usize * self.w + px as usize], cor, a);
                        }
                    });
                }
            }
            cx += f.h_advance(id);
        }
    }
}

fn fonte() -> &'static FontRef<'static> {
    static F: OnceLock<FontRef<'static>> = OnceLock::new();
    F.get_or_init(|| FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).expect("fonte embutida"))
}

/// Largura do texto e altura de um algarismo, em pixels.
pub fn medir_texto(t: &str, tam: f32) -> (f32, f32) {
    let f = fonte().as_scaled(PxScale::from(tam));
    let w = t.chars().map(|c| f.h_advance(f.glyph_id(c))).sum();
    let h = f.outline_glyph(f.glyph_id('8').with_scale(tam)).map_or(tam * 0.7, |o| o.px_bounds().height());
    (w, h)
}
