//! Painel ao vivo: uma janela com cara de terminal, sempre por cima, mostrando o que o bot vê e pensa.
//!
//! Três threads:
//!   principal  -> desenha esta janela
//!   bot        -> olha a tela e joga
//!   pensador   -> faz a simulação e vai contando o quanto já pensou
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, FontId, RichText};

use crate::cerebro::{descrever, Op};
use crate::imagem::Img;
use crate::janela::{self, Janela, Pedido};
use crate::util::*;

/// Um quadro em volta de uma carta, em pixels da tela.
#[derive(Clone, Debug, PartialEq)]
pub struct Quadro {
    pub r: [i32; 4],
    pub texto: String,
    pub melhor: bool,
}

/// O que o bot conta pro painel.
#[derive(Clone, Default)]
pub struct Dados {
    pub fase: String,
    pub desde: f64,
    /// (rótulo, texto) do que ele está vendo
    pub linhas: Vec<(&'static str, String)>,
    /// (chance, opção, ainda na disputa)
    pub opcoes: Vec<(Option<f64>, Op, bool)>,
    pub sims: u64,
    pub gasto: f64,
    pub limite: f64,
    pub pensando: bool,
    /// simulações somadas na sessão
    pub total: u64,
    pub porque: String,
    pub molduras: Vec<Quadro>,
    /// mensagem quando o bot para
    pub fim: Option<String>,
    /// retângulo da janela, pro bot não ler o próprio painel
    pub ret: Option<[i32; 4]>,
}

/// O recado entre as threads. Todo acesso passa pela trava.
#[derive(Default)]
pub struct Estado {
    d: Mutex<Dados>,
    novas: Mutex<VecDeque<String>>,
    parar: AtomicBool,
    quieto: bool,
}

impl Estado {
    /// Não escreve nada no terminal (pros testes).
    pub fn quieto() -> Self {
        Estado { quieto: true, ..Default::default() }
    }

    pub fn com(&self, f: impl FnOnce(&mut Dados)) {
        f(&mut self.ver());
    }

    pub fn ver(&self) -> MutexGuard<'_, Dados> {
        self.d.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn fase(&self, t: impl Into<String>) {
        let (mut d, t) = (self.ver(), t.into());
        if d.fase != t {
            d.desde = agora();
            d.fase = t;
        }
    }

    pub fn escrever(&self, t: impl AsRef<str>) {
        let t = t.as_ref();
        if self.quieto {
            return;
        }
        println!("{t}");
        let mut n = self.novas.lock().unwrap_or_else(|e| e.into_inner());
        n.push_back(format!("{} {}", relogio(), t.trim()));
        if n.len() > 300 {
            n.pop_front();
        }
    }

    pub fn parar(&self) {
        self.parar.store(true, Ordering::Relaxed);
    }

    pub fn parou(&self) -> bool {
        self.parar.load(Ordering::Relaxed)
    }
}

/// Roda uma decisão numa thread só dela. Se a mesa mudar, manda parar e joga fora.
pub struct Pensador<K, T> {
    pub chave: K,
    parar: Arc<AtomicBool>,
    r: Receiver<T>,
}

impl<K, T: Send + 'static> Pensador<K, T> {
    pub fn novo(chave: K, f: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static) -> Self {
        let parar = Arc::new(AtomicBool::new(false));
        let (s, r) = channel();
        let p = parar.clone();
        std::thread::spawn(move || {
            let v = f(&|| p.load(Ordering::Relaxed));
            if !p.load(Ordering::Relaxed) {
                let _ = s.send(v);
            }
        });
        Pensador { chave, parar, r }
    }

    pub fn cancelar(&self) {
        self.parar.store(true, Ordering::Relaxed);
    }

    /// None se falhou ou demorou demais: o bot refaz a conta na hora.
    pub fn esperar(&self) -> Option<T> {
        self.r.recv_timeout(Duration::from_secs(5)).ok()
    }
}

const FUNDO: Color32 = Color32::from_rgb(0x0d, 0x11, 0x17);
const TEXTO: Color32 = Color32::from_rgb(0xe6, 0xed, 0xf3);
const FRACO: Color32 = Color32::from_rgb(0x7d, 0x85, 0x90);
const VERDE: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const AMARELO: Color32 = Color32::from_rgb(0xd2, 0x99, 0x22);
const AZUL: Color32 = Color32::from_rgb(0x58, 0xa6, 0xff);
const ROSA: Color32 = Color32::from_rgb(0xf7, 0x78, 0xba);
const L: f32 = 430.0;
const A: f32 = 590.0;

