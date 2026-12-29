//! Modo automático: acha mão, mesa, monte, seletor de cor e botão UNO sozinho.
use std::path::PathBuf;
use std::sync::Arc;

use fastrand::Rng;
use serde_json::{json, Value};

use crate::cerebro::*;
use crate::imagem::*;
use crate::leitor::*;
use crate::motor::*;
use crate::painel::{esconder, painel_visivel, Estado, Pensador, Quadro};
use crate::tela::{barra_do_windows, Modo, Tela};
use crate::util::*;

fn arq() -> PathBuf {
    pasta().join("aprendido.json")
}

fn pasta_popup() -> PathBuf {
    pasta().join("popups")
}

fn metade(m: &Cinza) -> Cinza {
    redimensionar(m, (m.w / 2).max(1), (m.h / 2).max(1))
}

fn carregar_popups() -> Vec<Cinza> {
    let mut fs: Vec<PathBuf> =
        std::fs::read_dir(pasta_popup()).into_iter().flatten().flatten().map(|f| f.path()).collect();
    fs.sort();
    fs.iter().filter_map(|f| ler_img(f)).map(|i| metade(&i.cinza())).collect()
}

pub fn ensinar_popup(im: &Img, p: Ponto) -> Result<(), String> {
    std::fs::create_dir_all(pasta_popup()).map_err(|e| e.to_string())?;
    let z = im.faixa(p.0 - 50, p.1 - 22, p.0 + 50, p.1 + 22);
    gravar_img(&pasta_popup().join(format!("{}.png", carimbo())), &z)
}

/// Quantas de cada carta.
pub type Conta = [u8; 54];

fn contar(cs: &[Carta]) -> Conta {
    let mut r = [0; 54];
    for c in cs {
        r[*c as usize] += 1;
    }
    r
}

fn soma(c: &Conta) -> usize {
    c.iter().map(|v| *v as usize).sum()
}

/// O que tem em `a` e não tem em `b`.
fn menos(a: &Conta, b: &Conta) -> Conta {
    std::array::from_fn(|i| a[i].saturating_sub(b[i]))
}

fn cartas_de(c: &Conta) -> Vec<Carta> {
    (0..54u8).flat_map(|i| std::iter::repeat_n(i, c[i as usize] as usize)).collect()
}

/// A cor que mais tenho (a primeira que aparece, no empate).
fn mais_comum(cores: impl Iterator<Item = u8>) -> Option<u8> {
    let mut q = [0usize; 4];
    cores.for_each(|c| q[c as usize] += 1);
    let m = *q.iter().max().unwrap();
    if m == 0 { None } else { (0..4).find(|&k| q[k as usize] == m) }
}

fn cor_boa(cartas: &[Carta]) -> u8 {
    mais_comum(cartas.iter().filter(|c| **c < 52).map(|c| c / 13)).unwrap_or(0)
}

fn longe(a: Ponto, b: Ponto) -> f64 {
    ((a.0 - b.0).abs() + (a.1 - b.1).abs()) as f64
}

/// O que aprendi sobre posições de botões, por tipo de jogo e resolução.
struct Posicoes(Value);

impl Posicoes {
    fn ler() -> Self {
        let v = std::fs::read_to_string(arq()).ok().and_then(|t| serde_json::from_str(&t).ok());
        Posicoes(v.filter(Value::is_object).unwrap_or(json!({})))
    }

    fn chave(modo: Modo, forma: (usize, usize)) -> String {
        format!("v2_{}_{}x{}", modo.chave(), forma.0, forma.1)
    }

    fn pega(&self, modo: Modo, forma: (usize, usize), k: &str) -> Option<Ponto> {
        let p = self.0.get(Self::chave(modo, forma))?.get(k)?;
        Some((p.get(0)?.as_i64()? as i32, p.get(1)?.as_i64()? as i32))
    }

    fn poe(&mut self, modo: Modo, forma: (usize, usize), k: &str, p: Ponto) {
        let c = Self::chave(modo, forma);
        if !self.0[&c].is_object() {
            self.0[&c] = json!({});
        }
        self.0[&c][k] = json!([p.0, p.1]);
        if let Err(e) = std::fs::write(arq(), self.0.to_string()) {
            println!("não consegui guardar o que aprendi: {e}");
        }
    }
}

/// Guarda a posição de um botão sem precisar do bot (menu "ensinar").
pub fn lembrar_botao(modo: Modo, forma: (usize, usize), k: &str, p: Ponto) {
    Posicoes::ler().poe(modo, forma, k, p);
}

/// Tudo que entra na decisão. É copiado pra thread que pensa, e a cópia vai pro lixo depois.
#[derive(Clone)]
struct Saber {
    n: usize,
    tempo: f64,
    mem: Memoria,
    qtds: Vec<usize>,
    /// cartas viradas do adversário, contadas na tela (só no 1x1)
    contadas: Option<usize>,
    contadas_antes: Option<usize>,
    /// minha última jogada: (carta, cor)
    joguei: Option<(Carta, u8)>,
    mudancas: usize,
    sentido: i32,
    cor_pedida: Option<u8>,
    comprada: Option<Carta>,
    compras_ok: bool,
    /// dá pra comprar tendo jogada? descobre jogando
    compra_livre: bool,
    falhas: [u8; 54],
    /// cores que o jogo já recusou com este coringa na mesa
    cores_fora: [bool; 4],
    tentativas: u32,
    cores: CorAprendida,
}

/// Onde olhar na imagem pra descobrir a cor atual.
#[derive(Clone, Copy)]
struct Onde {
    y_mao: f64,
    caixa: Zona,
}

type Decisao = (Op, Ranking, u8);

impl Saber {
    fn limpar(&mut self) {
        self.falhas = [0; 54];
        self.tentativas = 0;
        self.comprada = None;
        self.compras_ok = false;
        self.cores_fora = [false; 4];
    }

    fn falhou(&self) -> bool {
        self.falhas.iter().any(|f| *f > 0)
    }

    /// Entre a minha jogada e a minha vez: quem jogou perdeu 1, quem não jogou comprou 1.
    fn estimar_adversarios(&mut self) {
        let Some((c, cor)) = self.joguei.take() else { return };
        let mut ordem: Vec<usize> = (0..self.n).collect();
        if self.sentido != 1 {
            ordem.reverse();
        }
        match valor_de(c) {
            v @ (MAIS2 | MAIS4) => {
                let i = ordem.remove(0);
                let k = if v == MAIS2 { 2 } else { 4 };
                self.qtds[i] += k;
                self.mem.ganhou_cartas(i, k);
            }
            PULA => drop(ordem.remove(0)),
            INVERTE if self.n == 1 => drop(ordem.remove(0)),
            _ => {}
        }
        for (j, i) in ordem.into_iter().enumerate() {
            if j < self.mudancas {
                self.qtds[i] = (self.qtds[i] - 1).max(1);
            } else if self.n == 1 {
                if let (Some(a), Some(b)) = (self.contadas, self.contadas_antes) {
                    if a <= b {
                        continue; // a tela mostra que ele não comprou
                    }
                }
                self.qtds[i] += 1;
                self.mem.comprou_e_passou(i, cor);
            } else {
                self.qtds[i] += 1;
                self.mem.ganhou_cartas(i, 1);
            }
        }
    }

