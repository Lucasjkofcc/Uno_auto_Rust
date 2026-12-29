//! A IA: Monte Carlo com informação escondida.
//!
//! Pra cada decisão ela sorteia mãos possíveis pros adversários (respeitando
//! tudo que já saiu e o que eles mostraram NÃO ter), joga cada opção até o fim da
//! rodada centenas de vezes e fica com a que mais vence.
use std::time::Instant;

use fastrand::Rng;
use rayon::prelude::*;

use crate::motor::*;
use crate::util::pct;

/// Partidas por opção; acima disso os testes não melhoraram nada.
const ALVO: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// Carta e cor que fica valendo.
    Jogar(Carta, u8),
    Passar,
    Comprar,
    /// Nada do que foi lido serviu: testar onde parece ter carta não lida.
    Cego,
}

impl Op {
    pub fn carta(self) -> Option<Carta> {
        if let Op::Jogar(c, _) = self { Some(c) } else { None }
    }
}

/// [(chance de ganhar a rodada, opção)], da melhor pra pior.
pub type Ranking = Vec<(Option<f64>, Op)>;

pub fn descrever(op: Op) -> String {
    match op {
        Op::Jogar(c, k) if c >= 52 => format!("{} escolhendo {}", nome(c), CORES_NOME[k as usize]),
        Op::Jogar(c, _) => nome(c),
        Op::Passar => "passar".into(),
        Op::Comprar => "comprar".into(),
        Op::Cego => "cego".into(),
    }
}

/// "[vm5 62%]  [comprar 40%]"
pub fn descrever_ranking(r: &Ranking) -> String {
    let t: Vec<String> =
        r.iter().take(4).filter_map(|(v, o)| v.map(|v| format!("[{} {}]", descrever(*o), pct(v)))).collect();
    t.join("  ")
}

fn por_cor(mao: &[Carta]) -> [u32; 4] {
    let mut q = [0; 4];
    for &c in mao {
        if c < 52 {
            q[c as usize / 13] += 1;
        }
    }
    q
}

pub fn melhor_cor(mao: &[Carta], rng: &mut Rng) -> u8 {
    let q = por_cor(mao);
    let m = *q.iter().max().unwrap();
    let boas = q.iter().filter(|x| **x == m).count();
    (0..4u8).filter(|&i| q[i as usize] == m).nth(rng.usize(..boas)).unwrap()
}

/// Jogador rápido e razoável, usado dentro das simulações.
fn heuristica(mao: &[Carta], ops: &[Carta], prox_n: usize, rng: &mut Rng) -> Carta {
    if ops.len() == 1 {
        return ops[0];
    }
    let q = por_cor(mao);
    let perigo = prox_n <= 2;
    let (mut melhor, mut nota_m) = (ops[0], -99.0);
    for &c in ops {
        let nota = if c >= 52 {
            match (perigo, c == MAIS4) {
                (true, true) => 6.0,
                (true, false) => -1.0,
                _ => -6.0,
            }
        } else {
            let acao = if c % 13 < 10 { 0.0 } else if perigo { 5.0 } else { 0.6 };
            q[c as usize / 13] as f64 + rng.f64() + acao
        };
        if nota > nota_m {
            (melhor, nota_m) = (c, nota);
        }
    }
    melhor
}

/// Joga um turno inteiro. Devolve true se comprou e passou.
pub fn turno_heuristico(p: &mut Partida, rng: &mut Rng) -> bool {
    let vez = p.vez;
    let mut ops = jogaveis(&p.maos[vez], p.cor, p.valor, false);
    if ops.is_empty() {
        let novas = p.comprar(vez, 1, rng);
        ops = jogaveis(&novas, p.cor, p.valor, false);
        if ops.first() == Some(&MAIS4) && !jogaveis(&p.maos[vez], p.cor, p.valor, false).contains(&MAIS4) {
            ops.clear();
        }
        if ops.is_empty() {
            p.passar();
            return true;
        }
    }
    let c = heuristica(&p.maos[vez], &ops, p.maos[p.proximo(1)].len(), rng);
    let cor = if c >= 52 { melhor_cor(&p.maos[vez], rng) } else { 0 };
    p.jogar(c, cor, rng);
    false
}

/// O que a gente sabe da rodada além da própria mão.
/// Adversário 0 = quem joga logo depois de mim no sentido inicial.
#[derive(Clone, Debug)]
pub struct Memoria {
    pub vistas: [u8; 54],
    /// limite[i][cor] = máximo de cartas dessa cor que o adversário i pode ter
    pub limite: Vec<[u32; 4]>,
}

