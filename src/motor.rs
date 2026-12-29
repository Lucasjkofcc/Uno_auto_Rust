//! Regras do UNO oficial (108 cartas, sem acumular +2/+4).
//!
//! Carta = inteiro: 0..51 -> cor*13 + valor | 52 = coringa | 53 = +4
//! Valores: 0-9, 10 = pula, 11 = inverte, 12 = +2
use fastrand::Rng;

pub type Carta = u8;

pub const CORES: [&str; 4] = ["vm", "am", "vd", "az"];
pub const CORES_NOME: [&str; 4] = ["vermelho", "amarelo", "verde", "azul"];
pub const SIMBOLOS: [&str; 15] =
    ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "pula", "inverte", "+2", "coringa", "+4"];
pub const PULA: u8 = 10;
pub const INVERTE: u8 = 11;
pub const MAIS2: u8 = 12;
pub const CORINGA: Carta = 52;
pub const MAIS4: Carta = 53;
/// Posição dos coringas em SIMBOLOS.
pub const S_CORINGA: u8 = 13;
pub const S_MAIS4: u8 = 14;

pub const fn copias(c: Carta) -> u8 {
    if c >= 52 {
        4
    } else if c % 13 == 0 {
        1
    } else {
        2
    }
}

pub fn baralho() -> Vec<Carta> {
    (0..54).flat_map(|c| std::iter::repeat_n(c, copias(c) as usize)).collect()
}

/// Índice do símbolo da carta em SIMBOLOS.
pub fn simbolo_de(c: Carta) -> u8 {
    if c >= 52 { c - 39 } else { c % 13 }
}

/// Monta a carta a partir do símbolo e da cor.
pub fn carta_com(s: u8, cor: u8) -> Carta {
    if s >= S_CORINGA { s + 39 } else { cor * 13 + s }
}

pub fn indice_simbolo(s: &str) -> Option<u8> {
    SIMBOLOS.iter().position(|x| *x == s).map(|i| i as u8)
}

pub fn nome(c: Carta) -> String {
    let s = SIMBOLOS[simbolo_de(c) as usize];
    if c >= 52 { s.to_string() } else { format!("{}{s}", CORES[c as usize / 13]) }
}

pub fn nomes(cs: &[Carta]) -> String {
    cs.iter().map(|c| nome(*c)).collect::<Vec<_>>().join(" ")
}

/// 'vm5', 'az+2', 'vdpula', 'coringa', '+4' -> inteiro
pub fn carta(txt: &str) -> Result<Carta, String> {
    let t = txt.trim().to_lowercase();
    match t.as_str() {
        "coringa" => return Ok(CORINGA),
        "+4" => return Ok(MAIS4),
        _ => {}
    }
    for (k, cor) in CORES.iter().enumerate() {
        if let Some(v) = t.strip_prefix(cor).and_then(indice_simbolo).filter(|v| *v < 13) {
            return Ok(k as u8 * 13 + v);
        }
    }
    Err(format!("não conheço a carta '{txt}'"))
}

/// Valor que fica na mesa; coringas têm valor próprio (não casam por valor).
pub fn valor_de(c: Carta) -> u8 {
    if c >= 52 { c } else { c % 13 }
}

pub fn jogaveis(mao: &[Carta], cor: u8, valor: u8, mais4_livre: bool) -> Vec<Carta> {
    let pode4 = mais4_livre || !mao.iter().any(|&c| c < 52 && c / 13 == cor);
    let mut r: Vec<Carta> =
        mao.iter().copied().filter(|&c| c < 52 && (c / 13 == cor || c % 13 == valor)).collect();
    r.extend(mao.iter().filter(|&&c| c == CORINGA || (c == MAIS4 && pode4)));
    r
}

#[derive(Clone, Debug)]
pub struct Partida {
    pub maos: Vec<Vec<Carta>>,
    pub monte: Vec<Carta>,
    pub descarte: Vec<Carta>,
    pub cor: u8,
    pub valor: u8,
    pub vez: usize,
    pub dir: i32,
    pub vencedor: Option<usize>,
}

