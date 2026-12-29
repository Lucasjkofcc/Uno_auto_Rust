//! Ensina o bot a enxergar um jogo. Você só desenha retângulos com o mouse.
use serde_json::json;

use crate::imagem::*;
use crate::janela::{marcar, rotular as janela_rotular};
use crate::leitor::Ponto;
use crate::motor::*;
use crate::tela::{abrir, Modo, Tela};
use crate::util::*;
use crate::visao::{Perfil, Visao};

fn f(e: String) -> Erro {
    Erro::Fatal(e)
}

pub fn meio(r: Ret) -> Ponto {
    (r[0] + r[2] / 2, r[1] + r[3] / 2)
}

fn capturar(t: &mut dyn Tela, msg: &str) -> Res<Img> {
    perguntar(&format!("\n>> {msg}\n   Aperta ENTER aqui e volta pro jogo (4 segundos)... "));
    dormir(4.0);
    let im = t.captura()?;
    println!("   capturado!");
    Ok(im)
}

/// Marca dentro de um recorte ampliado (pra símbolo pequeno).
fn zoom(im: &Img, titulo: &str) -> Option<Ret> {
    let e = (1200 / im.w.max(1)).clamp(1, 6);
    marcar(&ampliar(im, im.w * e, im.h * e), titulo).map(|r| r.map(|v| v / e as i32))
}

fn textos(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

pub fn modo_do(p: &Perfil) -> Modo {
    if p.d["modo"] == "adb" { Modo::Adb } else { Modo::Pc }
}

pub fn calibrar(nome: &str) -> Res<()> {
    let mut p = Perfil::novo(nome);
    let adb = perguntar("Onde roda? 1 = PC (Steam/site)  2 = celular/emulador via ADB: ") == "2";
    p.d["modo"] = json!(if adb { "adb" } else { "pc" });
    p.d["adversarios"] = json!(perguntar("Quantos adversários? [1] ").parse::<u32>().unwrap_or(1).clamp(1, 9));
    let mut t = abrir(modo_do(&p))?;
    let t = t.as_mut();

    let im = capturar(t, "Deixa o jogo na SUA VEZ, com as cartas na mão visíveis")?;
    p.d["tela"] = json!([im.w, im.h]);
    for (k, txt) in [
        ("mao", "FAIXA DOS CANTOS DE CIMA da mão: larga (a mão pode crescer), pegando só os símbolos pequenos do topo"),
        ("mesa", "CARTA DA MESA: só o símbolo grande do meio, com uma folguinha"),
    ] {
        // pular duas vezes seguidas = desistiu
        let r = marcar(&im, txt).or_else(|| {
            println!("   essa é obrigatória! (pula de novo pra desistir)");
            marcar(&im, txt)
        });
        let Some(r) = r else {
            println!("   calibração cancelada, nada foi salvo.");
            return Ok(());
        };
        p.d["regioes"][k] = json!(r);
    }
    let mut opcionais = vec![
        ("turno".to_string(), "SINAL DE QUE É SUA VEZ: algo que muda quando é a vez de outro (brilho, seta, avatar, timer)".to_string()),
        ("cor_ativa".into(), "COR ATUAL: o indicador que mostra a cor depois de um coringa (pula se não tem)".into()),
    ];
    for i in 0..p.adversarios() {
        opcionais.push((format!("contador{i}"),
                        format!("NÚMERO DE CARTAS do adversário {} (1 = quem joga depois de você). Pula se não aparece", i + 1)));
    }
    for (k, txt) in opcionais {
        if let Some(r) = marcar(&im, &txt) {
            p.d["regioes"][k] = json!(r);
        }
    }
    for (k, txt) in [
        ("comprar", "MONTE DE COMPRA"),
        ("uno", "BOTÃO UNO (pula se não aparece agora)"),
        ("passar", "BOTÃO PASSAR (pula se não tem)"),
        ("neutro", "um LUGAR VAZIO pra descansar o mouse"),
    ] {
        if let Some(r) = marcar(&im, txt) {
            p.d["pontos"][k] = json!(meio(r));
        }
    }
    p.salvar().map_err(f)?;
    if let Some(r) = p.reg("turno") {
        p.add_molde("turno", "meu", &im.recorte(r)).map_err(f)?;
        let im2 = capturar(t, "Agora deixa na vez de OUTRO jogador")?;
        p.add_molde("turno", "outro", &im2.recorte(r)).map_err(f)?;
    }
    if perguntar("\nConsegue abrir a ESCOLHA DE COR agora (jogar um coringa)? s/n: ").to_lowercase().starts_with('s') {
        seletor(&mut p, t)?;
    } else {
        println!("   Beleza, depois roda a opção 'seletor de cor'. Sem isso ele não joga coringa.");
    }
    aprender(&mut p, t)
}

pub fn seletor(p: &mut Perfil, t: &mut dyn Tela) -> Res<()> {
    let im = capturar(t, "Deixa a janela de ESCOLHER COR aberta")?;
    for (i, c) in CORES_NOME.iter().enumerate() {
        if let Some(r) = marcar(&im, &format!("botão {}", c.to_uppercase())) {
            p.d["pontos"][format!("cor{i}")] = json!(meio(r));
        }
    }
    p.salvar().map_err(f)
}

pub fn aprender(p: &mut Perfil, t: &mut dyn Tela) -> Res<()> {
    println!("\n=== MOLDES DA MÃO ===\nRecorta o símbolo pequeno do canto de cada carta, bem justo e sem pegar a carta vizinha.");
    println!("Precisa de UM de cada (qualquer cor): {}", SIMBOLOS.join(" "));
    loop {
        let tem = p.moldes("mao");
        let falta: Vec<&str> = SIMBOLOS.iter().copied().filter(|s| !tem.iter().any(|t| t.0 == *s)).collect();
        println!("\nFaltam: {}", if falta.is_empty() { "nenhum, tudo pronto!".into() } else { falta.join(" ") });
        if perguntar("Capturar a mão agora? s/n: ").to_lowercase() != "s" {
            return Ok(());
        }
        let Some(r) = p.reg("mao") else { return Ok(()) };
        let faixa = capturar(t, "Mostra a sua mão")?.recorte(r);
        while let Some(r) = zoom(&faixa, "um símbolo por vez; C quando acabar") {
            let im = faixa.recorte(r);
            let s = janela_rotular(&im, "qual é? (0-9 pula inverte +2 coringa +4; vazio = nenhum)", &textos(&SIMBOLOS));
            if let Some(s) = s.filter(|s| !s.is_empty()) {
                p.add_molde("mao", &s, &im).map_err(f)?;
                println!("   aprendi: {s}");
            }
        }
    }
}

pub fn aprender_popup(p: &mut Perfil, t: &mut dyn Tela) -> Res<()> {
    let im = capturar(t, "Deixa o popup aberto (ex: 'Desafiar +4?')")?;
    if let Some(r) = marcar(&im, "o botão que o bot deve clicar SEMPRE que aparecer") {
        p.add_molde("popup", "botao", &im.recorte(r)).map_err(f)?;
        println!("   ok, aprendido.");
    }
    Ok(())
}

/// Mostra o que o bot não reconheceu e pergunta o que era.
pub fn rotular(p: &Perfil) -> Res<()> {
    let numeros: Vec<String> = (1..=40).map(|i| i.to_string()).collect();
    for (tipo, val) in [("mesa", textos(&SIMBOLOS)), ("contador", numeros)] {
        let d = p.dir.join("duvidas").join(tipo);
        let mut fs: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).collect();
        fs.sort();
        for cam in fs {
            if let Some(im) = ler_img(&cam) {
                let Some(s) = janela_rotular(&im, &format!("[{tipo}] o que é isso? (vazio = lixo)"), &val) else {
                    println!("Parei aqui; o resto fica pra depois.");
                    return Ok(());
                };
                if !s.is_empty() {
                    p.add_molde(tipo, &s, &im).map_err(f)?;
                }
            }
            let _ = std::fs::remove_file(cam);
        }
    }
    println!("Tudo rotulado.");
    Ok(())
}

