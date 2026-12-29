//! Bot de UNO reescrito em Rust. O menu fica em `main.rs`; aqui moram as peças.
pub mod auto;
pub mod bot;
pub mod calibrar;
pub mod cerebro;
pub mod imagem;
pub mod janela;
pub mod jogo_falso;
pub mod leitor;
#[cfg(windows)]
pub mod moldura;
#[cfg(target_os = "linux")]
#[path = "moldura_linux.rs"]
pub mod moldura;
pub mod motor;
pub mod olho;
pub mod painel;
pub mod rede;
pub mod tela;
pub mod util;
pub mod visao;
