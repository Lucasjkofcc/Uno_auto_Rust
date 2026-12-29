//! Linux com Wayland. A captura usa o protocolo ext-image-copy-capture (COSMIC, Sway, Hyprland, niri...)
//! e o mouse é um dispositivo virtual do kernel (/dev/uinput), porque o Wayland não deixa um programa clicar em outro.
use std::os::fd::{AsFd, FromRawFd, OwnedFd};

use evdev::uinput::VirtualDevice;
use evdev::{AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, UinputAbsSetup};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1::{self as cursor, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self as quadro, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self as sessao, ExtImageCopyCaptureSessionV1},
};

use super::{de_4_bytes, Sistema};
use crate::imagem::Img;
use crate::leitor::Ponto;
use crate::util::{Erro, Res};

use wl_output::Transform as Giro;

/// O que o servidor vai contando.
struct Avisos {
    /// canto de cada monitor
    cantos: Vec<(u32, Ponto)>,
    tamanho: (u32, u32),
    formatos: Vec<wl_shm::Format>,
    pronto: bool,
    parou: bool,
    quadro: Option<bool>,
    /// monitor girado: o print vem deitado ou de cabeça pra baixo
    giro: Giro,
    /// no print, antes de desfazer o giro
    mouse: Option<Ponto>,
    /// giro e tamanho de cada monitor, como ele manda os pixels
    monitores: Vec<(u32, Giro, i32, i32)>,
}

impl Default for Avisos {
    fn default() -> Self {
        Avisos { cantos: vec![], tamanho: (0, 0), formatos: vec![], pronto: false, parou: false, quadro: None, giro: Giro::Normal, mouse: None, monitores: vec![] }
    }
}

impl Avisos {
    fn monitor(&mut self, id: u32) -> &mut (u32, Giro, i32, i32) {
        let i = self.monitores.iter().position(|m| m.0 == id).unwrap_or_else(|| {
            self.monitores.push((id, Giro::Normal, 0, 0));
            self.monitores.len() - 1
        });
        &mut self.monitores[i]
    }

    /// Onde o mouse está, do jeito que quem olha pra tela vê.
    fn mouse_na_tela(&mut self, monitor: u32) -> Option<Ponto> {
        let p = self.mouse?;
        let (_, g, w, h) = *self.monitor(monitor);
        Some(desvirar(p, g, w, h))
    }
}

/// Ponto do print (bw x bh) -> ponto da tela. É o contrário da conta de `endireitar`.
fn desvirar((bx, by): Ponto, g: Giro, bw: i32, bh: i32) -> Ponto {
    let (x, y) = match g {
        Giro::_90 | Giro::Flipped90 => (bh - 1 - by, bx),
        Giro::_180 | Giro::Flipped180 => (bw - 1 - bx, bh - 1 - by),
        Giro::_270 | Giro::Flipped270 => (by, bw - 1 - bx),
        _ => (bx, by),
    };
    match g {
        Giro::Flipped | Giro::Flipped180 => (bw - 1 - x, y),
        Giro::Flipped90 | Giro::Flipped270 => (bh - 1 - x, y),
        _ => (x, y),
    }
}

/// Desfaz o giro do monitor: devolve a imagem como quem olha pra tela vê.
fn endireitar(im: Img, g: Giro) -> Img {
    if g == Giro::Normal {
        return im;
    }
    let (bw, bh) = (im.w, im.h);
    let deitado = matches!(g, Giro::_90 | Giro::_270 | Giro::Flipped90 | Giro::Flipped270);
    let (w, h) = if deitado { (bh, bw) } else { (bw, bh) };
    let mut d = Vec::with_capacity(w * h);
    for y in 0..h {
        for x0 in 0..w {
            let espelho = matches!(g, Giro::Flipped | Giro::Flipped90 | Giro::Flipped180 | Giro::Flipped270);
            let x = if espelho { w - 1 - x0 } else { x0 };
            // onde o ponto (x, y) da tela foi parar no print girado no sentido anti-horário
            let (bx, by) = match g {
                Giro::_90 | Giro::Flipped90 => (y, bh - 1 - x),
                Giro::_180 | Giro::Flipped180 => (bw - 1 - x, bh - 1 - y),
                Giro::_270 | Giro::Flipped270 => (bw - 1 - y, x),
                _ => (x, y),
            };
            d.push(im.d[by * bw + bx]);
        }
    }
    Img { w, h, d }
}

