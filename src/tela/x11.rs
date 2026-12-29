//! Linux com X11: captura pela janela raiz e mouse pela extensão XTEST.
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, MOTION_NOTIFY_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::{de_4_bytes, Sistema};
use crate::imagem::Img;
use crate::leitor::Ponto;
use crate::util::{Erro, Res};

pub struct X11 {
    c: RustConnection,
    raiz: u32,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    rgb: bool,
}

fn erro(e: impl std::fmt::Display) -> Erro {
    Erro::Tela(format!("X11: {e}"))
}

impl X11 {
    pub fn novo() -> Res<Self> {
        let (c, n) = x11rb::connect(None).map_err(|e| Erro::Fatal(format!("não consegui falar com o X11: {e}")))?;
        let t = &c.setup().roots[n];
        let (raiz, mut r) = (t.root, (0, 0, t.width_in_pixels, t.height_in_pixels));
        if let Ok(m) = c.randr_get_monitors(raiz, true).map_err(erro)?.reply() {
            if let Some(m) = m.monitors.iter().find(|m| m.primary).or(m.monitors.first()) {
                r = (m.x, m.y, m.width, m.height);
            }
        }
        c.xtest_get_version(2, 2).map_err(erro)?.reply()
            .map_err(|_| Erro::Fatal("este X11 não tem a extensão XTEST, sem ela não dá pra clicar".into()))?;
        let vis = t.allowed_depths.iter().flat_map(|d| &d.visuals).find(|v| v.visual_id == t.root_visual);
        let vermelho_baixo = vis.is_some_and(|v| v.red_mask == 0xff);
        let rgb = vermelho_baixo == (c.setup().image_byte_order == ImageOrder::LSB_FIRST);
        Ok(X11 { raiz, x: r.0, y: r.1, w: r.2, h: r.3, rgb, c })
    }

    fn evento(&self, tipo: u8, det: u8, x: i16, y: i16) -> Res<()> {
        self.c.xtest_fake_input(tipo, det, 0, self.raiz, x, y, 0).map_err(erro)?.check().map_err(erro)
    }
}

impl Sistema for X11 {
    fn captura(&mut self) -> Res<Img> {
        let i = self
            .c
            .get_image(ImageFormat::Z_PIXMAP, self.raiz, self.x, self.y, self.w, self.h, !0)
            .map_err(erro)?
            .reply()
            .map_err(erro)?;
        let (w, h) = (self.w as usize, self.h as usize);
        if i.data.len() != w * h * 4 {
            return Err(Erro::Fatal(format!("tela com {} bits de cor; preciso de 24 ou 32", i.depth)));
        }
        Ok(de_4_bytes(&i.data, w, h, w * 4, self.rgb))
    }

    fn ir(&mut self, x: i32, y: i32) -> Res<()> {
        self.evento(MOTION_NOTIFY_EVENT, 0, x as i16 + self.x, y as i16 + self.y)
    }

    fn botao(&mut self, apertado: bool) -> Res<()> {
        self.evento(if apertado { BUTTON_PRESS_EVENT } else { BUTTON_RELEASE_EVENT }, 1, 0, 0)
    }

    fn posicao(&mut self) -> Option<Ponto> {
        let p = self.c.query_pointer(self.raiz).ok()?.reply().ok()?;
        Some(((p.root_x - self.x) as i32, (p.root_y - self.y) as i32))
    }

    fn origem(&self) -> Ponto {
        (self.x as i32, self.y as i32)
    }

    fn tamanho(&self) -> (i32, i32) {
        (self.w as i32, self.h as i32)
    }
}
