//! Lê as cartas da imagem usando moldes recortados do próprio jogo (modo com calibração manual).
//!
//! Truque: o canal mínimo (min de R,G,B) deixa o branco claro e QUALQUER cor viva
//! escura. Assim um '7' vira a mesma imagem no vermelho, amarelo, verde ou azul, e
//! bastam 15 moldes em vez de 54. A cor é lida separado, pelo matiz (HSV).
use std::path::PathBuf;

use rayon::prelude::*;
use serde_json::{json, Value};

use crate::imagem::*;
use crate::leitor::{NaMao, Ponto};
use crate::motor::*;
use crate::olho::primeiro_maior;
use crate::util::{carimbo, pasta};

const ANG_MAO: [f64; 7] = [0.0, -6.0, 6.0, -12.0, 12.0, -18.0, 18.0];

pub fn mascara(im: &Img) -> Cinza {
    borrar3(&im.minimo())
}

/// Cor UNO dominante (0-3) ou None se não tem ou se está misturado.
pub fn cor_de(im: &Img, dominio: f64) -> Option<u8> {
    let (mut q, mut n) = ([0usize; 4], 0usize);
    for p in &im.d {
        let [h, s, v] = hsv(*p);
        if s > 95 && v > 75 {
            n += 1;
            match h {
                0..=10 | 166..=255 => q[0] += 1,
                15..=37 => q[1] += 1,
                38..=87 => q[2] += 1,
                88..=131 => q[3] += 1,
                _ => {}
            }
        }
    }
    if im.vazia() || (n as f64) < 0.12 * im.d.len() as f64 {
        return None;
    }
    let i = primeiro_maior(&q);
    (q[i] as f64 >= dominio * q.iter().sum::<usize>().max(1) as f64).then_some(i as u8)
}

/// Um jogo calibrado: perfis/<nome>/perfil.json + moldes em png.
pub struct Perfil {
    pub dir: PathBuf,
    pub d: Value,
}