/// Memória dividida com o compositor.
pub(crate) struct Memoria {
    p: *mut libc::c_void,
    n: usize,
    pub w: u32,
    pub h: u32,
    formato: wl_shm::Format,
    pub buf: wl_buffer::WlBuffer,
}

impl Memoria {
    pub fn nova<D>(shm: &wl_shm::WlShm, w: u32, h: u32, formato: wl_shm::Format, q: &QueueHandle<D>) -> Res<Self>
    where
        D: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
    {
        let n = w as usize * h as usize * 4;
        // SAFETY: chamadas comuns do sistema, com os erros conferidos antes de usar o resultado
        let (fd, p) = unsafe {
            let fd = libc::memfd_create(c"uno".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(erro("sem memória compartilhada"));
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if libc::ftruncate(std::os::fd::AsRawFd::as_raw_fd(&fd), n as libc::off_t) != 0 {
                return Err(erro("sem memória compartilhada"));
            }
            let raw = std::os::fd::AsRawFd::as_raw_fd(&fd);
            let p = libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, raw, 0);
            if p == libc::MAP_FAILED {
                return Err(erro("sem memória compartilhada"));
            }
            (fd, p)
        };
        let pool = shm.create_pool(fd.as_fd(), n as i32, q, ());
        let buf = pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, formato, q, ());
        pool.destroy();
        Ok(Memoria { p, n, w, h, formato, buf })
    }

    /// Só mexer com o compositor parado (depois do "ready", ou antes do "commit").
    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: o mmap tem n bytes e vive tanto quanto `self`
        unsafe { std::slice::from_raw_parts_mut(self.p as *mut u8, self.n) }
    }
}

impl Drop for Memoria {
    fn drop(&mut self) {
        self.buf.destroy();
        // SAFETY: p e n vieram do mmap feito em `nova` e ninguém guarda o ponteiro
        unsafe { libc::munmap(self.p, self.n) };
    }
}

pub struct Wayland {
    fila: EventQueue<Avisos>,
    a: Avisos,
    shm: wl_shm::WlShm,
    ger: ExtImageCopyCaptureManagerV1,
    fonte: ExtImageCaptureSourceV1,
    mem: Option<Memoria>,
    mouse: VirtualDevice,
    _cursor: Option<ExtImageCopyCaptureCursorSessionV1>,
    monitor: u32,
    canto: Ponto,
    w: i32,
    h: i32,
}

fn erro(e: impl std::fmt::Display) -> Erro {
    Erro::Tela(format!("Wayland: {e}"))
}

/// O monitor mais perto do canto da área de trabalho, e onde ele começa.
pub(crate) fn monitor_principal<'a>(saidas: &'a [wl_output::WlOutput], cantos: &[(u32, Ponto)]) -> Option<(&'a wl_output::WlOutput, Ponto)> {
    saidas
        .iter()
        .map(|s| (s, cantos.iter().find(|c| c.0 == s.id().protocol_id()).map_or((0, 0), |c| c.1)))
        .min_by_key(|(_, c)| c.0.abs() + c.1.abs())
}

const ESCALA: i32 = 65535;

fn mouse_virtual() -> std::io::Result<VirtualDevice> {
    let eixo = |a| UinputAbsSetup::new(a, AbsInfo::new(0, 0, ESCALA, 0, 0, 0));
    VirtualDevice::builder()?
        .name("Bot UNO (mouse)")
        .with_keys(&AttributeSet::from_iter([KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT]))?
        .with_absolute_axis(&eixo(AbsoluteAxisCode::ABS_X))?
        .with_absolute_axis(&eixo(AbsoluteAxisCode::ABS_Y))?
        .build()
}