    /// O que dá pra contar na tela vale mais que a estimativa.
    fn acertar_contagem(&mut self) {
        if let Some(c) = self.contadas {
            if c > self.qtds[0] {
                self.mem.ganhou_cartas(0, c - self.qtds[0]);
            }
            self.qtds = vec![c];
            self.contadas_antes = Some(c);
        }
    }

    fn pensar(&mut self, im: &Img, e: &mut Leitura, onde: Onde, pronto: Option<Decisao>, est: &Estado, parar: Option<&dyn Fn() -> bool>) -> Decisao {
        self.estimar_adversarios();
        self.acertar_contagem();
        let m = e.mesa.expect("só pensa com a mesa lida");
        if m.coringa() {
            if let Some(c) = self.cores.ler(im, onde.y_mao, onde.caixa) {
                e.cor = Some(c);
            }
        } else if let Some(c) = m.cor {
            self.cores.aprender(im, onde.y_mao, c, onde.caixa);
        }
        // decisões sem simulação mexem no estado (ex: zerar falhas), então essas são refeitas na hora
        match pronto {
            Some(p) if !p.1.is_empty() => p,
            _ => self.decidir(e, est, parar),
        }
    }

    fn simular(&self, r: Pedido, est: &Estado, parar: Option<&dyn Fn() -> bool>) -> (Op, Ranking) {
        let r = Pedido { tempo: self.tempo, ..r };
        let progresso = |n: u64, gasto: f64, limite: f64, disputa: Vec<(f64, Op, bool)>| {
            if parar.is_some_and(|p| p()) {
                return; // esta conta já não interessa: não bagunça o painel
            }
            est.com(|d| {
                d.total += if n > d.sims { n - d.sims } else { n };
                (d.sims, d.gasto, d.limite, d.pensando) = (n, gasto, limite, true);
                d.opcoes = disputa.into_iter().map(|(v, o, vivo)| (Some(v), o, vivo)).collect();
            })
        };
        est.com(|d| d.sims = 0);
        let x = decidir(&r, &mut Rng::new(), Some(&progresso), parar);
        if !parar.is_some_and(|p| p()) {
            est.com(|d| d.pensando = false);
        }
        x
    }

    fn decidir(&mut self, e: &Leitura, est: &Estado, parar: Option<&dyn Fn() -> bool>) -> Decisao {
        let cartas = e.cartas();
        let m = e.mesa.expect("só decide com a mesa lida");
        let valor = if m.coringa() { carta_com(m.s, 0) } else { m.s };
        let mut cor = e.cor.or(self.cor_pedida);
        if m.coringa() && cor.is_none_or(|c| self.cores_fora[c as usize]) {
            // não dá pra ver a cor (ou li errado): tenta a que mais tenho entre as que sobraram
            let sobra = |k: &u8| !self.cores_fora[*k as usize];
            cor = mais_comum(cartas.iter().filter(|c| **c < 52).map(|c| c / 13).filter(sobra)).or((0..4).find(sobra));
        }
        let cor = cor.unwrap_or(0);
        let boas: Vec<Carta> = cartas.iter().copied().filter(|c| self.falhas[*c as usize] < 2).collect();
        let mut js = jogaveis(&boas, cor, valor, false);
        if !jogaveis(&cartas, cor, valor, false).contains(&MAIS4) {
            js.retain(|c| *c != MAIS4);
        }
        if self.tentativas > 0 && !self.compras_ok {
            // nem comprar funcionou: ou não é minha vez, ou chutei a cor errada. Testa uma por uma
            let resto = cartas.iter().copied().filter(|c| self.falhas[*c as usize] < 1);
            if let Some(c) = resto.max_by_key(|c| (Some(*c) == self.comprada, *c < 52, *c)) {
                return (Op::Jogar(c, if c < 52 { c / 13 } else { cor_boa(&cartas) }), vec![], cor);
            }
            self.falhas = [0; 54];
            self.cores_fora = [false; 4];
            self.tentativas = 0;
            return (Op::Cego, vec![], cor);
        }
        if js.is_empty() {
            if !self.falhou() {
                // mede a chance de ganhar mesmo sem ter escolha
                let r = Pedido { avaliar: true, ..Pedido::novo(&cartas, cor, valor, &self.qtds, &self.mem) };
                return (Op::Comprar, self.simular(r, est, parar).1, cor);
            }
            return (Op::Comprar, vec![], cor);
        }
        if let Some(c) = self.comprada.filter(|c| js.contains(c)) {
            // acabei de comprar: só ela pode sair agora
            if cartas.len() > 1 && c >= 52 {
                let r = Pedido { comprada: Some(c), ..Pedido::novo(&cartas, cor, valor, &self.qtds, &self.mem) };
                let r = self.simular(r, est, parar).1;
                if let Some(op) = r.iter().map(|x| x.1).find(|o| o.carta().is_some()) {
                    return (op, r, cor);
                }
            }
            return (Op::Jogar(c, if c < 52 { c / 13 } else { 0 }), vec![], cor);
        }
        let (mut q, mut mem) = (self.qtds.clone(), self.mem.clone());
        if self.sentido == -1 {
            q.reverse();
            mem = mem.invertida();
        }
        let r = Pedido { avaliar: true, ..Pedido::novo(&cartas, cor, valor, &q, &mem) };
        let (mut op, r) = self.simular(r, est, parar);
        let serve = |o: &Op| o.carta().is_some_and(|c| js.contains(&c));
        if (op == Op::Comprar && !self.compra_livre) || (op != Op::Comprar && !serve(&op)) {
            op = r.iter().map(|x| x.1).find(serve).unwrap_or(Op::Comprar);
        }
        (op, r, cor)
    }
}

/// Se isto não mudou, a jogada pensada antes continua valendo.
#[derive(Clone, PartialEq)]
struct Situacao {
    mao: Conta,
    mesa: (u8, Option<u8>),
    cor: Option<u8>,
    cor_pedida: Option<u8>,
    mudancas: usize,
    sentido: i32,
    contadas: Option<usize>,
    comprada: Option<Carta>,
    compra_livre: bool,
    tentativas: u32,
    falhas: [u8; 54],
    cores_fora: [bool; 4],
}

/// Pede pro usuário apontar um lugar da tela.
pub type Ajuda = Box<dyn FnMut(&mut dyn Tela, &str, &Estado) -> Res<Option<Ponto>>>;

/// O que aconteceu num passo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Passo {
    Procurando,
    Espera,
    Popup,
    Cor,
    Nova,
    Mostrou,
    Agiu(Op),
}