impl Partida {
    pub fn nova(n: usize, rng: &mut Rng) -> Self {
        let mut m = baralho();
        rng.shuffle(&mut m);
        let maos = (0..n).map(|_| m.split_off(m.len() - 7)).collect();
        let i = m.iter().rposition(|&c| c < 52 && c % 13 < 10).expect("sempre sobra um número");
        let topo = m.remove(i);
        Partida {
            maos,
            monte: m,
            descarte: vec![topo],
            cor: topo / 13,
            valor: topo % 13,
            vez: rng.usize(..n),
            dir: 1,
            vencedor: None,
        }
    }

    pub fn n(&self) -> usize {
        self.maos.len()
    }

    pub fn proximo(&self, passos: i32) -> usize {
        (self.vez as i32 + self.dir * passos).rem_euclid(self.n() as i32) as usize
    }

    pub fn comprar(&mut self, quem: usize, k: usize, rng: &mut Rng) -> Vec<Carta> {
        let mut novas = Vec::with_capacity(k);
        for _ in 0..k {
            if self.monte.is_empty() {
                if self.descarte.len() < 2 {
                    break;
                }
                let topo = self.descarte.pop().unwrap();
                self.monte = std::mem::replace(&mut self.descarte, vec![topo]);
                rng.shuffle(&mut self.monte);
            }
            novas.push(self.monte.pop().unwrap());
        }
        self.maos[quem].extend(&novas);
        novas
    }

    pub fn passar(&mut self) {
        self.vez = self.proximo(1);
    }

    /// Joga a carta de quem está na vez. `cor` só importa pros coringas.
    pub fn jogar(&mut self, c: Carta, cor: u8, rng: &mut Rng) {
        let mao = &mut self.maos[self.vez];
        let i = mao.iter().position(|x| *x == c).expect("a carta tem que estar na mão");
        mao.remove(i);
        self.descarte.push(c);
        self.valor = valor_de(c);
        self.cor = if c >= 52 { cor } else { c / 13 };
        if self.maos[self.vez].is_empty() {
            self.vencedor = Some(self.vez);
            return;
        }
        let mut passos = 1;
        match self.valor {
            PULA => passos = 2,
            INVERTE => {
                self.dir = -self.dir;
                if self.n() == 2 {
                    passos = 2;
                }
            }
            MAIS2 | MAIS4 => {
                let k = if self.valor == MAIS2 { 2 } else { 4 };
                self.comprar(self.proximo(1), k, rng);
                passos = 2;
            }
            _ => {}
        }
        self.vez = self.proximo(passos);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn baralho_oficial() {
        assert_eq!(baralho().len(), 108);
        for c in 0..54 {
            assert_eq!(carta(&nome(c)).unwrap(), c);
            assert_eq!(carta_com(simbolo_de(c), c / 13), c);
        }
        assert!(carta("xx9").is_err() && carta("vm+4").is_err() && carta("é").is_err());
    }

    #[test]
    fn mais4_so_sem_a_cor() {
        let mao = [carta("vm5").unwrap(), MAIS4, CORINGA];
        assert_eq!(jogaveis(&mao, 0, 3, false), vec![5, CORINGA]);
        assert_eq!(jogaveis(&mao, 1, 3, false), vec![MAIS4, CORINGA]);
        assert_eq!(jogaveis(&mao, 0, 3, true), vec![5, MAIS4, CORINGA]);
    }

    #[test]
    fn cartas_nunca_somem() {
        let mut rng = Rng::with_seed(3);
        for n in 2..=5 {
            for _ in 0..200 {
                let mut p = Partida::nova(n, &mut rng);
                for _ in 0..400 {
                    if p.vencedor.is_some() {
                        break;
                    }
                    crate::cerebro::turno_heuristico(&mut p, &mut rng);
                    let t = p.maos.iter().map(Vec::len).sum::<usize>() + p.monte.len() + p.descarte.len();
                    assert_eq!(t, 108);
                }
            }
        }
    }

    #[test]
    fn pula_e_inverte_no_1x1_devolvem_a_vez() {
        let mut rng = Rng::with_seed(1);
        for v in [PULA, INVERTE, MAIS2] {
            let mut p = Partida::nova(2, &mut rng);
            p.vez = 0;
            p.maos[0] = vec![v, 1, 2];
            p.cor = 0;
            p.jogar(v, 0, &mut rng);
            assert_eq!(p.vez, 0);
            assert_eq!(p.maos[1].len(), if v == MAIS2 { 9 } else { 7 });
        }
    }
}
