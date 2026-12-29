//! Roda as redes neurais pequenas do bot (.onnx) sem biblioteca nenhuma: só as peças que elas usam
//! (Conv, Relu, MaxPool, Flatten e Gemm).
use rayon::prelude::*;

enum Camada {
    /// pesos em [saída da vizinhança][canais de saída], prontos pra vetorizar
    Conv { ent: usize, sai: usize, k: usize, passo: usize, margem: usize, w: Vec<f32>, b: Vec<f32> },
    Relu,
    MaxPool,
    Flatten,
    Densa { ent: usize, sai: usize, w: Vec<f32>, b: Vec<f32> },
}

pub struct Rede {
    camadas: Vec<Camada>,
}

// ---------- leitor de protobuf (o formato do .onnx) ----------
enum Campo<'a> {
    Num(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut r = 0u64;
    for i in 0..10 {
        let (v, resto) = b.split_first()?;
        *b = resto;
        r |= ((v & 0x7f) as u64) << (7 * i);
        if v & 0x80 == 0 {
            return Some(r);
        }
    }
    None
}

fn campos(mut b: &[u8]) -> Option<Vec<(u64, Campo<'_>)>> {
    let mut r = Vec::new();
    while !b.is_empty() {
        let t = varint(&mut b)?;
        let mut pega = |n: usize| {
            let (a, resto) = b.split_at_checked(n)?;
            b = resto;
            Some(a)
        };
        let c = match t & 7 {
            1 => Campo::Bytes(pega(8)?),
            5 => Campo::Bytes(pega(4)?),
            0 => Campo::Num(varint(&mut b)?),
            2 => {
                let n = varint(&mut b)? as usize;
                let (a, resto) = b.split_at_checked(n)?;
                b = resto;
                Campo::Bytes(a)
            }
            _ => return None,
        };
        r.push((t >> 3, c));
    }
    Some(r)
}

/// Lista de inteiros, empacotada ou não.
fn inteiros(cs: &[(u64, Campo)], id: u64) -> Option<Vec<usize>> {
    let mut r = Vec::new();
    for (i, c) in cs {
        match c {
            _ if *i != id => {}
            Campo::Num(v) => r.push(*v as usize),
            Campo::Bytes(b) => {
                let mut b = *b;
                while !b.is_empty() {
                    r.push(varint(&mut b)? as usize);
                }
            }
        }
    }
    Some(r)
}

fn textos(cs: &[(u64, Campo)], id: u64) -> Vec<String> {
    cs.iter()
        .filter_map(|(i, c)| match c {
            Campo::Bytes(b) if *i == id => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        })
        .collect()
}

struct Tensor {
    nome: String,
    dims: Vec<usize>,
    v: Vec<f32>,
}

fn tensor(b: &[u8]) -> Option<Tensor> {
    let cs = campos(b)?;
    let mut v = Vec::new();
    for (i, c) in &cs {
        if let (4 | 9, Campo::Bytes(b)) = (i, c) {
            v.extend(b.chunks_exact(4).map(|x| f32::from_le_bytes(x.try_into().unwrap())));
        }
    }
    let dims = inteiros(&cs, 1)?;
    (v.len() == dims.iter().product::<usize>())
        .then(|| Tensor { nome: textos(&cs, 8).pop().unwrap_or_default(), dims, v })
}

impl Rede {
    pub fn ler(onnx: &[u8]) -> Result<Rede, String> {
        Self::montar(onnx).unwrap_or_else(|| Err("arquivo .onnx estragado".into()))
    }

    fn montar(onnx: &[u8]) -> Option<Result<Rede, String>> {
        let modelo = campos(onnx)?;
        let grafo = modelo.iter().find_map(|(i, c)| match c {
            Campo::Bytes(b) if *i == 7 => Some(*b),
            _ => None,
        })?;
        let grafo = campos(grafo)?;
        let sub = |id: u64| {
            grafo.iter().filter_map(move |(i, c)| match c {
                Campo::Bytes(b) if *i == id => Some(*b),
                _ => None,
            })
        };
        let pesos: Vec<Tensor> = sub(5).map(tensor).collect::<Option<_>>()?;
        let mut camadas = Vec::new();
        for n in sub(1) {
            let cs = campos(n)?;
            let entradas = textos(&cs, 1);
            let peso = |i: usize| pesos.iter().find(|t| Some(&t.nome) == entradas.get(i));
            let mut atr = std::collections::HashMap::new();
            for (i, c) in &cs {
                if let (5, Campo::Bytes(b)) = (i, c) {
                    let a = campos(b)?;
                    let mut v = inteiros(&a, 8)?;
                    v.extend(inteiros(&a, 3)?);
                    atr.insert(textos(&a, 1).pop()?, v);
                }
            }
            let um = |k: &str, p: usize| atr.get(k).and_then(|v| v.first().copied()).unwrap_or(p);
            camadas.push(match textos(&cs, 4).pop()?.as_str() {
                "Conv" => {
                    let (w, b) = (peso(1)?, peso(2)?);
                    let [sai, ent, k, _] = w.dims[..] else { return None };
                    if um("group", 1) != 1 || um("dilations", 1) != 1 {
                        return Some(Err("convolução de um tipo que não conheço".into()));
                    }
                    let mut t = vec![0.0; w.v.len()];
                    for o in 0..sai {
                        for e in 0..ent {
                            for p in 0..k * k {
                                t[(p * ent + e) * sai + o] = w.v[(o * ent + e) * k * k + p];
                            }
                        }
                    }
                    Camada::Conv { ent, sai, k, passo: um("strides", 1), margem: um("pads", 0), w: t, b: b.v.clone() }
                }
                "Gemm" => {
                    let (w, b) = (peso(1)?, peso(2)?);
                    let [sai, ent] = w.dims[..] else { return None };
                    if um("transB", 0) != 1 {
                        return Some(Err("camada densa de um tipo que não conheço".into()));
                    }
                    let mut t = vec![0.0; w.v.len()];
                    for o in 0..sai {
                        for e in 0..ent {
                            t[e * sai + o] = w.v[o * ent + e];
                        }
                    }
                    Camada::Densa { ent, sai, w: t, b: b.v.clone() }
                }
                "Relu" => Camada::Relu,
                "MaxPool" => Camada::MaxPool,
                "Flatten" => Camada::Flatten,
                x => return Some(Err(format!("a rede usa {x}, que não conheço"))),
            });
        }
        Some(Ok(Rede { camadas }))
    }

