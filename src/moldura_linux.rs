//! Molduras no Linux: uma janela por cima de tudo que desenha os quadros e deixa o clique passar.
//! No Wayland é uma camada do wlr-layer-shell (COSMIC, Sway, Hyprland, KDE...); no X11, uma janela recortada.
//!
//! No Linux o print enxerga essa janela. Pro bot não ler o próprio desenho, `Limpador` troca o que está
//! embaixo das molduras pelo último pedaço limpo que ele viu ali.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self as camada, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

use crate::imagem::{medir_texto, Img, Ret};
use crate::painel::{Estado, Quadro};
use crate::tela::Memoria;
use crate::util::dormir;

const VERDE: [u8; 3] = [0x50, 0xb9, 0x3f];
const AMARELO: [u8; 3] = [0x60, 0xcc, 0xf2];
const ESCURO: [u8; 3] = [0x17, 0x11, 0x0d];

/// Quanto uma moldura apagada ainda pode aparecer num print atrasado.
const RASTRO: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Cobertos {
    agora: Vec<Ret>,
    antes: Vec<(Ret, Instant)>,
    /// tamanho do último print e canto do monitor
    tela: (usize, usize, (i32, i32)),
}

static COBERTOS: Mutex<Option<Cobertos>> = Mutex::new(None);

