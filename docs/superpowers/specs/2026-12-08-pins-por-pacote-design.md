# Pins por pacote e Histórico no painel

## Intenção
Ver só o que importa agora: o último pacote enviado. Pedidos antigos não poluem a tela, mas não somem de repente enquanto o agente ainda trabalha no novo.

## Decisões (Victor, 2026-12-08)
- Pacote = último envio + tudo enviado nos 5 min antes dele (hora de envio = `delivered_at`).
- Padrão da tela: pacote atual, comentários guardados (não enviados) e perguntas abertas do agente.
- Pacote anterior: fica apagado enquanto o pacote atual tiver pin não resolvido; quando todos resolvem, some devagar (~4 s).
- Régua do tempo: mexer nela troca o padrão por um período; olho mostra tudo; botão "Latest" volta ao padrão.
- Painel de perguntas ganha a aba Histórico: pacotes do mais novo ao mais antigo, pedido + respostas do agente; clique leva ao pin.
- AnySnap (páginas com JS): trabalho da skill extratora, não do app; o app só lê o arquivo congelado.

## Abordagens
- Escolhida: cálculo no app a partir de `delivered_at`; sem mudança de API.
- Descartada: número de pacote gravado no servidor (muda API e banco sem necessidade).

## Plano
1. `pins.rs`: `Packs::of(&[Comment]) -> Packs` e `Packs::phase(&Comment) -> Phase {Shown, Dim, Fading, Hidden}`, com testes.
2. `Comments` recebe `packs: bool`; no padrão filtra por fase e põe as classes `dim`/`gone` (CSS: opacidade 0,45; `gone` vai a 0 em 4 s, sem clique).
3. `lib.rs`: sinal `packs` (padrão true); régua e olho desligam; botão "Latest" na régua liga.
4. `flow.rs`: `Tab::History` e `history(&[Comment]) -> Vec<(Option<f64>, Vec<Comment>)>` (pacotes, guardados primeiro); o painel abre também quando só há histórico.
5. `cargo test` do ui, build do app, print conferindo.