impl Wayland {
    pub fn novo() -> Res<Self> {
        let sem = |o: &str| {
            Erro::Fatal(format!(
                "este ambiente Wayland não oferece {o}. Entra numa sessão X11 (ou, com o jogo rodando em XWayland, usa UNO_TELA=x11)."
            ))
        };
        let con = Connection::connect_to_env().map_err(|e| Erro::Fatal(format!("não consegui falar com o Wayland: {e}")))?;
        let (globais, mut fila) = registry_queue_init::<Avisos>(&con).map_err(|e| Erro::Fatal(e.to_string()))?;
        let q = fila.handle();
        let mut a = Avisos::default();
        let shm: wl_shm::WlShm = globais.bind(&q, 1..=1, ()).map_err(|_| sem("memória compartilhada"))?;
        let ger: ExtImageCopyCaptureManagerV1 = globais.bind(&q, 1..=1, ()).map_err(|_| sem("captura de tela"))?;
        let fontes: ExtOutputImageCaptureSourceManagerV1 =
            globais.bind(&q, 1..=1, ()).map_err(|_| sem("captura de monitor"))?;
        let saidas: Vec<wl_output::WlOutput> = globais.contents().with_list(|l| {
            l.iter()
                .filter(|g| g.interface == "wl_output")
                .map(|g| globais.registry().bind(g.name, g.version.min(2), &q, ()))
                .collect()
        });
        let seat: Option<wl_seat::WlSeat> = globais.bind(&q, 1..=1, ()).ok();
        fila.roundtrip(&mut a).map_err(erro)?;
        let (saida, canto) = monitor_principal(&saidas, &a.cantos).ok_or_else(|| Erro::Fatal("nenhum monitor ligado".into()))?;
        let fonte = fontes.create_source(saida, &q, ());
        // esta sessão só serve pra saber onde está o mouse (é o que permite parar no canto da tela)
        let cursor = seat.map(|s| ger.create_pointer_cursor_session(&fonte, &s.get_pointer(&q, ()), &q, ()));
        let mouse = mouse_virtual().map_err(|e| {
            Erro::Fatal(format!(
                "não consegui criar o mouse virtual em /dev/uinput ({e}). Roda 'sudo setfacl -m u:$USER:rw /dev/uinput' e tenta de novo."
            ))
        })?;
        let mut t = Wayland { fila, a, shm, ger, fonte, mem: None, mouse, _cursor: cursor, monitor: saida.id().protocol_id(), canto, w: 0, h: 0 };
        t.captura()?; // descobre o tamanho e já avisa agora se não der
        crate::util::dormir(0.4); // o compositor leva um instante pra adotar o mouse novo
        Ok(t)
    }

    /// Espera o servidor até `f` valer, com limite de tempo.
    fn esperar(&mut self, f: impl Fn(&Avisos) -> bool) -> Res<()> {
        let fim = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !f(&self.a) {
            if self.fila.dispatch_pending(&mut self.a).map_err(erro)? > 0 {
                continue;
            }
            self.fila.flush().map_err(erro)?;
            let falta = fim.saturating_duration_since(std::time::Instant::now()).as_millis() as i32;
            if falta == 0 {
                return Err(erro("a captura não respondeu"));
            }
            if let Some(g) = self.fila.prepare_read() {
                let fd = std::os::fd::AsRawFd::as_raw_fd(&g.connection_fd());
                let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                // SAFETY: um pollfd só, vivo durante a chamada
                if unsafe { libc::poll(&mut p, 1, falta) } > 0 {
                    g.read().map_err(erro)?;
                }
            }
        }
        Ok(())
    }