struct Painel {
    e: Arc<Estado>,
    log: VecDeque<String>,
    pedidos: Receiver<Pedido>,
    marcando: Option<Janela>,
    canto: Option<[i32; 2]>,
    ajustado: bool,
    /// janela sem borda do sistema: a barra de título é nossa
    solta: bool,
    arrasto: Option<Arrasto>,
    #[cfg(target_os = "linux")]
    rato: Option<Option<crate::tela::Rato>>,
}

/// O painel sendo arrastado.
#[derive(Default)]
struct Arrasto {
    /// canto da janela menos a posição do mouse na tela
    base: Option<egui::Pos2>,
    pedida: Option<egui::Pos2>,
    andou: egui::Vec2,
}

/// O COSMIC ignora a posição e o "sempre por cima" das janelas normais, e o painel sumiria atrás do jogo.
/// Uma janela solta (sem gerenciador) fica por cima e onde a gente mandar.
fn precisa_solta() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|v| v.to_uppercase().contains("COSMIC"))
}

/// O texto do quadro de cima.
fn montar(f: &Dados) -> LayoutJob {
    let mut j = LayoutJob::default();
    let mut por = |t: &str, cor: Color32, tam: f32| {
        j.append(t, 0.0, TextFormat { font_id: FontId::monospace(tam), color: cor, ..Default::default() })
    };
    let (n, forte) = (12.5, 14.5);
    let cor = if f.fase.contains("jog") { VERDE } else if f.pensando { AMARELO } else { AZUL };
    por(&format!("● {}", f.fase), cor, forte);
    por(&format!("  {:.1}s\n\n", agora() - f.desde), FRACO, n);
    for (k, v) in &f.linhas {
        por(&format!("{k:<9}"), FRACO, n);
        por(&format!("{v}\n"), TEXTO, n);
    }
    por("\nRACIOCÍNIO", ROSA, forte);
    if f.sims > 0 {
        let q = ((f.gasto / f.limite.max(0.01)).min(1.0) * 30.0) as usize;
        let q = if f.pensando { q } else { 30 };
        por(&format!("   {} simulações em {:.2}s\n", milhar(f.sims), f.gasto), FRACO, n);
        por(&"█".repeat(q), if f.pensando { AMARELO } else { VERDE }, n);
        por(&"░".repeat(30 - q), FRACO, n);
        por(if f.pensando { "  pensando...\n" } else { "  pronto\n" }, FRACO, n);
    } else {
        por("\n", TEXTO, n);
    }
    for (i, (v, op, vivo)) in f.opcoes.iter().take(6).enumerate() {
        let d: String = descrever(*op).chars().take(24).collect();
        let c = if *vivo { TEXTO } else { FRACO };
        por(&format!("{} {d:<25}", if i == 0 { "►" } else { " " }), if i == 0 { VERDE } else { c }, n);
        por(&format!("{:>4} ", v.map(pct).unwrap_or_default()), c, n);
        let barra = v.map_or(0, |v| ((v * 14.0) as usize).max(1));
        por(&"▇".repeat(barra), if i == 0 { VERDE } else { FRACO }, n);
        por(if *vivo { "\n" } else { "  fora\n" }, FRACO, n);
    }
    if !f.porque.is_empty() {
        por(&format!("\n{}\n", f.porque), AMARELO, n);
    }
    if f.total > 0 {
        por(&format!("\ntotal da sessão: {} simulações\n", milhar(f.total)), FRACO, n);
    }
    j
}

impl eframe::App for Painel {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut f = self.e.ver().clone();
        if let Some(t) = &f.fim {
            (f.fase, f.pensando) = (t.clone(), false);
        }
        self.log.extend(self.e.novas.lock().unwrap_or_else(|e| e.into_inner()).drain(..));
        while self.log.len() > 300 {
            self.log.pop_front();
        }
        let moldura = egui::Frame::new().fill(FUNDO).inner_margin(egui::Margin::symmetric(10, 8));
        egui::CentralPanel::default().frame(moldura).show(ui, |ui| {
            if self.solta {
                self.barra(ui);
            }
            let y = ui.cursor().min.y;
            let mut j = montar(&f);
            j.wrap.max_width = ui.available_width();
            ui.label(j);
            let falta = 330.0 - (ui.cursor().min.y - y);
            if falta > 0.0 {
                ui.add_space(falta);
            }
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                for l in &self.log {
                    let cor = if l.contains("->") || l.contains("***") { VERDE } else { FRACO };
                    ui.label(RichText::new(l).monospace().size(11.0).color(cor));
                }
            });
        });
        self.posicao(&ctx);
        self.janelinha(&ctx);
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