impl Memoria {
    pub fn nova(n_adv: usize) -> Self {
        Memoria { vistas: [0; 54], limite: vec![[99; 4]; n_adv] }
    }

    pub fn nova_rodada(&mut self) {
        *self = Memoria::nova(self.limite.len());
    }

    pub fn saiu(&mut self, c: Carta) {
        let v = &mut self.vistas[c as usize];
        *v = (*v + 1).min(copias(c));
    }

    pub fn total_vistas(&self) -> usize {
        self.vistas.iter().map(|v| *v as usize).sum()
    }

    pub fn ganhou_cartas(&mut self, i: usize, k: usize) {
        for x in &mut self.limite[i] {
            *x += k as u32;
        }
    }

    pub fn comprou_e_passou(&mut self, i: usize, cor: u8) {
        self.ganhou_cartas(i, 1);
        self.limite[i][cor as usize] = 0;
    }

    /// A mesma memória com os adversários na ordem contrária (jogo invertido).
    pub fn invertida(&self) -> Self {
        let mut m = self.clone();
        m.limite.reverse();
        m
    }
}

type Cenario = (Vec<Vec<Carta>>, Vec<Carta>, Vec<Carta>);

/// Uma distribuição possível das cartas escondidas.
fn sortear(mao: &[Carta], qtds: &[usize], mem: &Memoria, topo: Carta, rng: &mut Rng) -> Cenario {
    let mut meu = [0u8; 54];
    for &c in mao {
        meu[c as usize] += 1;
    }
    let restantes = |vistas: &[u8; 54]| -> Vec<Carta> {
        (0..54u8)
            .flat_map(|c| {
                let i = c as usize;
                std::iter::repeat_n(c, copias(c).saturating_sub(meu[i] + vistas[i]) as usize)
            })
            .collect()
    };
    let mut base = restantes(&mem.vistas);
    if base.len() < qtds.iter().sum::<usize>() + 4 {
        // o descarte já foi reembaralhado
        let mut v = [0; 54];
        v[topo as usize] = 1;
        base = restantes(&v);
    }
    rng.shuffle(&mut base);
    let mut maos = vec![Vec::new(); qtds.len()];
    // quem tem mais restrição escolhe primeiro
    let mut ordem: Vec<usize> = (0..qtds.len()).collect();
    ordem.sort_by_key(|&i| mem.limite[i].iter().sum::<u32>());
    for i in ordem {
        let mut lim = mem.limite[i];
        let (mut m, mut volta) = (Vec::with_capacity(qtds[i] + 8), Vec::new());
        while m.len() < qtds[i] {
            let Some(c) = base.pop() else { break };
            if c < 52 {
                let l = &mut lim[c as usize / 13];
                if *l == 0 {
                    volta.push(c);
                    continue;
                }
                *l -= 1;
            }
            m.push(c);
        }
        while m.len() < qtds[i] {
            let Some(c) = volta.pop() else { break };
            m.push(c);
        }
        maos[i] = m;
        if !volta.is_empty() {
            base.append(&mut volta);
            rng.shuffle(&mut base);
        }
    }
    let mut descarte = Vec::with_capacity(108);
    for c in 0..54u8 {
        let q = mem.vistas[c as usize].saturating_sub((c == topo) as u8);
        descarte.extend(std::iter::repeat_n(c, q as usize));
    }
    descarte.push(topo);
    (maos, base, descarte)
}

/// Tudo que dá pra fazer. `comprada` = carta que acabei de comprar.
pub fn opcoes(mao: &[Carta], cor: u8, valor: u8, comprada: Option<Carta>, mais4_livre: bool) -> Vec<Op> {
    let mut js = jogaveis(mao, cor, valor, mais4_livre);
    js.sort_unstable();
    js.dedup();
    if let Some(k) = comprada {
        js.retain(|c| *c == k);
    }
    let q = por_cor(mao);
    let nenhuma = q == [0; 4];
    let mut ops = Vec::new();
    for &c in &js {
        if c < 52 {
            ops.push(Op::Jogar(c, c / 13));
        } else {
            ops.extend((0..4u8).filter(|&k| nenhuma || q[k as usize] > 0).map(|k| Op::Jogar(c, k)));
        }
    }
    if comprada.is_some() {
        ops.push(Op::Passar);
    } else if !js.iter().any(|c| *c < 52) {
        ops.push(Op::Comprar); // só coringa (ou nada): comprar também vale
    }
    ops
}

