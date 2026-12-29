//! Mede se a IA é boa: ela no lugar 0 contra jogadores automáticos.
//! uso: torneio [partidas] [jogadores] [aleatorio|esperto|controle]
use fastrand::Rng;
use rayon::prelude::*;
use uno::cerebro::{decidir, turno_heuristico, Memoria, Op, Pedido};
use uno::motor::{jogaveis, Partida};

fn turno_aleatorio(p: &mut Partida, rng: &mut Rng) -> bool {
    let ops = jogaveis(&p.maos[p.vez], p.cor, p.valor, false);
    if ops.is_empty() {
        p.comprar(p.vez, 1, rng);
        p.passar();
        return true;
    }
    let c = ops[rng.usize(..ops.len())];
    p.jogar(c, rng.u8(..4), rng);
    false
}

fn partida(semente: u64, n: usize, rival: &str) -> bool {
    let rng = &mut Rng::with_seed(semente);
    let mut p = Partida::nova(n, rng);
    let mut mem = Memoria::nova(n - 1);
    mem.saiu(p.descarte[0]);
    for _ in 0..600 {
        if let Some(v) = p.vencedor {
            return v == 0;
        }
        let (vez, cor, d) = (p.vez, p.cor, p.descarte.len());
        let antes: Vec<usize> = p.maos.iter().map(Vec::len).collect();
        let mut passou = false;
        if vez == 0 && rival != "controle" {
            let pensar = |p: &Partida, comprada, rng: &mut Rng| {
                let mut r = Pedido::novo(&p.maos[0], p.cor, p.valor, &antes[1..], &mem);
                r.dir = p.dir;
                r.comprada = comprada;
                r.max_sims = Some(250);
                r.topo = p.descarte.last().copied();
                decidir(&r, rng, None, None).0
            };
            let mut op = pensar(&p, None, rng);
            if op == Op::Comprar {
                op = match p.comprar(0, 1, rng).first() {
                    Some(c) => pensar(&p, Some(*c), rng),
                    None => Op::Passar,
                };
            }
            match op {
                Op::Jogar(c, k) => p.jogar(c, k, rng),
                _ => p.passar(),
            }
        } else if rival == "aleatorio" {
            passou = turno_aleatorio(&mut p, rng);
        } else {
            passou = turno_heuristico(&mut p, rng);
        }
        if p.descarte.len() != d {
            mem.saiu(*p.descarte.last().unwrap());
        }
        for i in 1..n {
            let ganho = p.maos[i].len().saturating_sub(antes[i]);
            if i == vez && passou {
                mem.comprou_e_passou(i - 1, cor);
            } else if i != vez && ganho > 0 {
                mem.ganhou_cartas(i - 1, ganho);
            }
        }
    }
    false
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let total: u64 = a.first().and_then(|x| x.parse().ok()).unwrap_or(200).max(1);
    let n: usize = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(4).clamp(2, 10);
    let rival = a.get(2).map_or("esperto", String::as_str);
    let v = (0..total).into_par_iter().filter(|&i| partida(i, n, rival)).count();
    println!("{n} jogadores, rival {rival}: IA venceu {v}/{total} = {:.1}%  (na sorte seria {:.0}%)",
             100.0 * v as f64 / total as f64, 100.0 / n as f64);
}
