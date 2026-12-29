//! O bot do modo com calibração manual: lê a tela pelos moldes de um perfil.
use crate::cerebro::*;
use crate::imagem::Img;
use crate::leitor::NaMao;
use crate::motor::*;
use crate::tela::Tela;
use crate::util::*;
use crate::visao::{Perfil, Visao};

fn ordenadas(mao: &[NaMao]) -> Vec<Carta> {
    let mut v: Vec<Carta> = mao.iter().map(|m| m.c).collect();
    v.sort_unstable();
    v
}

/// O que tem em `a` e não tem em `b`.
fn diferenca(a: &[Carta], b: &[Carta]) -> Vec<Carta> {
    let mut b = b.to_vec();
    a.iter()
        .copied()
        .filter(|c| match b.iter().position(|x| x == c) {
            Some(i) => {
                b.swap_remove(i);
                false
            }
            None => true,
        })
        .collect()
}

enum Mudou {
    Mao(Vec<NaMao>),
    PassouAVez,
    Nada,
}

pub struct Bot {
    pub p: Perfil,
    pub t: Box<dyn Tela>,
    pub v: Visao,
    so_mostra: bool,
    pub mudo: bool,
    n: usize,
    mem: Memoria,
    qtds: Vec<usize>,
    /// (símbolo, cor) atual
    mesa: Option<(u8, Option<u8>)>,
    mao_ant: Option<Vec<Carta>>,
    /// cor que EU pedi no último coringa
    cor_escolhida: Option<u8>,
    sentido: i32,
    t_mudou: f64,
    falhas: Vec<Carta>,
    comprada: Option<Carta>,
    tentou_comprar: u32,
    /// como tava a mesa quando comprei
    mesa_compra: Option<(u8, Option<u8>)>,
    rng: fastrand::Rng,
}

impl Bot {
    pub fn novo(p: Perfil, t: Box<dyn Tela>, so_mostra: bool) -> Self {
        let n = p.adversarios();
        Bot {
            v: Visao::nova(&p),
            p,
            t,
            so_mostra,
            mudo: false,
            n,
            mem: Memoria::nova(n),
            qtds: vec![7; n],
            mesa: None,
            mao_ant: None,
            cor_escolhida: None,
            sentido: 1,
            t_mudou: -1e9,
            falhas: vec![],
            comprada: None,
            tentou_comprar: 0,
            mesa_compra: None,
            rng: fastrand::Rng::new(),
        }
    }

    fn log(&self, t: impl AsRef<str>) {
        if !self.mudo {
            println!("{}", t.as_ref());
        }
    }

    fn novo_turno(&mut self) {
        self.falhas.clear();
        (self.comprada, self.tentou_comprar, self.mesa_compra) = (None, 0, None);
    }

    // ---------- observar ----------
    /// Acompanha a mesa o tempo todo, inclusive na vez dos outros.
    fn observar(&mut self, im: &Img) -> (Option<u8>, Option<u8>) {
        let l = self.v.ler_mesa(&self.p, im);
        if let (true, Some(r)) = (l.conf < 0.85, self.p.reg("mesa")) {
            self.v.guardar_duvida(&self.p, "mesa", im, r); // não reconheceu, ou ficou na dúvida
        }
        let coringa = l.s.is_some_and(|s| s >= S_CORINGA);
        let cor = if coringa { l.cor.or(self.cor_escolhida) } else { l.cor };
        let mudou = match (l.s, self.mesa) {
            (Some(s), Some(m)) => s != m.0 || (!coringa && cor.is_some() && cor != m.1),
            _ => false,
        };
        if let (Some(s), true) = (l.s, mudou || self.mesa.is_none()) {
            if coringa || cor.is_some() {
                self.mem.saiu(carta_com(s, cor.unwrap_or(0)));
            }
            if s == INVERTE && mudou && self.n > 1 {
                self.sentido = -self.sentido;
            }
            if !coringa {
                self.cor_escolhida = None;
            }
        }
        if mudou {
            self.t_mudou = agora();
        }
        // comprando por causa de +2/+4 (o número sobe de 1 em 1 na animação): não prova nada
        let castigo = matches!(l.s, Some(MAIS2 | S_MAIS4)) && agora() - self.t_mudou < 4.0;
        for (i, q) in self.v.contadores(&self.p, im).into_iter().enumerate() {
            let Some(q) = q else {
                if let Some(r) = self.p.reg(&format!("contador{i}")) {
                    self.v.guardar_duvida(&self.p, "contador", im, r);
                }
                continue;
            };
            let ganho = q.saturating_sub(self.qtds[i]);
            match self.mesa {
                Some((_, Some(c))) if ganho == 1 && !mudou && !castigo => self.mem.comprou_e_passou(i, c),
                _ if ganho > 0 => self.mem.ganhou_cartas(i, ganho),
                _ => {}
            }
            self.qtds[i] = q.max(1);
        }
        if let Some(s) = l.s {
            self.mesa = Some((s, cor));
        }
        (l.s, cor)
    }

