//! Teste de ponta a ponta contra um UNO de mentira.
//! uso: teste_jogo_falso [partidas]          modo com calibração manual (várias partidas ao mesmo tempo)
//!      teste_jogo_falso auto [partidas]     modo automático
//!      teste_jogo_falso janela [jogadores]  abre o jogo numa janela, pra jogar ou pôr o bot de verdade em cima
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use eframe::egui;
use uno::auto::BotAuto;
use uno::bot::Bot;
use uno::jogo_falso::*;
use uno::leitor::Leitor;
use uno::motor::*;
use uno::painel::Estado;
use uno::tela::Modo;
use uno::util::agora;

#[derive(Default)]
struct Placar {
    texto: String,
    lidas: u32,
    erradas: u32,
    recusas: u32,
    travou: u32,
    venceu: u32,
}

fn partida(k: usize, auto: bool) -> Placar {
    let n = if auto { 2 + k % 2 } else { 2 + k % 3 };
    let j = Rc::new(RefCell::new(JogoFalso::novo(n, k as u64)));
    let mut r = Placar::default();
    let mut manual = (!auto).then(|| {
        let mut b = Bot::novo(perfil(n, k).expect("perfil de teste"), Box::new(Ligado(j.clone())), false);
        b.mudo = true;
        b
    });
    let falante = std::env::var_os("UNO_FALA").is_some();
    let est = Arc::new(if falante { Estado::default() } else { Estado::quieto() });
    let mut autom = auto.then(|| BotAuto::novo(Box::new(Ligado(j.clone())), n - 1, false, Modo::Adb, est, None));
    let mut l = Leitor::default();
    let fim = agora() + if auto { 240.0 } else { 150.0 };
    while j.borrow().p.vencedor.is_none() && agora() < fim {
        let minha = j.borrow().p.vez == 0 && j.borrow().sel.is_none();
        if minha {
            let im = j.borrow_mut().desenhar();
            let (mut certo, topo, cor) = {
                let j = j.borrow();
                (j.p.maos[0].clone(), *j.p.descarte.last().unwrap(), j.p.cor)
            };
            certo.sort_unstable();
            let (mut viu, s, c) = if let Some(b) = &manual {
                let m = b.v.ler_mesa(&b.p, &im);
                (b.v.ler_mao(&b.p, &im).iter().map(|c| c.c).collect(), m.s, m.cor)
            } else {
                match l.ler(&im) {
                    Some(e) => (e.cartas(), e.mesa.map(|m| m.s), e.cor),
                    None => (vec![], None, None),
                }
            };
            viu.sort_unstable();
            r.lidas += 1;
            if viu != certo || s != Some(simbolo_de(topo)) || c != Some(cor) {
                r.erradas += 1;
                r.texto += &format!("  leitura errada: vi {} | era {} | mesa {:?} {:?} era {} {cor}\n", nomes(&viu), nomes(&certo),
                                    s.map(|s| SIMBOLOS[s as usize]), c, nome(topo));
            }
        }
        match (&mut manual, &mut autom) {
            (Some(b), _) => b.passo().expect("o jogo falso não falha"),
            (_, Some(b)) => drop(b.passo().expect("o jogo falso não falha")),
            _ => unreachable!(),
        }
    }
    if let Some(b) = manual {
        let _ = std::fs::remove_dir_all(&b.p.dir);
    }
    let j = j.borrow();
    r.recusas = j.recusas;
    r.travou = j.p.vencedor.is_none() as u32;
    r.venceu = (j.p.vencedor == Some(0)) as u32;
    let v = j.p.vencedor.map_or("ninguém (tempo esgotado)".into(), |v| v.to_string());
    r.texto += &format!("partida {}: {n} jogadores, vencedor {v}, {} cartas jogadas pelo bot, {} recusas", k + 1, j.jogadas, j.recusas);
    r
}

struct Janela {
    j: JogoFalso,
    tex: Option<egui::TextureHandle>,
    n: usize,
    k: u64,
    acabou: f64,
}

impl eframe::App for Janela {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ppp = ui.ctx().pixels_per_point();
        let im = self.j.desenhar();
        let tam = egui::vec2(im.w as f32, im.h as f32) / ppp;
        self.tex = Some(uno::janela::textura(ui.ctx(), &im));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let r = ui.add(egui::Image::new((self.tex.as_ref().unwrap().id(), tam)).sense(egui::Sense::click()));
            if let (true, Some(p)) = (r.clicked(), r.interact_pointer_pos()) {
                let p = (p - r.rect.min) * ppp;
                self.j.clique(p.x as i32, p.y as i32);
            }
        });
        match self.j.p.vencedor {
            Some(v) if self.acabou == 0.0 => {
                println!("partida {}: vencedor {v}, {} cartas jogadas, {} recusas", self.k + 1, self.j.jogadas, self.j.recusas);
                self.acabou = agora();
            }
            Some(_) if agora() - self.acabou > 3.0 => {
                self.k += 1;
                (self.j, self.acabou) = (JogoFalso::novo(self.n, self.k), 0.0);
            }
            _ => {}
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, p: usize| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(p);
    if a.first().is_some_and(|x| x == "janela") {
        let n = num(1, 2).clamp(2, 5);
        let v = egui::ViewportBuilder::default().with_title("UNO de mentira").with_inner_size([1280.0, 720.0])
            .with_position([100.0, 300.0]).with_decorations(false).with_resizable(false);
        let app = Janela { j: JogoFalso::novo(n, 0), tex: None, n, k: 0, acabou: 0.0 };
        if let Err(e) = eframe::run_native("UNO de mentira", uno::janela::opcoes(v), Box::new(|_| Ok(Box::new(app)))) {
            println!("não consegui abrir a janela: {e}");
        }
        return;
    }
    let auto = a.first().is_some_and(|x| x == "auto");
    let total = num(auto as usize, 6);
    // o bot passa quase todo o tempo esperando animação, então dá pra jogar várias ao mesmo tempo
    let prox = AtomicUsize::new(0);
    let mut ps: Vec<(usize, Placar)> = std::thread::scope(|s| {
        let ts: Vec<_> = (0..6)
            .map(|_| {
                s.spawn(|| {
                    let pega = || Some(prox.fetch_add(1, Ordering::Relaxed)).filter(|k| *k < total);
                    std::iter::from_fn(pega).map(|k| (k, partida(k, auto))).collect::<Vec<_>>()
                })
            })
            .collect();
        ts.into_iter().flat_map(|t| t.join().expect("a partida quebrou")).collect()
    });
    ps.sort_by_key(|p| p.0);
    let ps: Vec<Placar> = ps.into_iter().map(|p| p.1).collect();
    ps.iter().for_each(|p| println!("{}", p.texto));
    let s = |f: fn(&Placar) -> u32| ps.iter().map(f).sum::<u32>();
    println!("\nleituras certas: {}/{} | cliques recusados: {} | travadas: {} | vitórias: {}/{total}",
             s(|p| p.lidas) - s(|p| p.erradas), s(|p| p.lidas), s(|p| p.recusas), s(|p| p.travou), s(|p| p.venceu));
}