/// A situação que a IA tem que resolver.
#[derive(Clone)]
pub struct Pedido<'a> {
    pub mao: &'a [Carta],
    pub cor: u8,
    pub valor: u8,
    pub qtds: &'a [usize],
    pub mem: &'a Memoria,
    pub dir: i32,
    pub comprada: Option<Carta>,
    pub tempo: f64,
    /// Limite de partidas por opção: roda num núcleo só (pro torneio, que já ocupa todos).
    pub max_sims: Option<u32>,
    pub mais4_livre: bool,
    pub topo: Option<Carta>,
    /// Mede a chance mesmo sem ter o que escolher.
    pub avaliar: bool,
}

impl<'a> Pedido<'a> {
    pub fn novo(mao: &'a [Carta], cor: u8, valor: u8, qtds: &'a [usize], mem: &'a Memoria) -> Self {
        Pedido {
            mao, cor, valor, qtds, mem,
            dir: 1,
            comprada: None,
            tempo: 1.5,
            max_sims: None,
            mais4_livre: false,
            topo: None,
            avaliar: false,
        }
    }
}

/// Como está a disputa: (simulações, segundos gastos, limite, [(chance, opção, ainda na disputa)])
pub type Progresso<'a> = &'a dyn Fn(u64, f64, f64, Vec<(f64, Op, bool)>);

fn simular(op: Op, r: &Pedido, cen: &Cenario, rng: &mut Rng) -> f64 {
    let mut maos = Vec::with_capacity(cen.0.len() + 1);
    maos.push(r.mao.to_vec());
    maos.extend(cen.0.iter().cloned());
    let mut p = Partida {
        maos,
        monte: cen.1.clone(),
        descarte: cen.2.clone(),
        cor: r.cor,
        valor: r.valor,
        vez: 0,
        dir: r.dir,
        vencedor: None,
    };
    match op {
        Op::Jogar(c, k) => p.jogar(c, k, rng),
        Op::Passar => p.passar(),
        _ => {
            let novas = p.comprar(0, 1, rng);
            let js = jogaveis(&p.maos[0], r.cor, r.valor, false);
            match novas.into_iter().find(|c| js.contains(c)) {
                Some(c) => {
                    let k = if c >= 52 { melhor_cor(&p.maos[0], rng) } else { 0 };
                    p.jogar(c, k, rng)
                }
                None => p.passar(),
            }
        }
    }
    for _ in 0..250 {
        if let Some(v) = p.vencedor {
            return (v == 0) as u8 as f64;
        }
        turno_heuristico(&mut p, rng);
    }
    1.0 / p.n() as f64
}

/// Roda n cenários e devolve as vitórias de cada opção.
/// As mesmas cartas sorteadas valem pra todas as opções: comparação justa.
fn lote(ops: &[Op], r: &Pedido, topo: Carta, n: u32, rng: &mut Rng) -> Vec<f64> {
    let mut soma = vec![0.0; ops.len()];
    for _ in 0..n {
        let cen = sortear(r.mao, r.qtds, r.mem, topo, rng);
        for (s, o) in soma.iter_mut().zip(ops) {
            *s += simular(*o, r, &cen, rng);
        }
    }
    soma
}

/// Quantos núcleos a simulação usa.
pub fn nucleos() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(2).clamp(1, 8)
}