pub struct BotAuto {
    pub t: Box<dyn Tela>,
    modo: Modo,
    so_mostra: bool,
    estado: Arc<Estado>,
    ajuda: Option<Ajuda>,
    l: Leitor,
    s: Saber,
    pos: Posicoes,
    popups: Vec<Cinza>,
    vez: VezAprendida,
    erros_vez: u32,
    minha_vez: Option<bool>,
    pensador: Option<Pensador<Situacao, Decisao>>,
    /// jogada que já está nas molduras
    mostrada: Option<Situacao>,
    /// última vez que tentei ler uma tela escurecida
    clareei: f64,
    /// botão UNO em forma de '1' colorido, quando o jogo tem
    botao_1: Option<Ponto>,
    /// até quando uma janela de cor é resposta ao meu clique
    janela_ate: f64,
    /// a tela de antes de eu comprar
    im_compra: Option<Arc<Img>>,
    /// a tela de quando eu tinha 3+ cartas
    antes_uno: Option<Arc<Img>>,
    sem_monte: u32,
    achou_jogo: bool,
    visto: f64,
    mesa: Option<(u8, Option<u8>)>,
    mao: Option<Conta>,
    /// quando a mesa ou a mão mudou pela última vez
    desde: f64,
    /// minha mão depois da última ação minha
    ref_mao: Option<Conta>,
    bati: bool,
    sumiu: bool,
    sem_mao_desde: Option<f64>,
    /// coringa jogado cuja janela de cor ainda não apareceu: (cor, tela de antes, até quando)
    pendente: Option<(u8, Arc<Img>, f64)>,
}

/// Segundos sem nada mudar = deve ser minha vez.
const QUIETO: f64 = 1.5;

fn forma(im: &Img) -> (usize, usize) {
    (im.w, im.h)
}

impl BotAuto {
    pub fn novo(t: Box<dyn Tela>, n_adv: usize, so_mostra: bool, modo: Modo, estado: Arc<Estado>, ajuda: Option<Ajuda>) -> Self {
        BotAuto {
            t,
            modo,
            so_mostra,
            estado,
            ajuda,
            l: Leitor::default(),
            s: Saber {
                n: n_adv,
                tempo: 1.2,
                mem: Memoria::nova(n_adv),
                qtds: vec![7; n_adv],
                contadas: None,
                contadas_antes: None,
                joguei: None,
                mudancas: 0,
                sentido: 1,
                cor_pedida: None,
                comprada: None,
                compras_ok: false,
                compra_livre: true,
                falhas: [0; 54],
                cores_fora: [false; 4],
                tentativas: 0,
                cores: CorAprendida::default(),
            },
            pos: Posicoes::ler(),
            popups: carregar_popups(),
            vez: VezAprendida::default(),
            erros_vez: 0,
            minha_vez: None,
            pensador: None,
            mostrada: None,
            clareei: f64::MIN,
            botao_1: None,
            janela_ate: 0.0,
            im_compra: None,
            antes_uno: None,
            sem_monte: 0,
            achou_jogo: false,
            visto: agora(),
            mesa: None,
            mao: None,
            desde: agora(),
            ref_mao: None,
            bati: false,
            sumiu: false,
            sem_mao_desde: None,
            pendente: None,
        }
    }

    fn log(&self, t: impl AsRef<str>) {
        self.estado.escrever(t);
    }

    fn nova_rodada(&mut self) {
        let s = &mut self.s;
        s.mem.nova_rodada();
        s.qtds = vec![7; s.n];
        (s.contadas, s.contadas_antes, s.joguei, s.cor_pedida) = (None, None, None, None);
        (s.mudancas, s.sentido) = (0, 1);
        s.limpar();
        (self.mesa, self.mao, self.antes_uno, self.ref_mao, self.pendente) = (None, None, None, None, None);
        (self.bati, self.sumiu, self.sem_mao_desde) = (false, false, None);
        self.desde = agora();
    }

    fn lembrado(&self, k: &str, im: &Img) -> Option<Ponto> {
        self.pos.pega(self.modo, forma(im), k)
    }

    fn lembrar(&mut self, k: &str, p: Ponto, im: &Img) {
        self.pos.poe(self.modo, forma(im), k, p);
    }

    /// Print da tela sem o painel (ele não pode ler a si mesmo).
    fn captura(&mut self) -> Res<Arc<Img>> {
        if self.estado.parou() {
            return Err(Erro::Parado);
        }
        let mut im = self.t.captura()?;
        if self.modo == Modo::Pc {
            let canto = self.t.origem();
            if let Some(z) = barra_do_windows() {
                esconder(&mut im, z, canto);
            }
            let ret = self.estado.ver().ret;
            if let Some(z) = ret {
                if cfg!(windows) || painel_visivel(&im, z, canto) {
                    esconder(&mut im, z, canto);
                }
            }
        }
        Ok(Arc::new(im))
    }

    fn clicar(&mut self, p: Ponto) -> Res<()> {
        if self.estado.parou() {
            return Err(Erro::Parado);
        }
        let r = self.t.clicar(p.0, p.1);
        if cfg!(target_os = "linux") {
            // aqui o print enxerga as molduras, e o conserto dele esconderia parte do que o clique abriu (janela de cor)
            self.estado.com(|d| d.molduras.clear());
        }
        r
    }

    /// O motivo da jogada, em português, a partir dos números que ele calculou.
    fn explicar(&self, e: &Leitura, op: Op, r: &Ranking) -> String {
        let nums: Vec<(f64, Op)> = r.iter().filter_map(|(v, o)| v.map(|v| (v, *o))).collect();
        let (c, k) = match op {
            Op::Cego => {
                return "Nenhuma carta que eu li foi aceita. Vou testar onde parece ter carta que não consegui ler.".into()
            }
            Op::Comprar if nums.len() < 2 => {
                let c = nums.first().map(|n| format!(" Chance de ganhar a rodada: {}.", pct(n.0))).unwrap_or_default();
                return format!("Não tenho nada que sirva nesta mesa, então compro.{c}");
            }
            Op::Comprar => return format!("Comprar vence mais ({}) do que gastar um coringa agora.", pct(nums[0].0)),
            Op::Passar => return "Prefiro guardar a carta que comprei.".into(),
            Op::Jogar(c, k) => (c, k),
        };
        let mut t = String::new();
        if e.mao.len() == 1 {
            t += "É a última carta: bati!";
        } else if nums.len() < 2 {
            t += if self.s.comprada == Some(c) { "Acabei de comprar e ela serve." } else { "É a única jogada possível." };
            if let Some(n) = nums.first() {
                t += &format!(" Chance de ganhar a rodada: {}.", pct(n.0));
            }
        } else {
            let d = nums[0].0 - nums[1].0;
            t += &format!("{} vence {} das partidas simuladas; {}, {}. ", descrever(nums[0].1), pct(nums[0].0),
                          descrever(nums[1].1), pct(nums[1].0));
            t += if d < 0.015 { "Quase empate, tanto faz." } else if d < 0.05 { "Vantagem pequena." } else { "Vantagem clara." };
        }
        if c >= 52 && e.mao.len() > 1 {
            t += &format!(" Peço {} porque é a cor que mais me ajuda depois.", CORES_NOME[k as usize]);
        }
        let menor = *self.s.qtds.iter().min().unwrap();
        if menor <= 2 {
            t += &format!(" Atenção: acho que tem adversário com {menor} carta(s).");
        }
        if self.s.n == 1 {
            let sem: Vec<&str> = (0..4).filter(|&k| self.s.mem.limite[0][k] == 0).map(|k| CORES_NOME[k]).collect();
            if !sem.is_empty() {
                t += &format!(" Ele comprou sem jogar, então não tem {}.", sem.join(" nem "));
            }
        }
        t
    }