    /// Só confia quando duas leituras seguidas batem (fim das animações).
    fn ver_estavel(&mut self) -> Res<Option<(Img, Vec<NaMao>)>> {
        let mut ant = None;
        for _ in 0..8 {
            let im = self.t.captura()?;
            if !self.v.minha_vez(&self.p, &im) {
                return Ok(None);
            }
            let mao = self.v.ler_mao(&self.p, &im);
            let m = self.v.ler_mesa(&self.p, &im);
            let at = Some((ordenadas(&mao), m.s, m.cor));
            if !mao.is_empty() && at == ant {
                return Ok(Some((im, mao)));
            }
            ant = at;
            dormir(0.25);
        }
        Ok(None)
    }

    fn rodada_nova(&mut self, mao: &[NaMao]) {
        let c = ordenadas(mao);
        if self.mao_ant.as_ref().is_some_and(|a| diferenca(&c, a).len() >= 5) {
            self.log("--- rodada nova ---");
            self.mem.nova_rodada();
            self.qtds = vec![7; self.n];
            (self.mesa, self.cor_escolhida, self.sentido) = (None, None, 1);
            self.novo_turno();
        }
        self.mao_ant = Some(c);
    }

    // ---------- agir ----------
    fn clicar(&mut self, k: &str) -> Res<()> {
        self.p.ponto(k).map_or(Ok(()), |p| self.t.clicar(p.0, p.1))
    }

    fn descansar(&mut self) -> Res<()> {
        self.p.ponto("neutro").map_or(Ok(()), |p| self.t.descansar(p.0, p.1))
    }

    fn esperar_mudanca(&mut self, antes: usize) -> Res<Mudou> {
        let fim = agora() + 3.5;
        while agora() < fim {
            dormir(0.25);
            let im = self.t.captura()?;
            if self.v.ler_mao(&self.p, &im).len() != antes {
                dormir(0.3);
                let im = self.t.captura()?;
                return Ok(Mudou::Mao(self.v.ler_mao(&self.p, &im)));
            }
            if !self.v.minha_vez(&self.p, &im) {
                return Ok(Mudou::PassouAVez);
            }
        }
        Ok(Mudou::Nada)
    }

    fn executar(&mut self, op: Op, mao: &[NaMao]) -> Res<()> {
        let antes = ordenadas(mao);
        let (c, cor) = match op {
            Op::Jogar(c, k) => (c, k),
            Op::Comprar => {
                self.tentou_comprar += 1;
                self.mesa_compra = self.mesa;
                self.clicar("comprar")?;
                self.descansar()?;
                if let Mudou::Mao(r) = self.esperar_mudanca(antes.len())? {
                    let r = ordenadas(&r);
                    let novas = diferenca(&r, &antes);
                    self.comprada = if novas.len() == 1 { Some(novas[0]) } else { None };
                    self.log(format!("   comprei: {}", if novas.is_empty() { "?".into() } else { nomes(&novas) }));
                    self.mao_ant = Some(r);
                }
                return Ok(());
            }
            _ => {
                self.clicar("passar")?;
                dormir(self.p.num("pausa_apos_jogar"));
                self.novo_turno(); // a vez pode voltar antes da gente ver ela sair
                return Ok(());
            }
        };
        let Some(m) = mao.iter().filter(|m| m.c == c).max_by(|a, b| a.p.total_cmp(&b.p)) else { return Ok(()) };
        let uno = self.p.d["uno"].as_str().unwrap_or("ambos").to_string();
        if mao.len() == 2 && (uno == "antes" || uno == "ambos") {
            self.clicar("uno")?;
            dormir(0.15);
        }
        self.t.clicar(m.x, m.y)?;
        if c >= 52 && mao.len() > 1 {
            dormir(self.p.num("pausa_seletor"));
            self.clicar(&format!("cor{cor}"))?;
            self.cor_escolhida = Some(cor);
        }
        if mao.len() == 2 && (uno == "depois" || uno == "ambos") {
            dormir(0.25);
            self.clicar("uno")?;
        }
        self.descansar()?;
        if let Mudou::Nada = self.esperar_mudanca(antes.len())? {
            self.log(format!("   {} não saiu da mão; vou tentar outra coisa", nome(c)));
            self.falhas.push(c);
            self.cor_escolhida = None;
        } else {
            self.mao_ant = Some(diferenca(&antes, &[c]));
            self.novo_turno();
            dormir(self.p.num("pausa_apos_jogar"));
        }
        Ok(())
    }