    /// Uma saída por entrada. Cada entrada tem altura*largura*canais valores, com os canais juntos.
    pub fn rodar(&self, xs: &[Vec<f32>], w: usize, h: usize, c: usize) -> Vec<Vec<f32>> {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            // SAFETY: o processador tem as instruções pedidas, acabei de conferir
            return xs.par_iter().map(|x| unsafe { self.um_avx(x, w, h, c) }).collect();
        }
        xs.par_iter().map(|x| self.um(x, w, h, c)).collect()
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn um_avx(&self, x: &[f32], w: usize, h: usize, c: usize) -> Vec<f32> {
        self.um(x, w, h, c)
    }

    #[inline(always)]
    fn um(&self, x: &[f32], mut w: usize, mut h: usize, mut c: usize) -> Vec<f32> {
        let mut x = x.to_vec();
        for cam in &self.camadas {
            match cam {
                Camada::Conv { ent, sai, k, passo, margem, w: pesos, b } => {
                    assert_eq!(*ent, c, "canais não batem");
                    let (nw, nh) = ((w + 2 * margem - k) / passo + 1, (h + 2 * margem - k) / passo + 1);
                    let mut r = vec![0.0; nw * nh * sai];
                    for (i, o) in r.chunks_exact_mut(*sai).enumerate() {
                        let (oy, ox) = (i / nw * passo, i % nw * passo);
                        o.copy_from_slice(b);
                        for ky in 0..*k {
                            let Some(y) = (oy + ky).checked_sub(*margem).filter(|y| *y < h) else { continue };
                            for kx in 0..*k {
                                let Some(px) = (ox + kx).checked_sub(*margem).filter(|p| *p < w) else { continue };
                                let e = &x[(y * w + px) * c..][..c];
                                let p = &pesos[(ky * k + kx) * c * sai..][..c * sai];
                                somar(o, e, p);
                            }
                        }
                    }
                    (x, w, h, c) = (r, nw, nh, *sai);
                }
                Camada::Relu => x.iter_mut().for_each(|v| *v = v.max(0.0)),
                Camada::MaxPool => {
                    let (nw, nh) = (w / 2, h / 2);
                    let mut r = Vec::with_capacity(nw * nh * c);
                    for y in 0..nh {
                        for px in 0..nw {
                            for k in 0..c {
                                let v = |dx: usize, dy: usize| x[((2 * y + dy) * w + 2 * px + dx) * c + k];
                                r.push(v(0, 0).max(v(1, 0)).max(v(0, 1)).max(v(1, 1)));
                            }
                        }
                    }
                    (x, w, h) = (r, nw, nh);
                }
                Camada::Flatten => {
                    // a rede foi treinada com um canal depois do outro
                    let mut r = Vec::with_capacity(x.len());
                    for k in 0..c {
                        r.extend(x.iter().skip(k).step_by(c));
                    }
                    (x, w, h, c) = (r, 1, 1, w * h * c);
                }
                Camada::Densa { ent, sai, w: pesos, b } => {
                    assert_eq!(*ent, x.len(), "entrada não bate");
                    let mut r = b.clone();
                    somar(&mut r, &x, pesos);
                    (x, c) = (r, *sai);
                }
            }
        }
        x
    }
}

/// saída += entrada x pesos. Depois do Relu muita entrada é zero: pula.
#[inline(always)]
fn somar(o: &mut [f32], e: &[f32], pesos: &[f32]) {
    for (v, p) in e.iter().zip(pesos.chunks_exact(o.len())) {
        if *v != 0.0 {
            for (o, p) in o.iter_mut().zip(p) {
                *o += v * p;
            }
        }
    }
}