impl Perfil {
    pub fn novo(nome: &str) -> Self {
        let dir = pasta().join("perfis").join(nome);
        let mut d = json!({
            "modo": "pc", "adversarios": 1, "regioes": {}, "pontos": {}, "tempo_pensar": 1.5,
            "limiar_mao": 0.78, "limiar_mesa": 0.72, "mais4_livre": false,
            "pausa_apos_jogar": 1.2, "pausa_seletor": 0.8, "uno": "ambos"
        });
        let lido = std::fs::read_to_string(dir.join("perfil.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
        if let Some(Value::Object(o)) = lido {
            d.as_object_mut().unwrap().extend(o);
        }
        Perfil { dir, d }
    }

    pub fn salvar(&self) -> Result<(), String> {
        let t = serde_json::to_string_pretty(&self.d).unwrap();
        std::fs::create_dir_all(&self.dir)
            .and_then(|_| std::fs::write(self.dir.join("perfil.json"), t))
            .map_err(|e| format!("não consegui salvar o perfil: {e}"))
    }

    pub fn num(&self, k: &str) -> f64 {
        self.d[k].as_f64().unwrap_or(0.0)
    }

    pub fn adversarios(&self) -> usize {
        (self.num("adversarios") as usize).clamp(1, 9)
    }

    pub fn reg(&self, k: &str) -> Option<Ret> {
        let v = self.d["regioes"].get(k)?;
        let mut r = [0; 4];
        for (i, x) in r.iter_mut().enumerate() {
            *x = v.get(i)?.as_f64()? as i32;
        }
        Some(r)
    }

    pub fn ponto(&self, k: &str) -> Option<Ponto> {
        let v = self.d["pontos"].get(k)?;
        Some((v.get(0)?.as_f64()? as i32, v.get(1)?.as_f64()? as i32))
    }

    /// [(rótulo, [imagem, ...])] de perfis/<nome>/<tipo>/<rótulo>__N.png
    pub fn moldes(&self, tipo: &str) -> Vec<(String, Vec<Img>)> {
        let mut fs: Vec<PathBuf> =
            std::fs::read_dir(self.dir.join(tipo)).into_iter().flatten().flatten().map(|f| f.path()).collect();
        fs.sort();
        let mut r: Vec<(String, Vec<Img>)> = Vec::new();
        for f in fs {
            let Some((rot, n)) = f.file_name().and_then(|n| n.to_str()?.strip_suffix(".png")?.rsplit_once("__")) else {
                continue;
            };
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Some(im) = ler_img(&f) else { continue };
            match r.iter_mut().find(|x| x.0 == rot) {
                Some(x) => x.1.push(im),
                None => r.push((rot.to_string(), vec![im])),
            }
        }
        r
    }

    pub fn add_molde(&self, tipo: &str, rotulo: &str, im: &Img) -> Result<(), String> {
        let p = self.dir.join(tipo);
        std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        let livre = (0..).map(|n| p.join(format!("{rotulo}__{n}.png"))).find(|f| !f.exists()).unwrap();
        gravar_img(&livre, im)
    }
}

fn miolo(im: &Img, f: f64) -> Img {
    let (dx, dy) = ((im.w as f64 * f) as i32, (im.h as f64 * f) as i32);
    im.faixa(dx, dy, im.w as i32 - dx, im.h as i32 - dy)
}

fn casar<const C: usize>(alvo: &Mat<C>, molde: &Mat<C>) -> Option<Mapa> {
    if molde.vazia() || molde.h > alvo.h || molde.w > alvo.w || molde.desvio() < 6.0 {
        return None;
    }
    Some(casar_molde(alvo, molde))
}

struct MoldeMao {
    s: u8,
    m: Cinza,
    /// A roda do coringa some na máscara, então ele é procurado em cores.
    cores: Option<Img>,
}

pub struct LeituraMesa {
    pub s: Option<u8>,
    pub cor: Option<u8>,
    pub conf: f64,
}

pub struct Visao {
    mao: Vec<MoldeMao>,
    mao_puro: Vec<(u8, Cinza)>,
    mesa: Vec<(u8, Cinza)>,
    cont: Vec<(usize, Cinza)>,
    popups: Vec<Cinza>,
    turno: Vec<(String, Vec<Img>)>,
}

impl Visao {
    pub fn nova(p: &Perfil) -> Self {
        let simbolos = |tipo: &str| -> Vec<(u8, Img)> {
            p.moldes(tipo)
                .into_iter()
                .filter_map(|(s, l)| indice_simbolo(&s).map(|s| (s, l)))
                .flat_map(|(s, l)| l.into_iter().map(move |i| (s, i)))
                .collect()
        };
        let puros = simbolos("mao");
        let mao = puros
            .iter()
            .flat_map(|(s, im)| {
                let m = mascara(im);
                ANG_MAO.map(|a| MoldeMao { s: *s, m: girar(&m, a), cores: (*s >= S_CORINGA).then(|| girar(im, a)) })
            })
            .collect();
        Visao {
            mao,
            mao_puro: puros.iter().map(|(s, im)| (*s, mascara(im))).collect(),
            mesa: simbolos("mesa").iter().map(|(s, im)| (*s, mascara(&miolo(im, 0.14)))).collect(),
            cont: p
                .moldes("contador")
                .iter()
                .filter_map(|(s, l)| s.parse().ok().map(|n: usize| (n, l)))
                .flat_map(|(n, l)| l.iter().map(move |im| (n, mascara(&miolo(im, 0.1)))))
                .collect(),
            popups: p.moldes("popup").iter().flat_map(|(_, l)| l.iter().map(Img::cinza)).collect(),
            turno: p.moldes("turno"),
        }
    }

    // ---------- mão ----------
    /// Cartas da esquerda pra direita, em pixels da tela.
    pub fn ler_mao(&self, p: &Perfil, tela: &Img) -> Vec<NaMao> {
        struct Cand {
            v: f32,
            s: u8,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
        }
        let Some(r) = p.reg("mao") else { return vec![] };
        let (r, im) = ([r[0].max(0), r[1].max(0), r[2], r[3]], tela.recorte(r));
        let m = mascara(&im);
        let lim = p.num("limiar_mao") as f32;
        let mut cand: Vec<Cand> = self
            .mao
            .par_iter()
            .flat_map_iter(|t| {
                let q = match &t.cores {
                    Some(o) => casar(&im, o),
                    None => casar(&m, &t.m),
                };
                let mut achou = Vec::new();
                let Some(q) = q else { return achou };
                for y in 0..q.h {
                    for x in 0..q.w {
                        let v = q.d[y * q.w + x];
                        // só picos locais
                        let pico = v >= lim
                            && (y.saturating_sub(2)..(y + 3).min(q.h))
                                .all(|b| q.d[b * q.w + x.saturating_sub(2)..b * q.w + (x + 3).min(q.w)].iter().all(|o| *o <= v));
                        let (x, y, w, h) = (x as i32, y as i32, t.m.w as i32, t.m.h as i32);
                        // coringa é sempre igual: confere as cores também
                        if pico && t.cores.as_ref().is_none_or(|o| dif_media(&im.recorte([x, y, w, h]), o) <= 30.0) {
                            achou.push(Cand { v, s: t.s, x, y, w, h });
                        }
                    }
                }
                achou
            })
            .collect();
        cand.sort_by(|a, b| b.v.total_cmp(&a.v));
        let mut ok: Vec<Cand> = Vec::new();
        for c in cand {
            let perto = |a: i32, ta: i32, b: i32, tb: i32| {
                ((a as f64 + ta as f64 / 2.0) - (b as f64 + tb as f64 / 2.0)).abs() <= 0.6 * ta.min(tb) as f64
            };
            if !ok.iter().any(|o| perto(c.x, c.w, o.x, o.w) && perto(c.y, c.h, o.y, o.h)) {
                ok.push(c);
            }
        }
        let mut saida: Vec<NaMao> = ok
            .iter()
            .filter_map(|c| {
                // símbolo sem cor UNO: não é carta
                let cor = if c.s >= S_CORINGA { 0 } else { cor_de(&im.recorte([c.x, c.y, c.w, c.h]), 0.6)? };
                Some(NaMao { c: carta_com(c.s, cor), x: r[0] + c.x + c.w / 2, y: r[1] + c.y + c.h / 2, p: c.v as f64 })
            })
            .collect();
        saida.sort_by_key(|c| c.x);
        saida
    }

    // ---------- mesa ----------
    pub fn ler_mesa(&self, p: &Perfil, tela: &Img) -> LeituraMesa {
        let im = p.reg("mesa").map(|r| tela.recorte(r)).unwrap_or_default();
        let m = mascara(&im);
        let maior = |v: Vec<(f64, u8)>| v.into_iter().fold((0.0, None), |a: (f64, Option<u8>), b| if b.0 > a.0 { (b.0, Some(b.1)) } else { a });
        let mut melhor = maior(
            (-9..=9)
                .into_par_iter()
                .flat_map_iter(|a| {
                    let g = girar(&m, a as f64 * 5.0);
                    self.mesa.iter().filter_map(move |(s, t)| casar(&g, t).map(|r| (r.maximo().0, *s))).collect::<Vec<_>>()
                })
                .collect(),
        );
        let lim = p.num("limiar_mesa");
        if melhor.0 < lim {
            // sem molde da mesa: tenta com os da mão
            let v: Vec<(f64, u8)> = [1.0, 1.3, 1.7, 2.2, 2.8]
                .into_par_iter()
                .flat_map_iter(|e: f64| {
                    let t = move |n: usize| (n as f64 * e).round() as usize;
                    let m = &m;
                    self.mao_puro.iter().filter_map(move |(s, i)| casar(m, &ampliar(i, t(i.w), t(i.h))).map(|r| (r.maximo().0, *s)))
                })
                .collect();
            let outro = maior(v);
            if outro.0 > melhor.0 {
                melhor = outro;
            }
        }
        let s = melhor.1.filter(|_| melhor.0 >= lim);
        let dominio = if s.is_none_or(|s| s >= S_CORINGA) { 0.75 } else { 0.5 };
        let cor = p.reg("cor_ativa").and_then(|r| cor_de(&tela.recorte(r), 0.6)).or_else(|| cor_de(&im, dominio));
        LeituraMesa { s, cor, conf: melhor.0 }
    }

    // ---------- resto ----------
    pub fn minha_vez(&self, p: &Perfil, tela: &Img) -> bool {
        let Some(at) = p.reg("turno").map(|r| tela.recorte(r)).filter(|i| !i.vazia()) else { return true };
        let at = redimensionar(&at, 48, 48);
        let dist = |tipo: &str| {
            let l = self.turno.iter().filter(|t| t.0 == tipo).flat_map(|t| &t.1);
            l.map(|i| dif_media(&at, &redimensionar(i, 48, 48))).fold(1e9, f64::min)
        };
        dist("meu") < dist("outro")
    }

    pub fn contadores(&self, p: &Perfil, tela: &Img) -> Vec<Option<usize>> {
        (0..p.adversarios())
            .map(|i| {
                let g = mascara(&tela.recorte(p.reg(&format!("contador{i}"))?));
                let v = self.cont.iter().filter_map(|(n, t)| casar(&g, t).map(|r| (r.maximo().0, *n)));
                v.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|m| m.0 > 0.88).map(|m| m.1)
            })
            .collect()
    }

    pub fn achar_popup(&self, tela: &Img) -> Option<Ponto> {
        if self.popups.is_empty() {
            return None;
        }
        let g = tela.cinza();
        self.popups.iter().find_map(|t| {
            let (v, x, y) = casar(&g, t)?.maximo();
            (v > 0.9).then_some((x + t.w as i32 / 2, y + t.h as i32 / 2))
        })
    }

    /// Salva o recorte que não reconheceu, pra rotular depois.
    pub fn guardar_duvida(&self, p: &Perfil, tipo: &str, tela: &Img, regiao: Ret) {
        let dir = p.dir.join("duvidas").join(tipo);
        let _ = std::fs::create_dir_all(&dir);
        let im = tela.recorte(regiao);
        if im.vazia() {
            return;
        }
        let fs: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).collect();
        let repetida = fs.iter().filter_map(|f| ler_img(f)).any(|o| o.mesma_forma(&im) && dif_media(&o, &im) < 6.0);
        if !repetida && fs.len() < 60 {
            let _ = gravar_img(&dir.join(format!("{}.png", carimbo())), &im);
        }
    }
}