    fn escolher(&mut self, mao: &[NaMao], s: u8, cor: u8) -> (Op, Ranking) {
        let cartas: Vec<Carta> = mao.iter().map(|m| m.c).collect();
        let valor = if s >= S_CORINGA { carta_com(s, 0) } else { s };
        let pode_coringa = cartas.len() == 1 || (0..4).all(|i| self.p.ponto(&format!("cor{i}")).is_some());
        let usaveis: Vec<Carta> =
            cartas.iter().copied().filter(|c| !self.falhas.contains(c) && (*c < 52 || pode_coringa)).collect();
        if jogaveis(&usaveis, cor, valor, false).is_empty() {
            let op = if self.comprada.is_some() || self.tentou_comprar >= 2 { Op::Passar } else { Op::Comprar };
            return (op, vec![]);
        }
        // sentido já embutido na ordem dos adversários, então a simulação usa dir=1
        let (mut ordem, mut mem) = (self.qtds.clone(), self.mem.clone());
        if self.sentido == -1 {
            ordem.reverse();
            mem = mem.invertida();
        }
        let comprada = self.comprada.filter(|c| jogaveis(&cartas, cor, valor, false).contains(c));
        let mut r = Pedido::novo(&cartas, cor, valor, &ordem, &mem);
        r.comprada = comprada;
        r.tempo = self.p.num("tempo_pensar");
        r.mais4_livre = self.p.d["mais4_livre"].as_bool().unwrap_or(false);
        let (mut op, rank) = decidir(&r, &mut self.rng, None, None);
        // ranking sem as que o jogo recusou
        let serve = |o: &Op| o.carta().is_none_or(|c| usaveis.contains(&c));
        if !serve(&op) {
            op = rank.iter().map(|x| x.1).find(serve).unwrap_or(Op::Comprar);
        }
        (op, rank)
    }

    pub fn passo(&mut self) -> Res<()> {
        let im = self.t.captura()?;
        if !self.so_mostra {
            if let Some((x, y)) = self.v.achar_popup(&im) {
                self.t.clicar(x, y)?;
                dormir(0.6);
                return Ok(());
            }
        }
        self.observar(&im);
        if !self.v.minha_vez(&self.p, &im) {
            self.novo_turno();
            dormir(0.2);
            return Ok(());
        }
        let Some((im, mao)) = self.ver_estavel()? else { return Ok(()) };
        self.rodada_nova(&mao);
        let (s, cor) = self.observar(&im);
        let Some(s) = s else {
            self.log("não entendi a carta da mesa");
            dormir(1.0);
            return Ok(());
        };
        let cor = cor.unwrap_or_else(|| {
            self.log("coringa na mesa e não sei a cor (marca a região COR ATUAL)");
            // sem saber a cor: chuta a que mais tenho; se o jogo recusar, tenta outra
            let mut q = [0; 4];
            for m in mao.iter().filter(|m| m.c < 52 && !self.falhas.contains(&m.c)) {
                q[m.c as usize / 13] += 1;
            }
            crate::olho::primeiro_maior(&q) as u8
        });
        if self.mesa_compra.is_some() && self.mesa_compra != self.mesa {
            self.novo_turno(); // alguém jogou desde que comprei: é outro turno
        }
        let (op, rank) = self.escolher(&mao, s, cor);
        self.log(format!("mesa {} {} | mão: {} | eles: {:?}", SIMBOLOS[s as usize], CORES_NOME[cor as usize],
                         nomes(&mao.iter().map(|m| m.c).collect::<Vec<_>>()), self.qtds));
        self.log(format!("-> {}   {}", descrever(op), descrever_ranking(&rank)));
        if self.so_mostra {
            dormir(2.0);
            return Ok(());
        }
        self.executar(op, &mao)
    }

    pub fn rodar(&mut self) -> Res<()> {
        let mut erros = 0;
        loop {
            match self.passo() {
                Ok(()) => erros = 0,
                Err(Erro::Tela(x)) if erros < 5 => {
                    erros += 1; // captura falhou: tenta de novo
                    self.log(format!("erro: {x}"));
                    dormir(1.0);
                }
                Err(x) => return Err(x),
            }
        }
    }
}