impl Painel {
    /// Barra de título própria: arrasta a janela e fecha no X.
    fn barra(&mut self, ui: &mut egui::Ui) {
        let (r, a) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::drag());
        let x = egui::Rect::from_min_max(egui::pos2(r.max.x - 28.0, r.min.y), r.max);
        let fechar = ui.interact(x, ui.scope_id().with("fechar"), egui::Sense::click());
        let p = ui.painter();
        p.text(r.left_center(), egui::Align2::LEFT_CENTER, "Bot UNO  (arrasta aqui)", FontId::monospace(11.5), FRACO);
        let cor = if fechar.hovered() { TEXTO } else { FRACO };
        let z = egui::Rect::from_center_size(x.center(), egui::vec2(9.0, 9.0));
        p.line_segment([z.left_top(), z.right_bottom()], (1.5, cor));
        p.line_segment([z.right_top(), z.left_bottom()], (1.5, cor));
        p.hline(r.x_range(), r.max.y, (1.0, FRACO.gamma_multiply(0.5)));
        ui.add_space(6.0);
        if fechar.clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if a.drag_started() {
            self.arrasto = Some(Arrasto::default());
        }
        let (origem, mouse, janela) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.viewport().outer_rect));
        if let (true, Some(d)) = (a.dragged(), &mut self.arrasto) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
            // a posição do mouse vem da tela inteira: medida pela janela, ela correria atrás de si mesma e fugiria
            #[cfg(target_os = "linux")]
            if let Some(g) = self.rato.get_or_insert_with(crate::tela::Rato::novo).as_mut().and_then(|r| r.onde()) {
                let g = egui::vec2(g.0 as f32, g.1 as f32) / ui.ctx().pixels_per_point();
                if let (None, Some(o), Some(m), Some(j)) = (d.base, origem, mouse, janela) {
                    d.base = Some(j.min + (m - o) - g);
                }
                if let Some(p) = d.base.map(|b| (b + g).round()).filter(|p| d.pedida != Some(*p)) {
                    d.pedida = Some(p);
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
                }
            }
            if let (None, Some(o), Some(m)) = (d.base, origem, mouse) {
                d.andou = m - o; // sem a posição na tela: a janela fica parada e pula no final
            }
        }
        if a.drag_stopped() {
            if let (Some(Arrasto { base: None, andou, .. }), Some(j)) = (self.arrasto.take(), janela) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition((j.min + andou).round()));
            }
        }
    }

    /// Conta pro bot onde o painel está e, na primeira vez, garante que ele abriu dentro da tela.
    fn posicao(&mut self, ctx: &egui::Context) {
        let ppp = ctx.pixels_per_point();
        let (dentro, fora, mon) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.monitor_size)
        });
        let ret = fora.or(dentro).map(|f| {
            let r = f.union(dentro.unwrap_or(f));
            let p = |v: f32| (v * ppp) as i32;
            // folga pra borda e barra de título
            [p(r.min.x) - 8, p(r.min.y) - 34, p(r.max.x) + 8, p(r.max.y) + 8]
        });
        self.e.com(|d| d.ret = ret);
        if let (false, Some(m)) = (self.ajustado, mon.filter(|m| m.x > 200.0)) {
            self.ajustado = true;
            let (x, y) = self.canto.map_or((m.x - L - 16.0, 90.0), |c| (c[0] as f32 / ppp, c[1] as f32 / ppp));
            let p = egui::pos2(x.clamp(0.0, m.x - 120.0), y.clamp(0.0, m.y - 120.0));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
        } else if let Some(f) = fora {
            self.canto = Some([(f.min.x * ppp) as i32, (f.min.y * ppp) as i32]);
        }
    }

    /// O bot pediu pra marcar alguma coisa na tela.
    fn janelinha(&mut self, ctx: &egui::Context) {
        if self.marcando.is_none() {
            self.marcando = self.pedidos.try_recv().ok().map(Janela::nova);
        }
        let Some(j) = &mut self.marcando else { return };
        let v = egui::ViewportBuilder::default().with_title("Bot UNO").with_inner_size(j.tamanho()).with_always_on_top();
        let fim = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("marcar"), v, |ui, _| {
            let mut fim = false;
            egui::CentralPanel::default().show(ui, |ui| fim = j.ui(ui));
            if ui.input(|i| i.viewport().close_requested()) && !fim {
                j.cancelar();
                fim = true;
            }
            fim
        });
        if fim {
            self.marcando = None;
        }
    }
}