    fn tentar(&mut self) -> Res<Option<Img>> {
        let q = self.fila.handle();
        // sessão nova a cada foto: a primeira sai na hora, as seguintes só quando a tela muda
        (self.a.pronto, self.a.parou, self.a.quadro, self.a.giro) = (false, false, None, Giro::Normal);
        self.a.formatos.clear();
        let s = self.ger.create_session(&self.fonte, Options::empty(), &q, ());
        let r = (|| {
            self.esperar(|a| a.pronto || a.parou)?;
            if self.a.parou {
                return Err(erro("a captura foi recusada"));
            }
            use wl_shm::Format as F;
            let formato = [F::Xrgb8888, F::Argb8888, F::Xbgr8888, F::Abgr8888]
                .into_iter()
                .find(|f| self.a.formatos.contains(f))
                .ok_or_else(|| Erro::Fatal("a tela usa um formato de cor que não conheço (HDR?)".into()))?;
            let (w, h) = self.a.tamanho;
            if self.mem.as_ref().is_none_or(|m| (m.w, m.h, m.formato) != (w, h, formato)) {
                self.mem = None;
                self.mem = Some(Memoria::nova(&self.shm, w, h, formato, &q)?);
            }
            let m = self.mem.as_ref().unwrap();
            let f = s.create_frame(&q, ());
            f.attach_buffer(&m.buf);
            f.damage_buffer(0, 0, w as i32, h as i32);
            f.capture();
            let r = self.esperar(|a| a.quadro.is_some());
            f.destroy();
            r?;
            if self.a.quadro != Some(true) {
                return Ok(None);
            }
            let rgb = matches!(formato, F::Xbgr8888 | F::Abgr8888);
            let im = de_4_bytes(self.mem.as_mut().unwrap().bytes(), w as usize, h as usize, w as usize * 4, rgb);
            let im = endireitar(im, self.a.giro);
            (self.w, self.h) = (im.w as i32, im.h as i32);
            Ok(Some(im))
        })();
        s.destroy();
        let _ = self.fila.flush();
        r
    }

    fn enviar(&mut self, ev: &[InputEvent]) -> Res<()> {
        self.mouse.emit(ev).map_err(|e| Erro::Tela(format!("mouse virtual: {e}")))
    }
}

/// Só a posição do mouse na tela inteira, sem depender de janela nenhuma (o painel usa pra ser arrastado).
pub(crate) struct Rato {
    fila: EventQueue<Avisos>,
    a: Avisos,
    _cursor: ExtImageCopyCaptureCursorSessionV1,
    monitor: u32,
}

impl Rato {
    pub fn novo() -> Option<Self> {
        let con = Connection::connect_to_env().ok()?;
        let (globais, mut fila) = registry_queue_init::<Avisos>(&con).ok()?;
        let q = fila.handle();
        let mut a = Avisos::default();
        let ger: ExtImageCopyCaptureManagerV1 = globais.bind(&q, 1..=1, ()).ok()?;
        let fontes: ExtOutputImageCaptureSourceManagerV1 = globais.bind(&q, 1..=1, ()).ok()?;
        let seat: wl_seat::WlSeat = globais.bind(&q, 1..=1, ()).ok()?;
        let saidas: Vec<wl_output::WlOutput> = globais.contents().with_list(|l| {
            l.iter()
                .filter(|g| g.interface == "wl_output")
                .map(|g| globais.registry().bind(g.name, g.version.min(2), &q, ()))
                .collect()
        });
        fila.roundtrip(&mut a).ok()?;
        let saida = monitor_principal(&saidas, &a.cantos)?.0;
        let fonte = fontes.create_source(saida, &q, ());
        let cursor = ger.create_pointer_cursor_session(&fonte, &seat.get_pointer(&q, ()), &q, ());
        fila.roundtrip(&mut a).ok()?;
        Some(Rato { fila, a, _cursor: cursor, monitor: saida.id().protocol_id() })
    }

    pub fn onde(&mut self) -> Option<Ponto> {
        self.fila.roundtrip(&mut self.a).ok()?;
        self.a.mouse_na_tela(self.monitor)
    }
}

impl Sistema for Wayland {
    fn captura(&mut self) -> Res<Img> {
        for _ in 0..3 {
            if let Some(i) = self.tentar()? {
                return Ok(i);
            }
        }
        Err(erro("a captura falhou"))
    }

    fn ir(&mut self, x: i32, y: i32) -> Res<()> {
        let e = |v: i32, m: i32| ((v.clamp(0, m - 1) as f64 + 0.5) / m as f64 * ESCALA as f64) as i32;
        let (x, y) = (e(x, self.w), e(y, self.h));
        let t = EventType::ABSOLUTE.0;
        self.enviar(&[
            InputEvent::new(t, AbsoluteAxisCode::ABS_X.0, x),
            InputEvent::new(t, AbsoluteAxisCode::ABS_Y.0, y),
        ])
    }

