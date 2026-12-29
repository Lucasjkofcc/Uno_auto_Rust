//! Janelas simples: marcar um pedaço da imagem com o mouse e perguntar o que é um símbolo.
//! Com o painel aberto quem desenha é ele (só pode haver um dono das janelas); sem painel, abre uma própria.
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::imagem::{Img, Ret};

pub enum Tarefa {
    /// Retângulo em pixels da imagem, ou None se cancelar.
    Marcar { resp: Sender<Option<Ret>> },
    /// Uma das respostas válidas; vazio = lixo; None = desistiu.
    Rotular { validas: Vec<String>, resp: Sender<Option<String>> },
}

pub struct Pedido {
    im: Arc<Img>,
    titulo: String,
    tarefa: Tarefa,
}

/// Existe enquanto o painel está aberto.
static PAINEL: Mutex<Option<Sender<Pedido>>> = Mutex::new(None);

pub fn painel_aberto(s: Option<Sender<Pedido>>) {
    *PAINEL.lock().unwrap() = s;
}

/// Uma janela em uso.
pub struct Janela {
    p: Pedido,
    tex: Option<egui::TextureHandle>,
    inicio: Option<Pos2>,
    ret: Option<Rect>,
    texto: String,
    aviso: bool,
}

pub fn textura(ctx: &egui::Context, im: &Img) -> egui::TextureHandle {
    let px = im.d.iter().map(|p| Color32::from_rgb(p[2], p[1], p[0])).collect();
    ctx.load_texture("imagem", egui::ColorImage::new([im.w, im.h], px), egui::TextureOptions::LINEAR)
}

impl Janela {
    pub fn nova(p: Pedido) -> Self {
        Janela { p, tex: None, inicio: None, ret: None, texto: String::new(), aviso: false }
    }

    pub fn titulo(&self) -> &str {
        &self.p.titulo
    }

    /// Quanto a imagem é ampliada ou reduzida pra caber.
    fn escala(&self) -> f32 {
        let (w, h) = (self.p.im.w as f32, self.p.im.h as f32);
        let teto = if matches!(self.p.tarefa, Tarefa::Marcar { .. }) { 1.0 } else { 3.0 };
        (1280.0 / w).min(680.0 / h).min(teto)
    }

    pub fn tamanho(&self) -> Vec2 {
        let e = self.escala();
        Vec2::new((self.p.im.w as f32 * e).max(560.0) + 16.0, self.p.im.h as f32 * e + 76.0)
    }

    /// Fechou no X: conta como cancelar.
    pub fn cancelar(&self) {
        match &self.p.tarefa {
            Tarefa::Marcar { resp } => drop(resp.send(None)),
            Tarefa::Rotular { resp, .. } => drop(resp.send(None)),
        }
    }

    /// Desenha e devolve true quando já respondeu.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        let e = self.escala();
        let tex = self.tex.get_or_insert_with(|| textura(ui.ctx(), &self.p.im)).clone();
        ui.label(egui::RichText::new(&self.p.titulo).strong());
        let (enter, desiste) =
            ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        match &self.p.tarefa {
            Tarefa::Marcar { resp } => {
                let (mut ok, mut nao) = (enter, desiste || ui.input(|i| i.key_pressed(Key::C)));
                ui.horizontal(|ui| {
                    ui.label("arrasta com o mouse");
                    ok |= ui.button("ENTER = confirmar").clicked();
                    nao |= ui.button("C = pular / terminar").clicked();
                });
                let tam = Vec2::new(self.p.im.w as f32 * e, self.p.im.h as f32 * e);
                let (r, p) = ui.allocate_painter(tam, Sense::drag());
                p.image(tex.id(), r.rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                if r.drag_started() {
                    self.inicio = ui.input(|i| i.pointer.press_origin());
                }
                if let (true, Some(a), Some(b)) = (r.dragged(), self.inicio, r.interact_pointer_pos()) {
                    self.ret = Some(Rect::from_two_pos(a, b).intersect(r.rect).translate(-r.rect.min.to_vec2()));
                }
                if let Some(q) = self.ret {
                    let q = q.translate(r.rect.min.to_vec2());
                    p.rect_stroke(q, 0.0, Stroke::new(2.0, Color32::from_rgb(63, 185, 80)), StrokeKind::Middle);
                }
                if ok || nao {
                    let q = self.ret.filter(|q| ok && q.width() >= 3.0 && q.height() >= 3.0);
                    let f = |v: f32| (v / e) as i32;
                    let _ = resp.send(q.map(|q| [f(q.min.x), f(q.min.y), f(q.width()), f(q.height())]));
                    return true;
                }
            }
            Tarefa::Rotular { validas, resp } => {
                ui.image((tex.id(), Vec2::new(self.p.im.w as f32 * e, self.p.im.h as f32 * e)));
                let mut ok = enter;
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.texto).request_focus();
                    ok |= ui.button("OK").clicked();
                    if self.aviso {
                        ui.label(format!("opções: {}", validas.join(" ")));
                    }
                });
                if desiste {
                    let _ = resp.send(None);
                    return true;
                }
                if ok {
                    let t = self.texto.trim().to_lowercase();
                    if t.is_empty() || validas.contains(&t) {
                        let _ = resp.send(Some(t));
                        return true;
                    }
                    self.aviso = true;
                }
            }
        }
        false
    }
}

/// Opções comuns das janelas. No Linux prefere o X11 (mesmo dentro do Wayland): só nele a janela
/// sabe onde está e pode pedir pra ficar por cima.
pub fn opcoes(janela: egui::ViewportBuilder) -> eframe::NativeOptions {
    let mut o = eframe::NativeOptions { viewport: janela, ..Default::default() };
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some() {
        o.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    o.centered = o.viewport.position.is_none();
    o
}

struct App {
    j: Janela,
    acabou: bool,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            if !self.acabou && self.j.ui(ui) {
                self.acabou = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }
}

/// Mostra a janela e espera ela responder ou fechar.
fn abrir(p: Pedido) {
    let painel = PAINEL.lock().unwrap().clone();
    if let Some(s) = painel {
        let _ = s.send(p);
        return;
    }
    let j = Janela::nova(p);
    let v = egui::ViewportBuilder::default().with_title("Bot UNO").with_inner_size(j.tamanho());
    let r = eframe::run_native("Bot UNO", opcoes(v), Box::new(move |_| Ok(Box::new(App { j, acabou: false }))));
    if let Err(e) = r {
        println!("   não consegui abrir a janela: {e}");
    }
}

/// Pede um retângulo da imagem. None = pulou.
pub fn marcar(im: &Img, titulo: &str) -> Option<Ret> {
    println!("   {titulo}  [arrasta + ENTER | C = pular/terminar]");
    let (resp, r) = channel();
    abrir(Pedido { im: Arc::new(im.clone()), titulo: titulo.into(), tarefa: Tarefa::Marcar { resp } });
    r.recv().ok().flatten()
}

/// Mostra a imagem e pergunta o que é.
pub fn rotular(im: &Img, titulo: &str, validas: &[String]) -> Option<String> {
    let (resp, r) = channel();
    let tarefa = Tarefa::Rotular { validas: validas.to_vec(), resp };
    abrir(Pedido { im: Arc::new(im.clone()), titulo: titulo.into(), tarefa });
    r.recv().ok().flatten()
}