    // ---------- observar ----------
    fn olhar(&mut self) -> Res<(Arc<Img>, Option<Leitura>)> {
        let im = self.captura()?;
        let Some(e) = self.l.ler(&im) else {
            self.sem_mao_desde.get_or_insert(agora());
            return Ok((im, None));
        };
        if self.sem_mao_desde.is_some_and(|t| agora() - t > 1.2) && self.pendente.is_none() {
            self.sumiu = true; // a mão ficou fora da tela: pode ter trocado de partida
        }
        self.sem_mao_desde = None;
        let mao = contar(&e.cartas());
        if self.mao != Some(mao) {
            self.desde = agora();
            self.mao = Some(mao);
        }
        if let Some(m) = &e.mesa {
            if self.mesa != Some(m.chave()) {
                self.desde = agora();
                if self.mesa.is_some() {
                    self.s.mudancas += 1;
                    if m.s == INVERTE && self.s.n > 1 {
                        self.s.sentido = -self.s.sentido;
                    }
                }
                self.mesa = Some(m.chave());
                self.l.pos_mesa = Some((m.x, m.y));
                self.s.mem.saiu(m.carta());
                self.s.limpar();
                self.s.cor_pedida = None;
            }
        }
        Ok((im, Some(e)))
    }

    /// Trocou de rodada? Confere com a tela parada, porque na distribuição as cartas chegam uma a uma.
    /// Numa mesma rodada, entre duas ações minhas a mão só CRESCE (+2, +4, castigo do UNO).
    fn partida_nova(&self) -> bool {
        let (Some(r), Some(mao)) = (&self.ref_mao, &self.mao) else { return false };
        let (novas, perdidas, total) = (soma(&menos(mao, r)), soma(&menos(r, mao)), soma(mao));
        total >= 5
            && ((self.bati && novas >= 4)              // soltei a última carta e apareceu mão de novo
                || (perdidas >= 1 && novas >= 5)       // sumiu carta que eu não joguei e veio um monte
                || (perdidas >= 2 && novas >= 3 && total >= 7)
                || (self.sumiu && (novas >= 5 || perdidas >= 2))
                || novas >= 9)
    }

    fn contar_adversario(&mut self, im: &Img, e: &Leitura) {
        if let (1, Some(m)) = (self.s.n, &e.mesa) {
            let g = self.l.g;
            if let Some(c) = contar_viradas(im, 4.7 * g, 7.3 * g, m.y, m.x) {
                self.s.contadas = Some(c);
            }
        }
    }

    // ---------- agir ----------
    /// Espera a mão mudar. Devolve a última imagem e a mão nova, se mudou.
    fn esperar(&mut self, antes: &Conta, limite: f64) -> Res<(Arc<Img>, Option<Conta>)> {
        let fim = agora() + limite;
        loop {
            dormir(0.15);
            let im = self.captura()?;
            match self.l.ler(&im) {
                Some(e) => {
                    let m = contar(&e.cartas());
                    if m != *antes {
                        return Ok((im, Some(m)));
                    }
                }
                // a última carta saiu: acabou a rodada
                None if soma(antes) == 1 && agora() > fim - 1.0 => return Ok((im, Some([0; 54]))),
                None => {}
            }
            if agora() >= fim {
                return Ok((im, None));
            }
        }
    }

    fn descansar(&mut self, im: &Img) -> Res<()> {
        self.t.descansar(im.w as i32 / 2, ((self.l.y() - 2.2 * self.l.g) as i32).max(5))
    }

    /// Onde ficam mão, mesa e monte: mudam o tempo todo, então não servem de sinal de vez.
    fn zonas(&self, im: &Img) -> Vec<Zona> {
        let g = self.l.g;
        let mut z = vec![[0.0, self.l.y() - g, im.w as f64, im.h as f64]];
        let monte = self.lembrado("monte", im).map(|p| (p.0 as f64, p.1 as f64));
        for p in self.l.pos_mesa.into_iter().chain(monte) {
            z.push([p.0 - 3.0 * g, p.1 - 5.0 * g, p.0 + 6.0 * g, p.1 + 9.0 * g]);
        }
        z.extend(self.estado.ver().ret.map(|r| r.map(f64::from)));
        z
    }

