//! Bot de UNO. Abre e segue o menu.
//! Parar: joga o mouse num canto da tela (PC), fecha o painel ou Ctrl+C.
use std::sync::Arc;

use uno::auto::{ensinar_popup, lembrar_botao, Ajuda, BotAuto};
use uno::bot::Bot;
use uno::calibrar as c;
use uno::cerebro::{decidir, descrever, nucleos, Memoria, Pedido};
use uno::imagem::gravar_img;
use uno::janela::marcar;
use uno::leitor::{Leitor, Ponto};
use uno::motor::*;
use uno::painel::{rodar_com_painel, Estado};
use uno::tela::{self, Modo, Tela};
use uno::util::*;
use uno::visao::Perfil;

/// UNO físico ou qualquer jogo: você digita, ele aconselha.
fn manual() -> Res<()> {
    println!("Cartas: vm5 am0 vdpula azinverte vm+2 coringa +4   (vm=vermelho am=amarelo vd=verde az=azul)");
    let n = perguntar("Quantos adversários? [1] ").parse().unwrap_or(1usize).clamp(1, 9);
    let mem = Memoria::nova(n);
    let ler = |mao: &str| -> Result<(Vec<Carta>, Carta, u8, Vec<usize>), String> {
        let mao: Vec<Carta> = mao.split_whitespace().map(carta).collect::<Result<_, _>>()?;
        let m = perguntar("Mesa (se for coringa/+4, põe a cor junto: 'coringa az'): ").to_lowercase();
        let mut m = m.split_whitespace();
        let topo = carta(m.next().ok_or("faltou a carta da mesa")?)?;
        let cor = if topo < 52 {
            topo / 13
        } else {
            let t = m.next().ok_or("faltou a cor do coringa (vm am vd az)")?;
            CORES.iter().position(|c| *c == t).ok_or(format!("não conheço a cor '{t}'"))? as u8
        };
        let q = perguntar("Cartas de cada adversário, na ordem de jogar: ");
        let q: Vec<usize> = q.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if q.len() != n || q.iter().any(|x| *x < 1 || *x > 60) {
            return Err(format!("preciso de {n} número(s), de 1 pra cima"));
        }
        Ok((mao, topo, cor, q))
    };
    loop {
        let mao = perguntar("\nSua mão (vazio = sair): ");
        if mao.is_empty() {
            return Ok(());
        }
        match ler(&mao) {
            Err(e) => println!("Ops: {e}"),
            Ok((mao, topo, cor, q)) => {
                let mut r = Pedido::novo(&mao, cor, valor_de(topo), &q, &mem);
                (r.tempo, r.topo) = (2.5, Some(topo));
                let (op, r) = decidir(&r, &mut fastrand::Rng::new(), None, None);
                println!("\n  JOGA: {}", descrever(op).to_uppercase());
                for (v, o) in r {
                    if let Some(v) = v {
                        println!("    {:>5}  {}", pct(v), descrever(o));
                    }
                }
            }
        }
    }
}

const MENU: &str = "
===== BOT UNO =====
 1  JOGAR (automático, sem calibrar nada)
 2  Só mostrar a melhor jogada (automático, não clica)
 3  Ensinar um botão (monte, UNO ou popup), se ele não achar sozinho
 4  Mostrar o que ele está vendo
 5  Modo manual (UNO físico: você digita as cartas)
 6  Avançado: calibração manual (baralho muito diferente)
 0  Sair";

const MENU_AV: &str = "
-- calibração manual --
 1  Jogar   2  Só mostrar   3  Calibrar jogo novo   4  Ensinar cartas da mão
 5  Rotular o que não reconheceu   6  Ensinar popup   7  Seletor de cor   8  Testar   0  Voltar";

fn onde() -> Modo {
    let r = perguntar("Onde está o jogo? 1 = neste PC (Steam/site)  2 = celular/emulador via ADB  [1] ");
    if r == "2" { Modo::Adb } else { Modo::Pc }
}

/// Pede pro usuário mostrar um lugar da tela. PC: só parar o mouse em cima.
fn apontar(t: &mut dyn Tela, modo: Modo, oque: &str, falar: &dyn Fn(&str)) -> Res<Option<Ponto>> {
    if modo == Modo::Pc {
        falar(&format!("*** Preciso do {oque}. Põe o mouse em cima dele no jogo e espera 5 segundos ***"));
        dormir(5.0);
        if let Some(p) = t.posicao() {
            return Ok(Some(p));
        }
        falar("não consigo ver onde está o mouse; marca na janela que abriu");
    }
    let im = t.captura()?;
    Ok(marcar(&im, oque).map(c::meio))
}

fn automatico(so_mostra: bool) -> Res<()> {
    let modo = onde();
    let n = perguntar("Quantos adversários? [1] ").parse().unwrap_or(1usize).clamp(1, 9);
    tela::preparar(); // antes de abrir a janela, senão a escala do Windows bagunça
    println!("Abrindo o painel. Arrasta ele pra um canto que NÃO fique em cima do jogo.\n\
              Parar: mouse num canto da tela, ou fecha o painel.");
    rodar_com_painel("Bot UNO", move |estado: Arc<Estado>| {
        let t = tela::abrir(modo)?;
        let ajuda: Ajuda = Box::new(move |t, oque, e| apontar(t, modo, oque, &|m| e.escrever(m)));
        let mut bot = BotAuto::novo(t, n, so_mostra, modo, estado.clone(), Some(ajuda));
        estado.escrever(format!("turbo: pensando em {} núcleos", nucleos()));
        estado.fase("começo em 4 segundos, volta pro jogo");
        dormir(4.0);
        bot.rodar()
    });
    Ok(())
}