/// Devolve (melhor opção, ranking).
pub fn decidir(r: &Pedido, rng: &mut Rng, progresso: Option<Progresso>, parar: Option<&dyn Fn() -> bool>) -> (Op, Ranking) {
    let ops = opcoes(r.mao, r.cor, r.valor, r.comprada, r.mais4_livre);
    if r.mao.len() == 1 {
        if let Some(o) = ops.iter().find(|o| o.carta().is_some()) {
            return (*o, vec![(Some(1.0), *o)]); // dá pra bater agora: bate
        }
    }
    let so_uma = ops.len() == 1;
    if so_uma && !r.avaliar {
        return (ops[0], vec![(None, ops[0])]);
    }
    // sem ter o que escolher só mede a chance, rapidinho
    let tempo = if so_uma { r.tempo.min(0.5) } else { r.tempo };
    let topo = r.topo.unwrap_or(if r.valor >= 52 { r.valor } else { r.cor * 13 + r.valor });
    let alvo = r.max_sims.unwrap_or(if so_uma { 400 } else { ALVO });
    let nuc = if r.max_sims.is_some() { 1 } else { nucleos() };

    let k = ops.len();
    let (mut soma, mut feitos, mut vivo) = (vec![0.0; k], vec![0u32; k], vec![true; k]);
    let (inicio, mut contar) = (Instant::now(), 0u64);
    loop {
        let idx: Vec<usize> = (0..k).filter(|&i| vivo[i]).collect();
        let vivos: Vec<Op> = idx.iter().map(|&i| ops[i]).collect();
        let n = feitos[idx[0]]; // os vivos têm todos a mesma conta
        let cada = if nuc == 1 { 60.min(alvo - n) } else { 25 };
        let partes: Vec<Vec<f64>> = if nuc == 1 {
            vec![lote(&vivos, r, topo, cada, rng)]
        } else {
            let sementes: Vec<u64> = (0..nuc).map(|_| rng.u64(..)).collect();
            sementes.into_par_iter().map(|s| lote(&vivos, r, topo, cada, &mut Rng::with_seed(s))).collect()
        };
        for p in &partes {
            for (&i, v) in idx.iter().zip(p) {
                soma[i] += v;
                feitos[i] += cada;
                contar += cada as u64;
            }
        }
        let n = feitos[idx[0]];
        let media = |i: usize| soma[i] / feitos[i] as f64;
        // corta quem já ficou claramente pra trás
        if n >= 50 {
            let topo_m = idx.iter().map(|&i| media(i)).fold(0.0, f64::max);
            let corte = 2.2 * (0.5 / n as f64).sqrt();
            for &i in &idx {
                vivo[i] = topo_m - media(i) <= corte;
            }
        }
        let gasto = inicio.elapsed().as_secs_f64();
        if let Some(f) = progresso {
            let mut d: Vec<_> = (0..k).map(|i| (media(i), ops[i], vivo[i])).collect();
            d.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.total_cmp(&a.0)));
            f(contar, gasto, tempo, d);
        }
        let sobrou = vivo.iter().filter(|v| **v).count();
        if n >= alvo
            || (sobrou == 1 && !so_uma)
            || (r.max_sims.is_none() && gasto > tempo)
            || parar.is_some_and(|p| p())
        {
            break;
        }
    }
    let mut rank: Vec<(f64, Op, bool)> = (0..k).map(|i| (soma[i] / feitos[i] as f64, ops[i], vivo[i])).collect();
    rank.sort_by(|a, b| b.0.total_cmp(&a.0));
    let melhor = rank.iter().find(|x| x.2).unwrap().1;
    (melhor, rank.into_iter().map(|(v, o, _)| (Some(v), o)).collect())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn cs(t: &str) -> Vec<Carta> {
        t.split_whitespace().map(|x| carta(x).unwrap()).collect()
    }

    #[test]
    fn bate_quando_da() {
        let m = Memoria::nova(1);
        let mao = cs("vm5");
        let (op, r) = decidir(&Pedido::novo(&mao, 0, 7, &[3], &m), &mut Rng::with_seed(1), None, None);
        assert_eq!((op, r[0].0), (Op::Jogar(5, 0), Some(1.0)));
    }

    #[test]
    fn sorteio_respeita_o_que_sei() {
        let mut m = Memoria::nova(2);
        m.saiu(5);
        m.saiu(5);
        m.comprou_e_passou(0, 2);
        let mao = cs("vm1 az2 coringa");
        let mut rng = Rng::with_seed(9);
        for _ in 0..500 {
            let (maos, monte, desc) = sortear(&mao, &[6, 4], &m, 5, &mut rng);
            assert_eq!((maos[0].len(), maos[1].len()), (6, 4));
            assert!(maos[0].iter().all(|c| *c >= 52 || c / 13 != 2));
            assert!(maos.iter().flatten().all(|c| *c != 5));
            assert_eq!(maos[0].len() + maos[1].len() + monte.len() + desc.len() + mao.len(), 108);
        }
    }

    #[test]
    fn segura_o_adversario_que_vai_bater() {
        // ele tem 1 carta: +2 vence claramente uma carta comum
        let m = Memoria::nova(1);
        let mao = cs("vm+2 vm3 az4 az8 vd1");
        let (op, _) = decidir(&Pedido::novo(&mao, 0, 7, &[1], &m), &mut Rng::with_seed(4), None, None);
        assert_eq!(op, Op::Jogar(MAIS2, 0));
    }

    #[test]
    fn opcoes_de_coringa_e_compra() {
        assert_eq!(opcoes(&cs("coringa az4"), 0, 7, None, false),
                   vec![Op::Jogar(CORINGA, 3), Op::Comprar]);
        assert_eq!(opcoes(&cs("vm4 vm7"), 0, 7, Some(4), false), vec![Op::Jogar(4, 0), Op::Passar]);
        assert_eq!(opcoes(&cs("az4"), 0, 7, None, false), vec![Op::Comprar]);
    }
}