impl Drop for Painel {
    fn drop(&mut self) {
        if let Some(c) = self.canto {
            let _ = std::fs::write(pasta().join("painel.json"), format!("[{}, {}]", c[0], c[1]));
        }
    }
}

/// Pinta de preto o pedaço do print onde está o painel: senão o bot lê o próprio painel.
pub fn esconder(im: &mut Img, ret: [i32; 4], canto: (i32, i32)) {
    let [x0, y0, x1, y1] = ret;
    im.pintar(x0 - canto.0, y0 - canto.1, x1 - canto.0, y1 - canto.1, [0; 3]);
}

/// O painel aparece mesmo no print? Nem todo Linux respeita o "sempre por cima", e apagar o jogo seria pior.
pub fn painel_visivel(im: &Img, ret: [i32; 4], canto: (i32, i32)) -> bool {
    let [x0, y0, x1, y1] = ret;
    let z = im.faixa(x0 - canto.0, y0 - canto.1, x1 - canto.0, y1 - canto.1);
    let f = [FUNDO.b(), FUNDO.g(), FUNDO.r()];
    let n = z.d.iter().filter(|p| (0..3).all(|k| p[k].abs_diff(f[k]) <= 2)).count();
    n as f64 > 0.4 * z.d.len() as f64
}

type Trabalho = Box<dyn FnOnce(Arc<Estado>) -> Res<()> + Send>;

fn trabalhar(e: &Arc<Estado>, f: Trabalho) {
    let e2 = e.clone();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || f(e2)));
    let fim = match r {
        Ok(Ok(()) | Err(Erro::Parado)) => "parado",
        Ok(Err(Erro::FailSafe)) => {
            e.escrever("Parado: mouse no canto da tela. Pode fechar esta janela.");
            "PARADO (mouse no canto)"
        }
        Ok(Err(x)) => {
            e.escrever(format!("ERRO: {x}"));
            "deu erro, olha abaixo"
        }
        Err(_) => {
            e.escrever("ERRO interno, os detalhes estão no terminal");
            "deu erro, olha o terminal"
        }
    };
    e.com(|d| {
        d.fim = Some(fim.into());
        d.molduras.clear();
    });
}

/// `trabalho` roda na thread do bot. Fechar a janela para tudo.
pub fn rodar_com_painel(titulo: &str, trabalho: impl FnOnce(Arc<Estado>) -> Res<()> + Send + 'static) {
    let estado = Arc::new(Estado::default());
    estado.fase("ligando...");
    let guardado: Arc<Mutex<Option<Trabalho>>> = Arc::new(Mutex::new(Some(Box::new(trabalho))));
    let canto = std::fs::read_to_string(pasta().join("painel.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<[i32; 2]>(&t).ok());
    let v = egui::ViewportBuilder::default().with_title(titulo).with_inner_size([L, A]).with_always_on_top();
    let solta = precisa_solta();
    let v = if solta { v.with_override_redirect(true).with_decorations(false) } else { v };
    let v = match canto {
        Some(c) => v.with_position([c[0].max(0) as f32, c[1].max(0) as f32]),
        None => v,
    };
    let (envia, pedidos) = channel();
    let (fim_s, fim_r) = channel::<()>();
    let (e, g) = (estado.clone(), guardado.clone());
    let r = eframe::run_native(
        titulo,
        janela::opcoes(v),
        Box::new(move |_| {
            // a janela abriu: agora sim o bot começa
            janela::painel_aberto(Some(envia));
            #[cfg(any(windows, target_os = "linux"))]
            crate::moldura::ligar(e.clone());
            let e2 = e.clone();
            std::thread::spawn(move || {
                let f = g.lock().unwrap().take();
                if let Some(f) = f {
                    trabalhar(&e2, f);
                }
                drop(fim_s);
            });
            Ok(Box::new(Painel { e, log: VecDeque::new(), pedidos, marcando: None, canto, ajustado: false, solta, arrasto: None, #[cfg(target_os = "linux")] rato: None }))
        }),
    );
    janela::painel_aberto(None);
    if let Err(x) = r {
        println!("Sem painel gráfico: {x}");
        let f = guardado.lock().unwrap().take();
        if let Some(f) = f {
            trabalhar(&estado, f); // segue só no terminal
            return;
        }
    }
    estado.parar();
    let _ = fim_r.recv_timeout(Duration::from_secs(5));
}