fn ensinar() -> Res<()> {
    let modo = onde();
    let q = perguntar("1 = monte  2 = botão UNO  3 = botão de popup que ele deve clicar sempre (ex: não desafiar +4): ");
    let (k, oque) = match q.as_str() {
        "1" => ("monte", "MONTE DE COMPRA"),
        "2" => ("uno", "BOTÃO UNO"),
        "3" => ("popup", "BOTÃO DO POPUP"),
        _ => return Ok(()),
    };
    let mut t = tela::abrir(modo)?;
    let Some(p) = apontar(t.as_mut(), modo, oque, &|m| println!("{m}"))? else { return Ok(()) };
    if k == "popup" {
        t.descansar(5 + p.0 / 2, 5 + p.1 / 2)?;
        dormir(0.5);
        ensinar_popup(&t.captura()?, p).map_err(Erro::Fatal)?;
    } else {
        let im = t.captura()?;
        lembrar_botao(modo, (im.w, im.h), k, p);
    }
    println!("Aprendido!");
    Ok(())
}

fn mostrar() -> Res<()> {
    let mut t = tela::abrir(onde())?;
    println!("Vai pro jogo, capturo em 4 s...");
    dormir(4.0);
    let mut im = t.captura()?;
    let mut l = Leitor::default();
    match l.ler(&im) {
        None => println!("Não achei cartas na mão."),
        Some(e) => {
            let (monte, botao) = (l.monte(&im, e.mesa.as_ref()), l.botao_uno(&im, None));
            println!("mão : {}", nomes(&e.cartas()));
            println!("mesa: {} | cor atual: {}", e.mesa.map_or("não achei", |m| SIMBOLOS[m.s as usize]),
                     e.cor.map_or("não sei", |c| CORES_NOME[c as usize]));
            for m in &e.mao {
                im.disco(m.x, m.y, 8, c::ROXO);
                im.texto(&nome(m.c), m.x - 20, m.y + 34, 24.0, 0.6, c::ROXO);
            }
            if let Some(m) = e.mesa {
                im.anel(m.x as i32, m.y as i32, 14, 3, [255, 255, 0]);
            }
            for (i, p) in monte.iter().enumerate() {
                im.texto(&format!("monte?{}", i + 1), p.0, p.1, 24.0, 0.6, [0, 255, 255]);
            }
            if let Some((p, _)) = botao {
                im.texto("botao UNO", p.0, p.1, 24.0, 0.6, [0, 255, 0]);
            }
        }
    }
    let cam = pasta().join("teste.png");
    gravar_img(&cam, &im).map_err(Erro::Fatal)?;
    println!("Imagem marcada salva em {}", cam.display());
    Ok(())
}

fn avancado() -> Res<()> {
    println!("{MENU_AV}");
    let o = perguntar("> ");
    if !["1", "2", "3", "4", "5", "6", "7", "8"].contains(&o.as_str()) {
        return Ok(());
    }
    let nome_p = perguntar("Nome do perfil (ex: steam, site, mobile): ").to_lowercase();
    if nome_p.is_empty() || !nome_p.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        println!("Só letras, números, - e _.");
        return Ok(());
    }
    if o == "3" {
        return c::calibrar(&nome_p);
    }
    let mut p = Perfil::novo(&nome_p);
    if p.reg("mao").is_none() {
        println!("Esse perfil não existe ainda, usa a opção 3 daqui.");
        return Ok(());
    }
    if o == "5" {
        return c::rotular(&p);
    }
    let mut t = tela::abrir(c::modo_do(&p))?;
    match o.as_str() {
        "4" => c::aprender(&mut p, t.as_mut()),
        "6" => c::aprender_popup(&mut p, t.as_mut()),
        "7" => c::seletor(&mut p, t.as_mut()),
        "8" => c::testar(&p, t.as_mut()),
        _ => {
            let im = t.captura()?;
            if p.d["tela"] != serde_json::json!([im.w, im.h]) {
                println!("A resolução mudou desde a calibração! Volta pra {} ou calibra de novo.", p.d["tela"]);
                return Ok(());
            }
            println!("Começando em 4 s, volta pro jogo. (Ctrl+C fecha o programa)");
            dormir(4.0);
            Bot::novo(p, t, o == "2").rodar()
        }
    }
}

fn main() {
    #[cfg(windows)]
    // SAFETY: só troca o terminal pra UTF-8, pros acentos saírem certos
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleOutputCP(65001);
        windows_sys::Win32::System::Console::SetConsoleCP(65001);
    }
    loop {
        println!("{MENU}");
        let Some(o) = perguntar_opt("> ") else { return };
        let r = match o.as_str() {
            "0" | "" => return,
            "1" => automatico(false),
            "2" => automatico(true),
            "3" => ensinar(),
            "4" => mostrar(),
            "5" => manual(),
            "6" => avancado(),
            _ => Ok(()),
        };
        match r {
            Ok(()) => {}
            Err(Erro::FailSafe) => println!("\nParado (mouse no canto)."),
            Err(e) => println!("\nNão deu: {e}"),
        }
    }
}