pub const ROXO: [u8; 3] = [255, 0, 255];

/// Mostra o que ele está vendo, sem clicar em nada.
pub fn testar(p: &Perfil, t: &mut dyn Tela) -> Res<()> {
    let mut im = capturar(t, "Deixa o jogo na tela")?;
    let v = Visao::nova(p);
    let (mao, m) = (v.ler_mao(p, &im), v.ler_mesa(p, &im));
    let l: Vec<String> = mao.iter().map(|c| format!("{}({:.2})", nome(c.c), c.p)).collect();
    println!("   mão : {}", if l.is_empty() { "nada".into() } else { l.join(" ") });
    println!("   mesa: {} cor {} ({:.2})", m.s.map_or("???", |s| SIMBOLOS[s as usize]),
             m.cor.map_or("???", |c| CORES_NOME[c as usize]), m.conf);
    let cont: Vec<String> =
        v.contadores(p, &im).iter().map(|c| c.map_or("?".into(), |c| c.to_string())).collect();
    println!("   minha vez: {} | cartas dos adversários: {}", if v.minha_vez(p, &im) { "sim" } else { "não" }, cont.join(" "));
    for c in &mao {
        im.anel(c.x, c.y, 14, 2, ROXO);
        im.texto(&nome(c.c), c.x - 20, c.y - 18, 20.0, 0.5, ROXO);
    }
    if let Some(o) = p.d["regioes"].as_object() {
        for r in o.keys().filter_map(|k| p.reg(k)) {
            im.moldura(r, 2, [0, 255, 0]);
        }
    }
    let cam = p.dir.join("teste.png");
    gravar_img(&cam, &im).map_err(f)?;
    println!("   imagem marcada em: {}", cam.display());
    Ok(())
}
