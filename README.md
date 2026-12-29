# Bot de UNO (Rust)

Olha a tela, acha as cartas sozinho, simula milhares de finais de rodada e joga a carta que mais vence.
Roda tudo no seu PC: sem API, sem conta, sem custo. É a versão em Rust do bot em Python da pasta `Uno`:
não precisa de Python, OpenCV nem venv, e as redes neurais já vão dentro do executável.

## Usar
- **Linux:** `./iniciar.sh` (precisa do [Rust](https://rustup.rs); a primeira vez compila).
- **Windows:** dois cliques em `iniciar.bat`. Usa o `windows\uno.exe` que já vem pronto.

1. Abre uma partida contra bots, com a tela bem visível.
2. Opção **1** no menu, diz quantos adversários tem e volta pro jogo.

**No [Four Colors do CrazyGames](https://www.crazygames.com/br/game/uno-online):** "Play Against Computer", **desliga o Special Mode**
(ele permite acumular +2/+4) e deixa o jogo inteiro aparecendo. Liga o bot com a mão cheia, no começo da partida.
Ele escolhe a cor quando a partida abre com coringa e clica no ">>" entre as rodadas (`popups/proxima_rodada.png`;
se não clicar na sua tela, ensina de novo na opção 3).

O painel e o terminal não podem ficar em cima das cartas nem dos botões de escolher cor. **Parar:** mouse num canto da tela, ou fecha o painel.
Quer ver antes de confiar? A opção **2** só mostra a jogada, sem clicar.

## Linux
- **X11:** funciona direto.
- **Wayland:** precisa de um ambiente com `ext-image-copy-capture` (COSMIC, Sway, Hyprland...) e de acesso a
  `/dev/uinput` pra clicar. Se faltar acesso: `sudo setfacl -m u:$USER:rw /dev/uinput`.
- Com mais de um monitor no Wayland, deixa o jogo no monitor da esquerda/de cima e o mouse nele.
- `UNO_TELA=x11` força o modo X11 (só enxerga jogos que rodam em XWayland).
- As molduras em cima das cartas funcionam no X11 e nos Wayland com `wlr-layer-shell` (COSMIC, Sway, Hyprland, KDE).
- No COSMIC o painel tem barra própria: arrasta por ela.

## O que ele acha sozinho
Mão, carta da mesa, cor atual, monte de compra, janela de escolher cor e botão UNO. O que aprende sobre a posição
dos botões fica em `aprendido.json` (o mesmo formato do Python). Se não achar o monte, pede pra você parar o mouse em
cima por 5 segundos. O botão UNO e botões de popup você ensina na opção **3**.

## Limites
- Usa o baralho clássico. Baralho enfeitado e modos Flip, No Mercy etc. ele não entende.
- Não sabe acumular +2/+4 nem as regras 7 e 0; desliga essas opções no jogo.
- As cartas dos adversários são estimadas, não lidas (no 1x1 ele conta as viradas na tela).
- Usa só contra os bots do jogo. Em partida online é trapaça e dá ban.

## Se ele errar
Opção **4**: salva `teste.png` com tudo que está vendo marcado na imagem.
Se o baralho for muito diferente, a opção **6** tem a calibração manual.

## Testes
```
cargo test --release                                       regras, IA e estimativas
cargo run --release --bin torneio -- 4000 2 esperto        taxa de vitória (partidas, jogadores, rival)
cargo run --release --bin teste_jogo_falso -- 6            partidas inteiras, modo manual
cargo run --release --bin teste_jogo_falso -- auto 3       partidas inteiras, modo automático (demora minutos)
cargo run --release --bin teste_jogo_falso -- janela       abre o jogo falso numa janela
```

## Arquivos (em `src/`)
`main.rs` menu | `auto.rs` modo automático | `leitor.rs`, `olho.rs` leitor de cartas | `rede.rs` roda as redes `.onnx` |
`imagem.rs` o pedaço do OpenCV usado | `cerebro.rs` a IA | `motor.rs` regras | `tela/` captura e clique |
`painel.rs`, `moldura.rs`, `moldura_linux.rs`, `janela.rs` janelas | `bot.rs`, `visao.rs`, `calibrar.rs` modo manual |
`jogo_falso.rs` o UNO de mentira dos testes