    fn botao(&mut self, apertado: bool) -> Res<()> {
        self.enviar(&[InputEvent::new(EventType::KEY.0, KeyCode::BTN_LEFT.0, apertado as i32)])
    }

    fn posicao(&mut self) -> Option<Ponto> {
        self.fila.roundtrip(&mut self.a).ok()?;
        self.a.mouse_na_tela(self.monitor)
    }

    fn origem(&self) -> Ponto {
        self.canto
    }

    fn tamanho(&self) -> (i32, i32) {
        (self.w, self.h)
    }
}

// ---------- eventos ----------
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Avisos {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_output::WlOutput, ()> for Avisos {
    fn event(a: &mut Self, o: &wl_output::WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let id = o.id().protocol_id();
        match e {
            wl_output::Event::Geometry { x, y, transform, .. } => {
                a.cantos.retain(|c| c.0 != id);
                a.cantos.push((id, (x, y)));
                if let WEnum::Value(g) = transform {
                    a.monitor(id).1 = g;
                }
            }
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => {
                let m = a.monitor(id);
                (m.2, m.3) = (width, height);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Avisos {
    fn event(a: &mut Self, _: &ExtImageCopyCaptureSessionV1, e: sessao::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            sessao::Event::BufferSize { width, height } => a.tamanho = (width, height),
            sessao::Event::ShmFormat { format: WEnum::Value(f) } => a.formatos.push(f),
            sessao::Event::Done => a.pronto = true,
            sessao::Event::Stopped => a.parou = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Avisos {
    fn event(a: &mut Self, _: &ExtImageCopyCaptureFrameV1, e: quadro::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            quadro::Event::Transform { transform: WEnum::Value(g) } => a.giro = g,
            quadro::Event::Ready => a.quadro = Some(true),
            quadro::Event::Failed { .. } => a.quadro = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for Avisos {
    fn event(a: &mut Self, _: &ExtImageCopyCaptureCursorSessionV1, e: cursor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            cursor::Event::Position { x, y } => a.mouse = Some((x, y)),
            cursor::Event::Leave => a.mouse = None,
            _ => {}
        }
    }
}

delegate_noop!(Avisos: ignore wl_shm::WlShm);
delegate_noop!(Avisos: ignore wl_buffer::WlBuffer);
delegate_noop!(Avisos: ignore wl_seat::WlSeat);
delegate_noop!(Avisos: ignore wl_pointer::WlPointer);
delegate_noop!(Avisos: wl_shm_pool::WlShmPool);
delegate_noop!(Avisos: ExtImageCopyCaptureManagerV1);
delegate_noop!(Avisos: ExtImageCaptureSourceV1);
delegate_noop!(Avisos: ExtOutputImageCaptureSourceManagerV1);

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn monitor_girado() {
        // tela 3x2:  1 2 3 / 4 5 6
        let im = |w: usize, v: &[u8]| Img { w, h: v.len() / w, d: v.iter().map(|x| [*x; 3]).collect() };
        for (g, w, print) in [
            (Giro::Normal, 3, [1, 2, 3, 4, 5, 6]),
            (Giro::_90, 2, [3, 6, 2, 5, 1, 4]),
            (Giro::_180, 3, [6, 5, 4, 3, 2, 1]),
            (Giro::_270, 2, [4, 1, 5, 2, 6, 3]),
            (Giro::Flipped, 3, [3, 2, 1, 6, 5, 4]),
            (Giro::Flipped180, 3, [4, 5, 6, 1, 2, 3]),
        ] {
            let r = endireitar(im(w, &print), g);
            // o mesmo vale pra um ponto: o pixel 3 fica em cima, na direita
            let i = print.iter().position(|v| *v == 3).unwrap();
            assert_eq!(desvirar(((i % w) as i32, (i / w) as i32), g, w as i32, (6 / w) as i32), (2, 0), "{g:?}");
            assert_eq!((r.w, r.d.iter().map(|p| p[0]).collect::<Vec<_>>()), (3, vec![1, 2, 3, 4, 5, 6]), "{g:?}");
        }
    }
}
