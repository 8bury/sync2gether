# Guia para agentes

## Produto

O sync2gether é um aplicativo de desktop para um grupo de até 8 pessoas assistir ao
mesmo filme, cada uma no seu PC, com cópia própria ou recebendo o filme de quem abriu
a sala. Arch Linux e Ubuntu 24.04 (x86-64) são as
plataformas do app; em outros sistemas, a pessoa entra pelo navegador. Um dos PCs
coordena a sala. O fluxo principal é pela internet: os dois apps se encontram no
relay com um código e cifram as mensagens de ponta a ponta. Nas opções avançadas,
a sala pode usar TCP direto na rede local ou VPN, com descoberta UDP por multicast
e broadcast e entrada por IP:porta.

O app, o relay e a lógica da página são escritos em
[Blood](https://github.com/anomalyco/blood), com libmpv para reprodução. Até a
versão 0.9.0 eles eram em Rust; esse código está na tag `v0.9.0`. O modo demo é
fictício e offline. Não apresente estados simulados como funcionalidades reais.

## Organização

- `blood/`: workspace com todos os pacotes. A lista e a função de cada um estão em
  `blood/README.md`.
- `blood/room/`: mensagens, relógio, sessão, anfitrião, convidado e driver do
  player, sem I/O, usados pelo app, pelo relay e pela página.
- `blood/app/`, `blood/desk/` e `blood/screens/`: janela e tarefas em segundo
  plano, regras entre salas e player, e desenho das telas sem I/O.
- `blood/words/`: idiomas e textos visíveis (português do Brasil e inglês). Não
  escreva textos de interface do app fora dessa tabela.
- `blood/relay/`: servidor intermediário. `relay/`: a imagem publicada, com o
  HAProxy que termina o TLS.
- `blood/page/` e `blood/web/`: lógica da página e exportações para WebAssembly.
  `web/static/`: telas da página em JavaScript simples. `web/Dockerfile` publica a
  página e `web/preview/` tem cenários fictícios para capturas.
- `tests/`: testes de ponta a ponta com mídia sintética, janelas ocultas e
  navegadores reais. `tests/saved/` guarda respostas gravadas da versão 0.9.0.
- `scripts/`: verificações, empacotamento e sessão oculta. `packaging/`: arquivos
  dos pacotes.
- `prototype/`: protótipo React das telas, só referência visual, fora do build.

A rede e o player ficam separados da interface. A comunicação entre a UI e o
trabalho em segundo plano usa pedidos e avisos. Não bloqueie a UI com acesso a
disco, rede ou decodificação. Use libmpv para reprodução; não implemente codecs
próprios.

## Desenvolvimento

Leia `docs/desenvolvimento.md` para dependências e comandos.
`scripts/blood-tools.sh` fixa a versão do Blood e confere o que baixa; não use a
versão global nem execute dois comandos `blood` ao mesmo tempo no mesmo checkout.
Mantenha `blood/package.lock` versionado. O Blood ainda está no início: antes de
contornar um defeito, reproduza-o num exemplo pequeno e registre o motivo na
documentação.

Nunca abra janelas na sessão gráfica do usuário: elas aparecem e roubam o foco
enquanto ele usa o computador. Rode capturas, testes com janela e qualquer outro
comando com janela por `bash scripts/headless.sh COMANDO`, uma sessão sway oculta.
`tests/app.sh` e `tests/web.sh` já fazem isso sozinhos. Abra o app com janela só
quando o usuário pedir.

Para revisar a interface, use os cenários do modo demo. Nunca use filmes ou
arquivos pessoais como fixtures. Capturas vão em `.cache/`, fora do Git. Os testes
de telas não verificam áudio, vídeo, GPU ou sincronização real.

O código em Blood e em C deste projeto não tem comentários: nomes, tipos e testes
expressam a intenção. `scripts/check.sh` verifica isso. `blood/vendor/` fica de fora.

Antes de concluir mudanças de código, execute `bash scripts/check.sh` e os testes de
`tests/` que exercitam o que mudou. Acrescente testes para comportamentos que podem
regredir, especialmente sincronização, reconexão e comandos simultâneos. Não
enfraqueça testes apenas para passar as verificações. As respostas em `tests/saved/`
só devem mudar junto com uma mudança intencional do protocolo ou da página.

Atualize a documentação quando mudar o comportamento, a arquitetura ou os
comandos. Relate quais plataformas e cenários foram de fato testados. Compilar
em Arch não demonstra que o aplicativo foi executado em Ubuntu.

Mantenha as mudanças dentro da tarefa solicitada. Não publique releases nem
envie commits para um remoto sem autorização. Este guia não define uma política
de branches; siga as instruções do usuário.

## Builds e dados

Resultados de build e arquivos temporários ficam em `target/` e `.cache/`. Não
coloque builds ou arquivos grandes em `/tmp`.

O modo demo deve funcionar sem abrir sockets ou ler arquivos pessoais. Logs de
diagnóstico não devem incluir caminhos completos dos filmes, tokens ou outros dados
pessoais. O relay registra apenas contadores agregados, sem códigos, números de sala
ou endereços. Ele nunca deve receber as palavras do código nem conteúdo da sala em
texto claro.