fn cobertos<T>(f: impl FnOnce(&mut Cobertos) -> T) -> T {
    f(COBERTOS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// Tira as molduras dos prints.
#[derive(Default)]
pub struct Limpador {
    limpa: Option<Img>,
}

impl Limpador {
    /// Chamar antes do print. Devolve o que pode aparecer nele.
    pub fn antes() -> Vec<Ret> {
        cobertos(|c| {
            c.antes.retain(|a| a.1.elapsed() < RASTRO);
            c.agora.iter().copied().chain(c.antes.iter().map(|a| a.0)).collect()
        })
    }

    pub fn depois(&mut self, mut antes: Vec<Ret>, im: &mut Img, canto: (i32, i32)) {
        antes.extend(cobertos(|c| {
            c.tela = (im.w, im.h, canto);
            c.agora.clone()
        }));
        if let Some(l) = self.limpa.as_ref().filter(|l| l.mesma_forma(im)) {
            for r in antes {
                let [x0, y0, x1, y1] = dentro(r, im.w, im.h);
                for y in y0..y1 {
                    let f = y * im.w + x0..y * im.w + x1;
                    im.d[f.clone()].copy_from_slice(&l.d[f]);
                }
            }
        }
        match &mut self.limpa {
            Some(l) if l.mesma_forma(im) => l.d.copy_from_slice(&im.d),
            l => *l = Some(im.clone()),
        }
    }
}

fn dentro(r: Ret, w: usize, h: usize) -> [usize; 4] {
    let l = |v: i32, m: usize| v.clamp(0, m as i32) as usize;
    let (x0, y0) = (l(r[0], w), l(r[1], h));
    [x0, y0, l(r[2], w).max(x0), l(r[3], h).max(y0)]
}

/// Estrela de 5 pontas (a fonte embutida não tem o ★). Mede 4x4 pontos por pixel pra borda sair lisa.
fn pintar_estrela(im: &mut Img, cx: f32, cy: f32, raio: f32, cor: [u8; 3]) {
    let p: [(f32, f32); 10] = std::array::from_fn(|i| {
        let r = if i % 2 == 0 { raio } else { raio * 0.42 };
        let (s, c) = (i as f32 * std::f32::consts::PI / 5.0).sin_cos();
        (cx + r * s, cy - r * c)
    });
    let dentro = |x: f32, y: f32| {
        (0..10).fold(false, |d, i| {
            let (a, b) = (p[i], p[(i + 1) % 10]);
            d ^ ((a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0)
        })
    };
    let faixa = |c: f32, m: usize| (c - raio).floor().max(0.0) as usize..((c + raio).ceil().max(0.0) as usize).min(m);
    for y in faixa(cy, im.h) {
        for x in faixa(cx, im.w) {
            let n = (0..16).filter(|k| dentro(x as f32 + (k % 4) as f32 / 4.0 + 0.125, y as f32 + (k / 4) as f32 / 4.0 + 0.125)).count();
            let (q, a) = (&mut im.d[y * im.w + x], n as f32 / 16.0);
            for k in 0..3 {
                q[k] = (q[k] as f32 + (cor[k] as f32 - q[k] as f32) * a).round() as u8;
            }
        }
    }
}

/// Pinta os quadros e devolve os pedaços pintados (o resto da imagem é transparente).
fn pintar(im: &mut Img, qs: &[Quadro], canto: (i32, i32)) -> Vec<Ret> {
    let mut rs = vec![];
    for q in qs {
        let (cor, l, tam) = if q.melhor { (VERDE, 5, 18.0) } else { (AMARELO, 2, 14.0) };
        let [a, b, c, d] = [q.r[0] - canto.0, q.r[1] - canto.1, q.r[2] - canto.0, q.r[3] - canto.1];
        // por fora da carta, pra não encostar no número
        let e = l + l / 2;
        let at = tam as i32;
        let estrela = if q.melhor { at + 3 } else { 0 };
        let lt = medir_texto(&q.texto, tam).0 as i32 + estrela;
        let (x, y) = ((a + c - lt) / 2, b - e - at - 6);
        let novos = [
            [a - e, b - e, c + e, b - e + l],
            [a - e, d + e - l, c + e, d + e],
            [a - e, b - e, a - e + l, d + e],
            [c + e - l, b - e, c + e, d + e],
            [x - 5, y, x + lt + 5, y + at + 4],
        ];
        for r in novos {
            im.pintar(r[0], r[1], r[2], r[3], cor);
        }
        if q.melhor {
            pintar_estrela(im, x as f32 + tam / 2.0, y as f32 + tam / 2.0 + 2.5, tam * 0.56, ESCURO);
        }
        im.texto(&q.texto, x + estrela, y + at - 1, tam, 0.4, ESCURO);
        rs.extend(novos.map(|r| dentro(r, im.w, im.h).map(|v| v as i32)).into_iter().filter(|r| r[2] > r[0] && r[3] > r[1]));
    }
    rs
}

trait Vidro {
    fn mostrar(&mut self, im: &Img, rs: &[Ret], canto: (i32, i32)) -> Result<(), String>;
    /// Responde o servidor entre um desenho e outro.
    fn cuidar(&mut self) -> Result<(), String>;
}

pub fn ligar(e: Arc<Estado>) {
    std::thread::spawn(move || {
        if let Err(x) = rodar(&e) {
            e.escrever(format!("sem molduras em cima das cartas: {x}"));
        }
        cobertos(|c| {
            let v = std::mem::take(&mut c.agora);
            c.antes.extend(v.into_iter().map(|r| (r, Instant::now())));
        });
    });
}

fn rodar(e: &Estado) -> Result<(), String> {
    let mut vidro: Option<Box<dyn Vidro>> = None;
    let mut ultimo: Vec<Quadro> = vec![];
    while !e.parou() {
        dormir(0.03);
        if let Some(v) = &mut vidro {
            v.cuidar()?;
        }
        let mut q = e.ver().molduras.clone();
        q.sort_by_key(|q| q.melhor); // a melhor por último, por cima das outras
        if q == ultimo {
            continue;
        }
        let (w, h, canto) = cobertos(|c| c.tela);
        if w == 0 {
            continue; // ainda não teve print
        }
        if vidro.is_none() {
            vidro = Some(if crate::tela::no_wayland() { Box::new(Camada::nova()?) } else { Box::new(JanelaX::nova()?) });
        }
        let mut im = Img::nova(w, h, [0; 3]);
        let rs = pintar(&mut im, &q, canto);
        // avisa quem tira print ANTES de aparecer; as velhas valem até sumirem de verdade
        let velhas = cobertos(|c| {
            let v = c.agora.clone();
            c.agora.extend(&rs);
            v
        });
        vidro.as_mut().unwrap().mostrar(&im, &rs, canto)?;
        cobertos(|c| {
            c.antes.extend(velhas.into_iter().map(|r| (r, Instant::now())));
            c.agora = rs;
        });
        ultimo = q;
    }
    Ok(())
}

// ---------- Wayland ----------
#[derive(Default)]
struct Avisos {
    cantos: Vec<(u32, (i32, i32))>,
    tamanho: Option<(u32, u32)>,
    fechou: bool,
}

struct Camada {
    fila: EventQueue<Avisos>,
    a: Avisos,
    con: Connection,
    shm: wl_shm::WlShm,
    sup: wl_surface::WlSurface,
    cam: ZwlrLayerSurfaceV1,
    vista: WpViewport,
    /// a memória que está na tela só pode ser mexida depois de trocada
    mem: [Option<Memoria>; 2],
}

fn t(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Camada {
    fn nova() -> Result<Self, String> {
        let con = Connection::connect_to_env().map_err(t)?;
        let (g, mut fila) = registry_queue_init::<Avisos>(&con).map_err(t)?;
        let q = fila.handle();
        let mut a = Avisos::default();
        let sem = |o: &str| format!("este ambiente não oferece {o}");
        let comp: wl_compositor::WlCompositor = g.bind(&q, 4..=4, ()).map_err(t)?;
        let shm: wl_shm::WlShm = g.bind(&q, 1..=1, ()).map_err(t)?;
        let casca: ZwlrLayerShellV1 = g.bind(&q, 1..=4, ()).map_err(|_| sem("wlr-layer-shell"))?;
        let vis: WpViewporter = g.bind(&q, 1..=1, ()).map_err(|_| sem("viewporter"))?;
        let saidas: Vec<wl_output::WlOutput> = g.contents().with_list(|l| {
            l.iter().filter(|g| g.interface == "wl_output").map(|s| g.registry().bind(s.name, s.version.min(2), &q, ())).collect()
        });
        fila.roundtrip(&mut a).map_err(t)?;
        let saida = crate::tela::monitor_principal(&saidas, &a.cantos).ok_or("nenhum monitor ligado")?.0;
        let sup = comp.create_surface(&q, ());
        let cam = casca.get_layer_surface(&sup, Some(saida), Layer::Overlay, "bot-uno".into(), &q, ());
        cam.set_anchor(Anchor::all());
        cam.set_exclusive_zone(-1);
        cam.set_keyboard_interactivity(KeyboardInteractivity::None);
        let vista = vis.get_viewport(&sup, &q, ());
        // região vazia: o clique atravessa
        let r = comp.create_region(&q, ());
        sup.set_input_region(Some(&r));
        r.destroy();
        sup.commit();
        let fim = Instant::now() + Duration::from_secs(3);
        while a.tamanho.is_none() {
            fila.roundtrip(&mut a).map_err(t)?;
            if a.fechou || Instant::now() > fim {
                return Err("o ambiente não deixou abrir a camada".into());
            }
            dormir(0.01);
        }
        Ok(Camada { fila, a, con, shm, sup, cam, vista, mem: [None, None] })
    }
}

impl Drop for Camada {
    fn drop(&mut self) {
        self.vista.destroy();
        self.cam.destroy();
        self.sup.destroy();
        let _ = self.con.flush();
    }
}

impl Vidro for Camada {
    fn mostrar(&mut self, im: &Img, rs: &[Ret], _: (i32, i32)) -> Result<(), String> {
        let q = self.fila.handle();
        self.mem.swap(0, 1);
        if self.mem[0].as_ref().is_none_or(|m| (m.w, m.h) != (im.w as u32, im.h as u32)) {
            self.mem[0] = Some(Memoria::nova(&self.shm, im.w as u32, im.h as u32, wl_shm::Format::Argb8888, &q).map_err(t)?);
        }
        let m = self.mem[0].as_mut().unwrap();
        let b = m.bytes();
        b.fill(0);
        for r in rs {
            let [x0, y0, x1, y1] = dentro(*r, im.w, im.h);
            for y in y0..y1 {
                for i in y * im.w + x0..y * im.w + x1 {
                    let p = im.d[i];
                    b[i * 4..i * 4 + 4].copy_from_slice(&[p[0], p[1], p[2], 255]);
                }
            }
        }
        let (w, h) = self.a.tamanho.unwrap_or((im.w as u32, im.h as u32));
        self.vista.set_destination(w as i32, h as i32);
        self.sup.attach(Some(&m.buf), 0, 0);
        self.sup.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.sup.commit();
        self.cuidar()
    }

    fn cuidar(&mut self) -> Result<(), String> {
        self.fila.roundtrip(&mut self.a).map_err(t)?;
        if self.a.fechou {
            return Err("o ambiente fechou a camada".into());
        }
        Ok(())
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Avisos {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_output::WlOutput, ()> for Avisos {
    fn event(a: &mut Self, o: &wl_output::WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Geometry { x, y, .. } = e {
            let id = o.id().protocol_id();
            a.cantos.retain(|c| c.0 != id);
            a.cantos.push((id, (x, y)));
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Avisos {
    fn event(a: &mut Self, s: &ZwlrLayerSurfaceV1, e: camada::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            camada::Event::Configure { serial, width, height } => {
                s.ack_configure(serial);
                a.tamanho = Some((width, height)).filter(|t| t.0 > 0 && t.1 > 0).or(a.tamanho);
            }
            camada::Event::Closed => a.fechou = true,
            _ => {}
        }
    }
}

delegate_noop!(Avisos: ignore wl_shm::WlShm);
delegate_noop!(Avisos: ignore wl_buffer::WlBuffer);
delegate_noop!(Avisos: ignore wl_surface::WlSurface);
delegate_noop!(Avisos: wl_compositor::WlCompositor);
delegate_noop!(Avisos: wl_region::WlRegion);
delegate_noop!(Avisos: wl_shm_pool::WlShmPool);
delegate_noop!(Avisos: ZwlrLayerShellV1);
delegate_noop!(Avisos: WpViewporter);
delegate_noop!(Avisos: WpViewport);

// ---------- X11 ----------
struct JanelaX {
    c: RustConnection,
    j: u32,
    gc: u32,
    fundo: u8,
    vermelho_baixo: bool,
    visivel: bool,
}

impl JanelaX {
    fn nova() -> Result<Self, String> {
        let (c, n) = x11rb::connect(None).map_err(t)?;
        c.shape_query_version().map_err(t)?.reply().map_err(|_| "este X11 não tem a extensão SHAPE")?;
        let s = &c.setup().roots[n];
        let (j, gc) = (c.generate_id().map_err(t)?, c.generate_id().map_err(t)?);
        let (raiz, fundo, vis) = (s.root, s.root_depth, s.root_visual);
        let vermelho_baixo =
            s.allowed_depths.iter().flat_map(|d| &d.visuals).any(|v| v.visual_id == vis && v.red_mask == 0xff);
        // override_redirect: sem borda, sem foco, e o gerenciador de janelas não mexe
        let a = CreateWindowAux::new().override_redirect(1).background_pixel(0).border_pixel(0);
        c.create_window(fundo, j, raiz, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, vis, &a).map_err(t)?;
        // sem região de entrada: o clique atravessa
        c.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, j, 0, 0, &[]).map_err(t)?;
        c.create_gc(gc, j, &CreateGCAux::new()).map_err(t)?.check().map_err(t)?;
        Ok(JanelaX { j, gc, fundo, vermelho_baixo, visivel: false, c })
    }
}

impl Vidro for JanelaX {
    fn mostrar(&mut self, im: &Img, rs: &[Ret], canto: (i32, i32)) -> Result<(), String> {
        let c = &self.c;
        if rs.is_empty() {
            c.unmap_window(self.j).map_err(t)?;
            self.visivel = false;
            return self.cuidar();
        }
        let f: Vec<Rectangle> = rs
            .iter()
            .map(|r| Rectangle { x: r[0] as i16, y: r[1] as i16, width: (r[2] - r[0]) as u16, height: (r[3] - r[1]) as u16 })
            .collect();
        let a = ConfigureWindowAux::new().x(canto.0).y(canto.1).width(im.w as u32).height(im.h as u32).stack_mode(StackMode::ABOVE);
        c.configure_window(self.j, &a).map_err(t)?;
        c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, self.j, 0, 0, &f).map_err(t)?;
        if !self.visivel {
            c.map_window(self.j).map_err(t)?;
            self.visivel = true;
        }
        let msb = c.setup().image_byte_order == ImageOrder::MSB_FIRST;
        for (r, z) in rs.iter().zip(&f) {
            let p = im.recorte([r[0], r[1], r[2] - r[0], r[3] - r[1]]);
            let mut d = Vec::with_capacity(p.d.len() * 4);
            for q in &p.d {
                let mut b = if self.vermelho_baixo { [q[2], q[1], q[0], 0] } else { [q[0], q[1], q[2], 0] };
                if msb {
                    b.reverse();
                }
                d.extend(b);
            }
            c.put_image(ImageFormat::Z_PIXMAP, self.j, self.gc, z.width, z.height, z.x, z.y, 0, self.fundo, &d).map_err(t)?;
        }
        self.cuidar()
    }

    fn cuidar(&mut self) -> Result<(), String> {
        // uma ida e volta: garante que o desenho chegou e mostra se a conexão caiu
        self.c.get_input_focus().map_err(t)?.reply().map_err(t)?;
        while self.c.poll_for_event().map_err(t)?.is_some() {}
        Ok(())
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_moldura_some_do_print() {
        let mesa = Img { w: 400, h: 300, d: (0..120_000u32).map(|i| [(i % 251) as u8, (i % 13) as u8, 90]).collect() };
        let q = [Quadro { r: [100, 100, 180, 220], texto: "55% azul".into(), melhor: true },
            Quadro { r: [250, 100, 330, 220], texto: "48%".into(), melhor: false }];
        let mut l = Limpador::default();
        let mut im = mesa.clone();
        l.depois(vec![], &mut im, (0, 0));
        let mut suja = mesa.clone();
        let rs = pintar(&mut suja, &q, (0, 0));
        assert!(suja.d != mesa.d);
        assert!(suja.faixa(100, 100, 180, 220).d == mesa.faixa(100, 100, 180, 220).d, "a moldura cobriu a carta");
        l.depois(rs, &mut suja, (0, 0));
        assert!(suja.d == mesa.d);
    }
}
