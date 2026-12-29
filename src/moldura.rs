//! Só no Windows: janela transparente por cima do jogo, que desenha os quadros e deixa o clique passar.
use std::ptr::{null, null_mut};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::painel::{Estado, Quadro};
use crate::util::dormir;

/// Esta cor vira transparente.
const CHAVE: COLORREF = 0x030201;
const VERDE: COLORREF = 0x50b93f;
const AMARELO: COLORREF = 0x60ccf2;
const ESCURO: COLORREF = 0x17110d;

fn largo(t: &str) -> Vec<u16> {
    t.encode_utf16().chain([0]).collect()
}

pub fn ligar(e: Arc<Estado>) {
    std::thread::spawn(move || {
        // SAFETY: a janela nasce, é usada e morre nesta thread
        unsafe {
            let Some(j) = abrir() else { return };
            let mut ultimo: Vec<Quadro> = vec![];
            while !e.parou() {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                let mut q = e.ver().molduras.clone();
                q.sort_by_key(|q| q.melhor); // a melhor por último, por cima das outras
                if q != ultimo {
                    desenhar(j, &q);
                    ultimo = q;
                }
                dormir(0.05);
            }
            DestroyWindow(j);
        }
    });
}

/// Clique atravessa a janela, e os prints não enxergam ela (senão o bot leria a própria moldura).
unsafe fn abrir() -> Option<HWND> {
    let (classe, inst) = (largo("BotUnoMoldura"), GetModuleHandleW(null()));
    let mut c: WNDCLASSW = std::mem::zeroed();
    c.lpfnWndProc = Some(DefWindowProcW);
    c.hInstance = inst;
    c.lpszClassName = classe.as_ptr();
    RegisterClassW(&c); // na segunda vez já existe, tudo bem
    let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let estilo = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    let j = CreateWindowExW(estilo, classe.as_ptr(), classe.as_ptr(), WS_POPUP, 0, 0, w, h, null_mut(), null_mut(), inst, null());
    if j.is_null() {
        return None;
    }
    SetLayeredWindowAttributes(j, CHAVE, 0, LWA_COLORKEY);
    SetWindowDisplayAffinity(j, WDA_EXCLUDEFROMCAPTURE); // Windows 10 2004 ou mais novo
    ShowWindow(j, SW_SHOWNOACTIVATE);
    desenhar(j, &[]);
    Some(j)
}

unsafe fn pintar(dc: HDC, r: [i32; 4], cor: COLORREF) {
    let p = CreateSolidBrush(cor);
    FillRect(dc, &RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }, p);
    DeleteObject(p);
}

unsafe fn desenhar(j: HWND, qs: &[Quadro]) {
    let dc = GetDC(j);
    pintar(dc, [0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)], CHAVE);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, ESCURO);
    for q in qs {
        let (cor, l, tam) = if q.melhor { (VERDE, 5, 13) } else { (AMARELO, 2, 10) };
        // por fora da carta, pra não encostar no número
        let [a, b, c, d] = q.r;
        let e = l + l / 2;
        pintar(dc, [a - e, b - e, c + e, b - e + l], cor);
        pintar(dc, [a - e, d + e - l, c + e, d + e], cor);
        pintar(dc, [a - e, b - e, a - e + l, d + e], cor);
        pintar(dc, [c + e - l, b - e, c + e, d + e], cor);
        let t = largo(&format!("{}{}", if q.melhor { "★ " } else { "" }, q.texto));
        let n = t.len() as i32 - 1;
        let nome = largo("Segoe UI");
        // antialias misturaria o texto com a cor transparente, mas ele fica sobre a etiqueta lisa
        let fonte = CreateFontW(-tam * 4 / 3, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, 0, 0, nome.as_ptr());
        let velha = SelectObject(dc, fonte);
        let mut s = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, t.as_ptr(), n, &mut s);
        let (x, y) = ((a + c - s.cx) / 2, b - 8 - tam - s.cy / 2);
        pintar(dc, [x - 4, y - 1, x + s.cx + 4, y + s.cy + 1], cor);
        TextOutW(dc, x, y, t.as_ptr(), n);
        SelectObject(dc, velha);
        DeleteObject(fonte);
    }
    ReleaseDC(j, dc);
}