    /// Janela de cor parada no lugar. A rodinha de cores que só enfeita fica crescendo e piscando.
    fn seletor_firme(&mut self, im: &Img, im0: Option<Arc<Img>>) -> Res<Option<[Ponto; 4]>> {
        let im0 = im0.or(self.antes_uno.clone());
        let Some(a) = achar_seletor(im, self.l.g, im0.as_deref()) else { return Ok(None) };
        for _ in 0..2 {
            dormir(0.3);
            let i = self.captura()?;
            match achar_seletor(&i, self.l.g, im0.as_deref()) {
                Some(b) if (0..4).all(|k| longe(a[k], b[k]) <= 5.0) => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(a))
    }

    fn escolher_cor(&mut self, cor: u8, im0: &Img, limite: f64) -> Res<bool> {
        let (fim, mut ant) = (agora() + limite, None::<[Ponto; 4]>);
        while agora() < fim {
            dormir(0.2);
            let i = self.captura()?;
            let s = achar_seletor(&i, self.l.g, Some(im0));
            // espera a janelinha parar de se mexer antes de clicar
            if let (Some(s), Some(a)) = (s, ant) {
                if (0..4).all(|k| longe(s[k], a[k]) < 4.0) {
                    self.clicar(s[cor as usize])?;
                    self.janela_ate = 0.0;
                    return Ok(true);
                }
            }
            ant = s;
        }
        Ok(false)
    }

    /// Botão UNO, desde que não seja o verso do monte (que também tem 'UNO' escrito).
    fn achar_uno(&mut self, im: &Img) -> Option<Ponto> {
        let (m, g) = (self.lembrado("monte", im), self.l.g);
        let p = self.l.botao_uno(im, self.antes_uno.as_deref());
        if let Some((p, true)) = p {
            self.botao_1 = Some(p);
            return Some(p);
        }
        if self.botao_1.is_some() {
            return self.botao_1; // já vi o botão '1' neste jogo: ele só está apagado, não é outra coisa na tela
        }
        let no_monte = |p: &Ponto| {
            m.is_some_and(|m| ((p.0 - m.0).abs() as f64) < 5.0 * g && ((p.1 - m.1).abs() as f64) < 5.0 * g)
        };
        p.map(|p| p.0).into_iter().chain(self.lembrado("uno", im)).find(|p| !no_monte(p))
    }

    /// Aperta o UNO algumas vezes: cedo demais (na animação) o jogo ignora.
    fn gritar_uno(&mut self) -> Res<()> {
        let (fim, mut apertou) = (agora() + 3.2, 0);
        while agora() < fim && apertou < 4 {
            let im = self.captura()?;
            if let Some(p) = self.achar_uno(&im) {
                self.clicar(p)?;
                apertou += 1;
                self.lembrar("uno", p, &im);
            }
            dormir(0.45);
        }
        self.log(if apertou > 0 { "   UNO!" } else { "   não achei o botão UNO (se o jogo tiver, ensina na opção 3)" });
        Ok(())
    }

    /// O que acendeu perto da mesa depois que comprei: costuma ser o botão de passar.
    fn botoes_acesos(&self, im: &Img, e: &Leitura) -> Vec<Ponto> {
        let g = self.l.g;
        let (Some(a), Some(m)) = (self.im_compra.as_ref().filter(|a| a.mesma_forma(im)), &e.mesa) else { return vec![] };
        let (w, h) = (4.6 * g, 7.0 * g);
        let (cx, cy) = (m.x - 0.5 * g + w / 2.0, m.y - 0.5 * g + h / 2.0);
        let mut d = Cinza::nova(im.w, im.h, [0]);
        for ((o, p), q) in d.d.iter_mut().zip(&a.d).zip(&im.d) {
            o[0] = (0..3).any(|k| p[k].abs_diff(q[k]) > 26) as u8;
        }
        d.pintar(0, (self.l.y() - 1.5 * g) as i32, im.w as i32, im.h as i32, [0]);
        d.pintar((cx - w / 2.0) as i32, (cy - h / 2.0) as i32, (cx + w / 2.0) as i32, (cy + h / 2.0) as i32, [0]);
        let d = abrir(im.w, im.h, &mascara_de(&d, |v| v > 0), 2, 2);
        let mut r: Vec<(f64, Ponto)> = manchas(im.w, im.h, &dilatar(im.w, im.h, &d, 3, 3), true)
            .into_iter()
            .filter(|s| {
                let (sw, sh) = (s.w as f64, s.h as f64);
                g < sh && sh < 5.0 * g && g < sw && sw < 9.0 * g && s.area as f64 > 0.35 * sw * sh
                    && (s.cy - cy).abs() < 1.3 * h && (s.cx - cx).abs() < 6.0 * w
            })
            .map(|s| ((s.cx - cx).abs() + (s.cy - cy).abs(), (s.cx as i32, s.cy as i32)))
            .collect();
        r.sort_by(|a, b| a.0.total_cmp(&b.0));
        let r: Vec<Ponto> = r.into_iter().take(3).map(|x| x.1).collect();
        match self.lembrado("passar", im) {
            Some(l) if r.iter().any(|p| longe(*p, l) < 1.5 * g) => vec![l],
            _ => r,
        }
    }

    /// Acabou minha ação sem carta jogada: não dá pra deduzir nada dos adversários.
    fn fim_sem_jogada(&mut self) {
        (self.s.joguei, self.s.mudancas) = (None, 0);
        self.desde = agora();
    }

    /// Já comprei e prefiro não jogar: aperta o botão de passar, se este jogo tiver.
    fn passar(&mut self, im: &Img, e: &Leitura) -> Res<bool> {
        for p in self.botoes_acesos(im, e) {
            self.estado.fase("jogando: passar a vez");
            self.clicar(p)?;
            self.descansar(im)?;
            dormir(0.5);
            let im2 = self.captura()?;
            let z = |i: &Img| i.faixa(p.0 - 5, p.1 - 5, p.0 + 6, p.1 + 6);
            let compra = self.im_compra.clone().unwrap();
            if dif_media(&z(&im2), &z(&compra)) < dif_media(&z(&im2), &z(im)) {
                self.lembrar("passar", p, im); // apagou: era ele mesmo
                self.log("   passei a vez");
                (self.s.comprada, self.s.compras_ok, self.s.tentativas, self.im_compra) = (None, false, 0, None);
                self.fim_sem_jogada();
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn jogar(&mut self, im: &Arc<Img>, e: &Leitura, c: Carta, cor: u8) -> Res<()> {
        let antes = contar(&e.cartas());
        let n = e.mao.len();
        let na_mesa_coringa = e.mesa.is_some_and(|m| m.coringa());
        let Some(alvo) = e.mao.iter().filter(|m| m.c == c).max_by(|a, b| a.p.total_cmp(&b.p)).copied() else {
            return Ok(());
        };
        if n == 2 {
            // tem jogo que só aceita UNO antes de soltar a carta
            if let Some(p) = self.achar_uno(im) {
                self.clicar(p)?;
                dormir(0.15);
            }
        }
        self.clicar((alvo.x, alvo.y))?;
        self.janela_ate = agora() + 9.0; // se abrir janela de cor agora, é resposta ao meu clique
        // adversário rápido grita antes de mim e eu compro 2: aperta já, sem esperar a tela confirmar
        if let (2, true, Some(p)) = (n, c < 52, self.botao_1) {
            for _ in 0..2 {
                dormir(0.2);
                self.clicar(p)?;
            }
        }
        self.descansar(im)?;
        if c >= 52 && n > 1 {
            if self.escolher_cor(cor, im, 4.0)? {
                self.s.cor_pedida = Some(cor);
            } else {
                self.pendente = Some((cor, im.clone(), agora() + 25.0)); // se a janela aparecer depois, resolve
                self.log("   a janela de cor não abriu");
            }
        }
        let limite = if na_mesa_coringa && c < 52 { 1.6 } else { 2.5 };
        if self.esperar(&antes, limite)?.1.is_none() {
            if self.minha_vez == Some(true) {
                self.erros_vez += 1; // o sinal dizia que era minha vez e o jogo recusou
            }
            let f = &mut self.s.falhas[c as usize];
            *f = f.saturating_add(1);
            if na_mesa_coringa && c < 52 && (e.cor.is_none() || *f >= 2) {
                self.s.cores_fora[c as usize / 13] = true;
            }
            self.log(format!("   {} não saiu (talvez não seja minha vez ainda)", nome(c)));
            if c >= 52 {
                self.s.cor_pedida = None;
            }
            self.desde = agora();
            return Ok(());
        }
        self.erros_vez = self.erros_vez.saturating_sub(1);
        let s = simbolo_de(c);
        // no 1x1 a vez volta pra mim: não ensina nada
        let repete = self.s.n == 1 && matches!(valor_de(c), PULA | INVERTE | MAIS2 | MAIS4);
        if n > 1 && self.minha_vez != Some(false) {
            let fora = self.zonas(im);
            self.vez.anotar(im, true, &fora);
            if !repete {
                dormir(0.25);
                let dep = self.captura()?;
                if self.l.ler(&dep).and_then(|e| e.mesa).is_some_and(|m| m.s == s) {
                    self.vez.anotar(&dep, false, &fora); // ninguém jogou ainda
                }
            }
        }
        if n == 2 {
            self.gritar_uno()?;
        }
        (self.s.joguei, self.s.mudancas) = (Some((c, cor)), 0);
        self.s.mem.saiu(c);
        self.mesa = Some((s, if c >= 52 { None } else { Some(c / 13) }));
        self.mao = Some(menos(&antes, &contar(&[c])));
        (self.ref_mao, self.bati) = (self.mao, n == 1);
        if s == INVERTE && self.s.n > 1 {
            self.s.sentido = -self.s.sentido;
        }
        self.desde = agora();
        self.s.limpar();
        Ok(())
    }

    /// Todas as cartas lidas foram recusadas: clica onde parece ter uma carta que não consegui ler.
    fn cego(&mut self, im: &Img, e: &Leitura) -> Res<()> {
        let g = self.l.g;
        let xs: Vec<f64> = e.mao.iter().map(|c| c.x as f64).collect();
        let y = mediana(e.mao.iter().map(|c| c.y as f64)) as i32;
        let antes = contar(&e.cartas());
        let d: Vec<f64> = xs.windows(2).map(|p| p[1] - p[0]).collect();
        let mut ord = d.clone();
        ord.sort_by(f64::total_cmp);
        let passo = if ord.is_empty() {
            4.0 * g
        } else {
            // o quarto mais apertado dos espaços = distância normal entre cartas
            let q = 0.25 * (ord.len() - 1) as f64;
            let i = q as usize;
            ord[i] + (ord[(i + 1).min(ord.len() - 1)] - ord[i]) * q.fract()
        }
        .max(1.0);
        let mut pontos: Vec<f64> = Vec::new();
        for (x, d) in xs.iter().zip(&d) {
            pontos.extend((1..(d / passo).round() as i32).map(|k| x + passo * k as f64));
        }
        pontos.extend([xs[xs.len() - 1] + passo, xs[0] - passo]);
        self.log("   nada foi aceito; deve ter carta que não consegui ler, testando os buracos da mão");
        for x in pontos.into_iter().take(6).filter(|x| *x > 0.0 && *x < im.w as f64) {
            self.clicar((x as i32, y))?;
            self.janela_ate = agora() + 9.0;
            self.descansar(im)?;
            if self.escolher_cor(cor_boa(&e.cartas()), im, 1.2)? {
                dormir(0.5);
            }
            let m0 = self.mesa;
            dormir(0.4);
            self.olhar()?;
            if self.mesa != m0 || self.mao != Some(antes) {
                break;
            }
        }
        if soma(&antes) <= 2 {
            self.gritar_uno()?;
        }
        self.fim_sem_jogada();
        Ok(())
    }

    fn comprar(&mut self, im: &Arc<Img>, e: &Leitura, opcional: bool) -> Res<bool> {
        let antes = contar(&e.cartas());
        let (mut feito, ja_comprei) = (false, self.s.comprada.is_some());
        self.im_compra = Some(im.clone());
        let l = self.lembrado("monte", im);
        let cand: Vec<Ponto> = l.into_iter().chain(self.l.monte(im, e.mesa.as_ref())).collect();
        // monte já conhecido: só ele (se falhar, procura de novo)
        let quantos = if l.is_some() && self.sem_monte < 1 { 1 } else if opcional { 2 } else { 6 };
        for p in cand.into_iter().take(quantos) {
            self.clicar(p)?;
            self.descansar(im)?;
            let Some(mut dep) = self.esperar(&antes, 1.6)?.1.filter(|d| soma(d) > soma(&antes)) else { continue };
            dormir(0.7); // +2/+4 do adversário também aumenta a mão: confere se foi só 1
            let i2 = self.captura()?;
            let e2 = self.l.ler(&i2);
            if let Some(e2) = &e2 {
                dep = contar(&e2.cartas());
            }
            let mesma_mesa = e2.and_then(|e| e.mesa).map(|m| m.s) == e.mesa.map(|m| m.s);
            let novas = cartas_de(&menos(&dep, &antes));
            self.s.comprada = if novas.len() == 1 { Some(novas[0]) } else { None };
            self.log(format!("   comprei: {}", nomes(&novas)));
            self.ref_mao = Some(dep);
            if soma(&dep) == soma(&antes) + 1 && mesma_mesa {
                self.lembrar("monte", p, im);
            }
            self.sem_monte = 0;
            self.mao = Some(dep);
            (self.s.compras_ok, self.s.tentativas, self.s.falhas) = (true, 0, [0; 54]);
            feito = true;
            break;
        }
        if !feito && opcional && ja_comprei {
            self.log("   já comprei nesta vez, não dá pra comprar de novo");
        } else if !feito && opcional {
            self.s.compra_livre = false;
            if l.is_some() {
                self.lembrar("sem_compra", (1, 1), im); // fica guardado pra próxima vez que abrir
            }
            self.log("   esse jogo não deixa comprar tendo jogada, anotado");
        } else if !feito {
            self.s.tentativas += 1;
            self.sem_monte += 1;
            self.s.compras_ok = false;
            self.s.falhas = [0; 54];
            self.s.cores_fora = [false; 4];
            if l.is_none() && self.sem_monte >= 3 {
                if let Some(mut f) = self.ajuda.take() {
                    let p = f(self.t.as_mut(), "MONTE DE COMPRA", &self.estado);
                    self.ajuda = Some(f);
                    if let Some(p) = p? {
                        self.lembrar("monte", p, im);
                    }
                    self.sem_monte = 0;
                }
            }
        }
        self.fim_sem_jogada();
        Ok(feito)
    }

    fn fechar_popup(&mut self, im: &Img) -> Res<bool> {
        let p2 = metade(&im.cinza());
        let achou = self.popups.iter().find_map(|t| {
            if t.h >= p2.h || t.w >= p2.w {
                return None;
            }
            let (v, x, y) = casar_molde(&p2, t).maximo();
            (v > 0.88).then_some((2 * x + t.w as i32, 2 * y + t.h as i32))
        });
        if let Some(p) = achou {
            self.clicar(p)?;
            self.log("   fechei um popup");
            dormir(0.8);
        }
        Ok(achou.is_some())
    }

    fn onde(&self, e: &Leitura) -> Onde {
        let (m, g) = (e.mesa.unwrap(), self.l.g);
        let (w, h) = (4.6 * g, 7.0 * g);
        Onde { y_mao: self.l.y(), caixa: [m.x - 0.8 * g, m.y - 0.8 * g, m.x - 0.6 * g + w, m.y - 0.6 * g + h] }
    }

    /// Pensa em outra thread, com uma cópia do que eu sei: quem olha a tela não para.
    fn pensar_ao_lado(&mut self, chave: Situacao, im: &Arc<Img>, e: &Leitura) {
        if let Some(p) = &self.pensador {
            p.cancelar();
        }
        self.estado.fase("pensando");
        self.estado.com(|d| {
            d.pensando = true;
            d.porque.clear();
        });
        let (mut s, im, mut e, onde, est) = (self.s.clone(), im.clone(), e.clone(), self.onde(e), self.estado.clone());
        self.pensador = Some(Pensador::novo(chave, move |parar| s.pensar(&im, &mut e, onde, None, &est, Some(parar))));
    }

    /// Um quadro em volta de cada carta que dá pra jogar, com a chance de ganhar a rodada.
    fn molduras(&self, im: &Img, e: &Leitura, op: Op, r: &Ranking) {
        let g = self.l.g;
        let (w, h) = (5.0 * g, 7.8 * g);
        // carta -> (chance, opção); coringa fica com a melhor cor
        let mut melhor: Vec<(Carta, Option<f64>, Op)> = Vec::new();
        for (v, o) in r.iter().copied().chain([(None, op)]) {
            if let Some(c) = o.carta() {
                if !melhor.iter().any(|m| m.0 == c) {
                    melhor.push((c, v, o)); // o ranking já vem da melhor pra pior
                }
            }
        }
        let mut q: Vec<Quadro> = Vec::new();
        for (i, m) in e.mao.iter().enumerate() {
            let Some((c, v, o)) = melhor.iter().position(|x| x.0 == m.c).map(|i| melhor.remove(i)) else { continue };
            let (x0, y0) = ((m.x as f64 - g) as i32, (m.y as f64 - 2.05 * g) as i32);
            let ate = e.mao.get(i + 1).map_or(f64::MAX, |p| p.x as f64 - g);
            let mut t = v.map_or("única".to_string(), pct);
            if let (true, Op::Jogar(_, k)) = (c >= 52, o) {
                t += &format!(" {}", CORES_NOME[k as usize]);
            }
            let r = [x0, y0, (x0 as f64 + w).min(ate) as i32, (y0 as f64 + h) as i32];
            q.push(Quadro { r, texto: t, melhor: o == op });
        }
        if op == Op::Comprar || r.iter().any(|x| x.1 == Op::Comprar) {
            let p = self.lembrado("monte", im).or_else(|| self.l.monte(im, e.mesa.as_ref()).first().copied());
            if let Some(p) = p {
                let chance = r.iter().find(|x| x.1 == Op::Comprar).and_then(|x| x.0);
                let (x, y) = (p.0 as f64, p.1 as f64);
                q.push(Quadro {
                    r: [x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0].map(|v| v as i32),
                    texto: format!("comprar {}", chance.map(pct).unwrap_or_default()).trim().into(),
                    melhor: op == Op::Comprar,
                });
            }
        }
        let (dx, dy) = self.t.origem();
        for m in &mut q {
            m.r = [m.r[0] + dx, m.r[1] + dy, m.r[2] + dx, m.r[3] + dy];
        }
        self.estado.com(|d| d.molduras = q);
    }

    fn mostrar_mesa(&self, e: Option<&Leitura>) {
        let Some(e) = e else {
            self.estado.fase("procurando as cartas");
            self.estado.com(|d| d.molduras.clear());
            return;
        };
        let mesa = e.mesa.map_or("não achei".to_string(), |m| {
            let cor = e.cor.or(self.s.cor_pedida).map_or("(cor?)", |c| CORES_NOME[c as usize]);
            format!("{} {cor}", SIMBOLOS[m.s as usize])
        });
        let vez = match self.minha_vez {
            Some(true) => "minha",
            Some(false) => "do adversário",
            None => "ainda aprendendo o sinal",
        };
        let vistas = self.s.mem.total_vistas();
        let eles = match self.s.contadas {
            Some(c) => format!("{c} cartas (contei na tela)"),
            None => self.s.qtds.iter().map(|q| format!("~{q} cartas")).collect::<Vec<_>>().join("  "),
        };
        let linhas = vec![
            ("vez", vez.to_string()),
            ("mesa", mesa),
            ("mão", nomes(&e.cartas())),
            ("contagem", format!("{vistas} cartas já saíram, {} escondidas", 108usize.saturating_sub(vistas + e.mao.len()))),
            ("eles", eles),
        ];
        self.estado.com(|d| d.linhas = linhas);
    }

    fn situacao(&self, e: &Leitura) -> Situacao {
        let m = e.mesa.unwrap();
        Situacao {
            mao: contar(&e.cartas()),
            mesa: (m.s, m.cor),
            cor: e.cor,
            cor_pedida: self.s.cor_pedida,
            mudancas: self.s.mudancas,
            sentido: self.s.sentido,
            contadas: self.s.contadas,
            comprada: self.s.comprada,
            compra_livre: self.s.compra_livre,
            tentativas: self.s.tentativas,
            falhas: self.s.falhas,
            cores_fora: self.s.cores_fora,
        }
    }

    /// Clica na cor e segue o jogo.
    /// A partida pode começar com um coringa na mesa: o jogo pede a cor pra mim antes da primeira jogada.
    /// A mão fica escurecida atrás da janela, então clareia pra ler. Só vale se der pra ver uma mão de verdade.
    fn cor_de_saida(&mut self, im: &Arc<Img>) -> Res<Option<Passo>> {
        if agora() - self.visto < 3.0 || agora() - self.clareei < 1.5 {
            return Ok(None);
        }
        self.clareei = agora();
        let claro = im.mapear(|p| p.map(|v| (v as f32 * 2.5).min(255.0) as u8));
        let mut l = Leitor::default();
        let Some(e) = l.ler(&claro).filter(|e| e.mao.len() >= 3) else { return Ok(None) };
        let g = std::mem::replace(&mut self.l.g, l.g);
        let q = self.seletor_firme(im, None)?;
        self.l.g = g;
        let Some(q) = q else { return Ok(None) };
        let cor = cor_boa(&e.cartas());
        if self.so_mostra {
            self.estado.fase(format!("te mostrando: escolhe {}", CORES_NOME[cor as usize]));
            return Ok(Some(Passo::Mostrou));
        }
        self.achou_jogo = true;
        self.resolver_cor(q, cor).map(Some)
    }

    fn resolver_cor(&mut self, q: [Ponto; 4], cor: u8) -> Res<Passo> {
        self.clicar(q[cor as usize])?;
        self.janela_ate = 0.0;
        self.log(format!("   janela de cor aberta, escolhi {}", CORES_NOME[cor as usize]));
        self.s.cor_pedida = Some(cor);
        (self.desde, self.visto) = (agora(), agora());
        dormir(0.7);
        Ok(Passo::Cor)
    }

    pub fn passo(&mut self) -> Res<Passo> {
        let (im, e) = self.olhar()?;
        if let Some(e) = &e {
            self.contar_adversario(&im, e);
        }
        self.mostrar_mesa(e.as_ref());
        if let (Some((cor, im0, ate)), false) = (self.pendente.clone(), self.so_mostra) {
            if let Some(q) = self.seletor_firme(&im, Some(im0))? {
                self.pendente = None;
                return self.resolver_cor(q, cor);
            }
            if agora() > ate {
                self.pendente = None;
            }
        }
        if !self.popups.is_empty() && !self.so_mostra && self.fechar_popup(&im)? {
            return Ok(Passo::Popup);
        }
        let Some(mut e) = e.filter(|e| e.mesa.is_some()) else {
            let mao = self.mao.filter(|m| soma(m) > 0);
            if let (true, false, Some(mao), true) = (self.achou_jogo, self.so_mostra, mao, agora() < self.janela_ate) {
                if let Some(q) = self.seletor_firme(&im, None)? {
                    // janela de cor aberta e ninguém tratou: escolhe a melhor cor
                    let cor = self.pendente.as_ref().map_or_else(|| cor_boa(&cartas_de(&mao)), |p| p.0);
                    return self.resolver_cor(q, cor);
                }
            }
            if let Some(p) = self.cor_de_saida(&im)? {
                return Ok(p);
            }
            dormir(0.4);
            if agora() - self.visto > 20.0 {
                self.achou_jogo = false;
            }
            return Ok(Passo::Procurando);
        };
        self.visto = agora();
        if !self.achou_jogo {
            // trava de segurança: só clica depois de ver um jogo mesmo
            if e.mao.len() < 3 && agora() - self.desde < 4.0 {
                dormir(0.4); // poucas cartas: exige ficar parado
                return Ok(Passo::Procurando);
            }
            self.achou_jogo = true;
            self.log("achei o jogo!");
        }
        if e.mao.len() >= 3 {
            self.antes_uno = Some(im.clone());
        }
        let nova = self.partida_nova();
        if agora() - self.desde <= 0.5 {
            if nova {
                dormir(0.03);
                return Ok(Passo::Espera); // parece partida nova: confirma antes de jogar
            }
        } else {
            if nova {
                let (vistas, m) = (self.s.mem.total_vistas(), e.mesa.unwrap());
                self.nova_rodada();
                self.mao = Some(contar(&e.cartas()));
                self.ref_mao = self.mao;
                self.mesa = Some(m.chave());
                self.s.mem.saiu(m.carta());
                self.log(format!("--- PARTIDA NOVA: zerei a contagem ({vistas} cartas que eu tinha visto) ---"));
                return Ok(Passo::Nova);
            }
            self.sumiu = false;
            if self.ref_mao.is_none() || (self.so_mostra && agora() - self.desde > 1.3) {
                self.ref_mao = self.mao; // quem joga é você: acompanho a mão como ela está
            }
        }
        if self.lembrado("sem_compra", &im).is_some() {
            self.s.compra_livre = false;
        }
        let chave = self.situacao(&e);
        if let Some(m) = &self.mostrada {
            if self.so_mostra && *m == chave {
                dormir(0.12); // já mostrei esta jogada: deixa a moldura parada até algo mudar
                return Ok(Passo::Mostrou);
            }
            self.mostrada = None;
            self.estado.com(|d| d.molduras.clear());
        }
        let parado = agora() - self.desde;
        self.minha_vez = if self.erros_vez < 3 { self.vez.ler(&im) } else { None };
        // sinal aceso: age quase na hora. Apagado: espera de verdade. Sem saber: 1,5 s parado
        let espera = match self.minha_vez {
            Some(true) => 0.3,
            Some(false) => 6.0,
            None => QUIETO,
        };
        if parado < espera {
            // espera a tela sossegar, mas já vai pensando na jogada
            if parado > 0.1 && self.pensador.as_ref().is_none_or(|p| p.chave != chave) {
                self.pensar_ao_lado(chave, &im, &e);
            } else if self.pensador.is_none() {
                self.estado.fase("vendo se a mesa parou de mudar");
            }
            dormir(0.03);
            return Ok(Passo::Espera);
        }
        let pronto = self.pensador.take().and_then(|p| {
            if p.chave == chave {
                p.esperar()
            } else {
                p.cancelar();
                None
            }
        });
        self.ref_mao = self.mao;
        let onde = self.onde(&e);
        let est = self.estado.clone();
        let (op, r, cor) = self.s.pensar(&im, &mut e, onde, pronto, &est, None);
        let porque = self.explicar(&e, op, &r);
        self.estado.fase(format!("jogando: {}", descrever(op)));
        self.estado.com(|d| {
            (d.pensando, d.porque) = (false, porque);
            d.opcoes = r.iter().map(|(v, o)| (*v, *o, true)).collect();
            if r.is_empty() {
                d.opcoes = vec![(None, op, true)];
            }
            if r.first().is_none_or(|x| x.0.is_none()) {
                d.sims = 0;
            }
        });
        if self.modo == Modo::Pc {
            self.molduras(&im, &e, op, &r);
        }
        self.mostrada = Some(chave);
        self.log(format!("mesa {} {} | mão: {} | eles {}{:?}", SIMBOLOS[e.mesa.unwrap().s as usize], CORES_NOME[cor as usize],
                         nomes(&e.cartas()), if self.s.contadas.is_some() { "" } else { "~" }, self.s.qtds));
        self.log(format!("-> {}   {}", descrever(op), descrever_ranking(&r)));
        if self.so_mostra {
            self.estado.fase(format!("te mostrando: {}", descrever(op)));
            return Ok(Passo::Mostrou);
        }
        match op {
            Op::Cego => self.cego(&im, &e)?,
            Op::Jogar(c, k) => self.jogar(&im, &e, c, k)?,
            Op::Comprar | Op::Passar => {
                if self.s.comprada.is_some() && self.passar(&im, &e)? {
                    return Ok(Passo::Agiu(Op::Passar));
                }
                let segunda = r.iter().map(|x| x.1).find(|o| o.carta().is_some());
                if !self.comprar(&im, &e, segunda.is_some())? {
                    if let Some(Op::Jogar(c, k)) = segunda {
                        let d = descrever(Op::Jogar(c, k));
                        self.log(format!("-> comprar não deu, vou na segunda melhor: {d}"));
                        self.estado.fase(format!("jogando: {d}"));
                        self.estado.com(|d| {
                            d.porque = "O jogo não deixa comprar quando dá pra jogar, então vai a segunda melhor.".into()
                        });
                        self.jogar(&im, &e, c, k)?;
                        return Ok(Passo::Agiu(Op::Jogar(c, k)));
                    }
                }
            }
        }
        Ok(Passo::Agiu(op))
    }

    /// Joga até o painel fechar, o mouse ir pro canto ou a tela falhar várias vezes seguidas.
    pub fn rodar(&mut self) -> Res<()> {
        let (mut erros, mut aviso) = (0, f64::MIN);
        while !self.estado.parou() {
            match self.passo() {
                Ok(p) => {
                    if matches!(p, Passo::Agiu(_)) {
                        self.estado.com(|d| d.molduras.clear()); // já joguei: não deixa a moldura na carta vizinha
                    }
                    erros = 0;
                    if p == Passo::Procurando && agora() - aviso > 8.0 {
                        self.log("procurando as cartas na tela...");
                        aviso = agora();
                    }
                }
                Err(Erro::Tela(x)) if erros < 5 => {
                    erros += 1;
                    self.log(format!("erro: {x}"));
                    dormir(1.0);
                }
                Err(x) => return Err(x),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn bot(n: usize) -> BotAuto {
        struct Nada;
        impl Tela for Nada {
            fn captura(&mut self) -> Res<Img> {
                Err(Erro::Parado)
            }
            fn clicar(&mut self, _: i32, _: i32) -> Res<()> {
                Ok(())
            }
            fn descansar(&mut self, _: i32, _: i32) -> Res<()> {
                Ok(())
            }
        }
        BotAuto::novo(Box::new(Nada), n, false, Modo::Pc, Arc::new(Estado::quieto()), None)
    }

    fn mao(t: &str) -> Conta {
        contar(&t.split(' ').map(|c| carta(c).unwrap()).collect::<Vec<_>>())
    }

    #[test]
    fn percebe_partida_nova() {
        let mut b = bot(1);
        b.ref_mao = Some(mao("vm1 vm2"));
        b.mao = Some(mao("vm1 vm2 az1 az2 az3 az4"));
        assert!(!b.partida_nova(), "+4 não é partida nova");
        b.mao = Some(mao("vm1 vd5 az1 az2 az3 az4 am1"));
        assert!(b.partida_nova());
    }

    #[test]
    fn estima_adversarios() {
        let mut s = bot(3).s;
        (s.joguei, s.mudancas) = (Some((MAIS2, 0)), 1);
        s.estimar_adversarios();
        assert_eq!(s.qtds, [9, 6, 8]);
        let mut s = bot(1).s;
        s.joguei = Some((3, 0));
        s.estimar_adversarios();
        assert_eq!((s.qtds[0], s.mem.limite[0][0]), (8, 0));
    }
}
