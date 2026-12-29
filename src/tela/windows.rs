//! Windows: captura pelo GDI e mouse pelo próprio sistema.
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{de_4_bytes, Sistema};
use crate::imagem::Img;
use crate::leitor::Ponto;
use crate::util::{Erro, Res};

pub fn preparar() {
    // SAFETY: só avisa o Windows que a gente trabalha em pixels de verdade
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub struct Win;

fn tamanho() -> (i32, i32) {
    // SAFETY: consulta sem efeito
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

impl Win {
    pub fn novo() -> Res<Self> {
        Ok(Win)
    }
}

impl Sistema for Win {
    fn captura(&mut self) -> Res<Img> {
        let (w, h) = tamanho();
        let mut b = vec![0u8; w as usize * h as usize * 4];
        // SAFETY: todo objeto do GDI é conferido, usado e devolvido aqui; b tem espaço pra w*h pixels de 4 bytes
        let ok = unsafe {
            let tela = GetDC(null_mut());
            let mem = CreateCompatibleDC(tela);
            let bmp = CreateCompatibleBitmap(tela, w, h);
            let velho = SelectObject(mem, bmp);
            let copiou = BitBlt(mem, 0, 0, w, h, tela, 0, 0, SRCCOPY | CAPTUREBLT) != 0;
            SelectObject(mem, velho);
            let mut i: BITMAPINFO = std::mem::zeroed();
            i.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            i.bmiHeader.biWidth = w;
            i.bmiHeader.biHeight = -h; // de cima pra baixo
            i.bmiHeader.biPlanes = 1;
            i.bmiHeader.biBitCount = 32;
            let n = GetDIBits(mem, bmp, 0, h as u32, b.as_mut_ptr().cast(), &mut i, DIB_RGB_COLORS);
            DeleteObject(bmp);
            DeleteDC(mem);
            ReleaseDC(null_mut(), tela);
            copiou && n == h
        };
        if !ok {
            return Err(Erro::Tela("o Windows não deixou capturar a tela (bloqueada?)".into()));
        }
        Ok(de_4_bytes(&b, w as usize, h as usize, w as usize * 4, false))
    }

    fn ir(&mut self, x: i32, y: i32) -> Res<()> {
        let (w, h) = tamanho();
        let e = |v: i32, m: i32| ((v as i64 * 65536 + 32768) / m as i64) as i32;
        // SAFETY: chamada simples, sem ponteiros
        unsafe { mouse_event(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, e(x, w), e(y, h), 0, 0) };
        Ok(())
    }

    fn botao(&mut self, apertado: bool) -> Res<()> {
        // SAFETY: chamada simples, sem ponteiros
        unsafe { mouse_event(if apertado { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }, 0, 0, 0, 0) };
        Ok(())
    }

    fn posicao(&mut self) -> Option<Ponto> {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: p vive durante a chamada
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }

    fn origem(&self) -> Ponto {
        (0, 0)
    }

    fn tamanho(&self) -> (i32, i32) {
        tamanho()
    }
}

pub fn barra() -> Option<[i32; 4]> {
    let classe: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    let zero = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let (mut r, mut f) = (zero, zero);
    // SAFETY: os ponteiros apontam pra variáveis locais vivas
    unsafe {
        let b = FindWindowW(classe.as_ptr(), std::ptr::null());
        if b.is_null() || GetWindowRect(b, &mut r) == 0 {
            return None;
        }
        let (w, h) = tamanho();
        if GetWindowRect(GetForegroundWindow(), &mut f) != 0
            && f.left <= 0 && f.top <= 0 && f.right >= w && f.bottom >= h && f.bottom - f.top <= h
        {
            return None; // jogo em tela cheia, por cima da barra
        }
    }
    Some([r.left, r.top, r.right, r.bottom])
}
