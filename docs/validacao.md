# Histórico de validação

Registro das revisões anteriores. As seções até **Versão em Blood** descrevem o app em
Rust, até a 0.9.0. Cada etapa informa o ambiente e os cenários exercitados; consulte
também a [validação dos pacotes 0.1.0](releases/v0.1.0.md#validação-e-limites).

[Voltar ao README](../README.md)

## Validação do novo fluxo

Os testes de TCP em localhost cobrem descoberta sem entrada na sala, vaga
reservada durante a aprovação, recusa, cancelamento, encerramento com solicitação
pendente, rejeição de tokens inválidos e reconexão de um convidado aprovado.
O teste de layout cobre as etapas e o painel nos temas claro e escuro, sem I/O.
Os testes UDP usam multicast real em loopback, incluindo porta personalizada,
sala ocupada, anúncios inválidos, expiração e deduplicação entre interfaces. Não comprovam descoberta entre
dois PCs nem transporte de multicast ou broadcast por uma VPN.

A validação local do fluxo ocorreu em CachyOS, da família Arch: testes de
layout, TCP e três cenários com dois players reais, incluindo atraso e jitter.
Um quarto cenário verifica criação automática, busca contínua, aprovação e
remoção de uma sala encerrada entre duas instâncias, sem VPN instalada.
As capturas da demo foram revisadas em Wayland/Hyprland e salvas em `.cache/`.
O exemplo OpenGL também completou vídeo, faixas, controles, tela cheia,
redimensionamento, comandos sem pintura e encerramento em Wayland/Hyprland
0.56.2. Para essa execução, a janela criada pelo teste foi tornada flutuante e
redimensionada pelo compositor após sair da tela cheia; o compositor ignorou
o pedido de tamanho do aplicativo. Não foram alteradas regras permanentes nem
outras janelas.
Não foi validada execução em Ubuntu, Windows ou descoberta entre dois PCs por
Radmin, Tailscale ou outras VPNs.

## Validação do polimento visual

O polimento foi validado localmente em CachyOS, com X11 via Xvfb e Mesa por
software. Foram geradas 32 capturas de demo: os oito cenários em 960 × 640,
nos dois temas, e início, preparação pronta, reprodução e reconexão também
em 720 × 540 e 480 × 480. Todas usam dados fictícios e ficam em `.cache/`.

Os testes de layout cobrem os dois temas e os três tamanhos, incluindo a
visibilidade das ações na janela mínima, o botão fixo de começar, contraste
do título sobre o vídeo, avisos de reconexão e comandos locais dos menus de
áudio, legendas e volume. `scripts/check.sh` passou. O teste OpenGL com vídeo
sintético também passou, cobrindo faixas, ocultação dos controles, tela cheia,
redimensionamento e comandos sem pintura. Esta validação visual não incluiu
execução em Ubuntu.

## Escolha compartilhada dos arquivos

A revisão da preparação foi validada em CachyOS, na sessão Wayland/Hyprland.
`bash scripts/check.sh` passou, com testes de nomes nos dois papéis, comparação
por conteúdo, progresso, cancelamento, descarte de eventos antigos, aprovação
visível em 480 × 480 e layout com nomes longos nos dois temas. O transporte dos
metadados também foi testado por TCP real após aprovação da entrada.

`bash scripts/test-mvp.sh` passou nos quatro cenários com vídeo sintético e dois
players libmpv por software. O teste confirma que nomes diferentes com conteúdo
igual permitem assistir e que os nomes reaparecem corretamente após reconectar.
Os cenários de incompatibilidade, comandos coordenados, descoberta e rede com
atraso e jitter continuam passando. Esta revisão não validou execução em Ubuntu.

As capturas de revisão ficam em `.cache/ui-redesign/`. Incluem preparação pronta,
escolha inicial, verificação, arquivos diferentes, aprovação, falha e reconexão,
com revisão em 960 × 640, 480 × 480 e uma janela alta de 1000 × 1000.
O modo demo aguarda 900 ms antes de solicitar a captura para permitir que o
compositor conclua o posicionamento da janela.

As referências consultadas para a organização dos controles e o fluxo de convite
foram [Netflix](https://help.netflix.com/en/node/372),
[Disney+](https://help.disneyplus.com/article/disneyplus-player-controls) e
[Rave](https://rave.io/faq). A preparação com duas cópias locais e comparação de
conteúdo é específica deste aplicativo.

## Versão em Blood

Validada em dezembro de 2026 em CachyOS (Wayland, sessão oculta), com mídia
sintética e tudo em localhost:

- testes dos pacotes com `scripts/check.sh`;
- imagens e pacotes de som de cada segmento comparados com o filme de origem, em
  24 filmes sintéticos pela página e 25 com ffmpeg;
- dois apps com janela: criação de sala, play, pausa e saltos com cópia própria e
  por streaming;
- app como anfitrião de Firefox e Chrome: conversão de MKV, legendas SRT e ASS,
  salto, troca de áudio e filme inteiro baixado;
- antes da remoção do Rust: seus 15 testes de navegador com a página em Blood, salas
  misturando as duas páginas nos dois papéis, e seus testes de rede e de relay com as
  conexões e o relay em Blood;
- imagem do relay com TLS terminado pelo HAProxy: salas, TLS 1.2 e 1.3 e limites por
  cliente;
- pacotes instalados e abertos com um filme em containers Arch e Ubuntu 24.04,
  com X11 virtual e Vulkan por software.

Não foram testados: seletor de arquivos com um portal real, descoberta entre dois
PCs, sala da rede local no app completo, relay publicado, streaming entre redes
diferentes, Safari e celulares, saída física de áudio, Windows e macOS.

## Fila de episódios em Blood

Validada em dezembro de 2026 no mesmo ambiente, com dois episódios sintéticos:

- dois apps, com cópias próprias de nomes diferentes e por streaming: contagem no
  fim, troca automática, volta pedida pelo convidado e avanço pedido pelo anfitrião;
- app como anfitrião de Firefox e Chrome por streaming: contagem, troca automática,
  legenda do segundo episódio e volta por clique na lista;
- som convertido de 28 filmes sintéticos comparado com o original, inclusive nas
  emendas, com áudio que começa tarde e que termina antes do vídeo;
- salas com a 0.10.0 publicada nos dois papéis, com cópia própria e por streaming, e
  como convidada de um anfitrião com fila; com a 0.9.0 como convidada por streaming.

As regras de cópia própria na página, arquivo ausente, cancelamento da contagem e
legenda compartilhada têm só testes sem janela. Não foram testados: escolha de vários
arquivos ou de pasta com um portal real, séries longas e dois PCs em redes diferentes.

## Salas com várias pessoas e telas novas

Validadas em dezembro de 2026 no mesmo ambiente, com vídeos sintéticos e tudo no mesmo
computador:

- quatro páginas numa sala, em Firefox e Chrome: entrada pelo convite, filme recebido sem
  pedir, início, pausa e salto pedidos por pessoas diferentes, entrada com o filme em
  andamento e tela final com os nomes;
- app abrindo a sala para três páginas, com as mesmas etapas;
- dois apps, com o próprio arquivo e recebendo o filme, num filme e numa fila;
- páginas: arquivo próprio igual e diferente, troca de filme, sala encerrada, convite antigo
  e **Continuar** no minuto certo;
- página e relay publicados, com todos os navegadores no mesmo computador: quatro pessoas em
  Firefox e em Chrome, oito em Chrome e a nona recusada com o aviso de sala cheia;
- com o app 0.11.0 publicado: ele abrindo a sala para a página e para o app novo, e entrando
  numa sala do app novo, sempre com duas pessoas e recebendo o filme.

Não foram testados: três ou mais apps na mesma sala, pessoas em casas diferentes, o limite de
envio de uma conexão real com várias pessoas, Safari e celulares. **Continuar** no app e o
arquivo que mudou de lugar têm só testes sem janela.

## Streaming, saltos e quedas de conexão

Validados em 24 e 25 de dezembro de 2026 em CachyOS (Wayland, sessão oculta, sem saída de
áudio), com o app e a página de antes (0.11.0) como comparação. As conexões foram emuladas
entre dois espaços de rede do Linux, com limite de velocidade, atraso, perda e fila; os tempos
foram medidos nas imagens das duas telas, com um filme de 1080p e 9,6 Mbit/s.

| Conexão entre dois apps | Início nas duas telas | Salto para longe |
| --- | --- | --- |
| 50 Mbit/s, 40 ms | 0,59 s, agora 0,42 s | 1,4 s, agora 0,8 s |
| 14 Mbit/s, 60 ms, 0,1% de perda | cerca de 20 s, agora 0,58 s | 28 s, agora 1,6 s |
| 30 Mbit/s, 80 ms, 1% de perda | mais de 24 s, agora 0,66 s | mais de 80 s, agora 1,7 s |
| 50 Mbit/s, 200 ms | mais de 20 s, agora 1,13 s | mais de 80 s, agora 2,5 s |

Também foram testados:

- quedas de 3 s e de 10 s durante o filme, sem nenhuma parada, e relay fora do ar por 3 s e por
  12 s;
- conexão mais lenta que o filme (8 Mbit/s): as paradas ficam cada vez mais raras em vez de uma
  a cada 20 s;
- envio de uma pessoa entupido por outros programas (ida e volta de 2 a 3 s): com cópias
  próprias, a sala fica pronta em 16 a 27 s e começa cerca de 10 s depois do clique, sem
  parar, com as imagens a cerca de 1 s uma da outra;
- três convidados no app em conexões de 100, 50 e 40 Mbit/s;
- Firefox e Chrome como convidados e como anfitriões do app, e páginas entre si; como
  convidados, também nas conexões piores;
- nenhum caminho direto entre os dois lados (app com app, app com navegador, navegador com
  navegador): o motivo aparece em até 20 s e **Tentar de novo** funciona quando o caminho volta;
- convidado com o disco quase cheio;
- pela internet, entre este computador e navegadores num servidor a 185 ms: início em 1,0 a
  1,6 s, saltos em 1,2 a 1,9 s e cerca de 70 Mbit/s;
- dois apps desta versão pelo relay publicado, que não mudou;
- salas que misturam esta versão com a 0.11.0: com cópias próprias, o app nos dois sentidos
  começa e salta junto, com as imagens a cerca de 0,03 s uma da outra; sem cópia, a pessoa
  continua na sala e a tela diz quem precisa atualizar (página publicada com o app novo e app
  antigo com a página nova);
- filmes em que a primeira imagem vem depois do som ou com um trecho sem imagem;
- filmes longos de 0,6 a 4,5 GB em H.264 e HEVC, com AC-3, E-AC-3 e AAC e várias legendas;
- quadros fora de hora, uso de CPU e de GPU em janela, em tela cheia e com a janela escondida;
- imagem do relay com HAProxy e pacote do Arch extraído e aberto, sem instalar.

Limites conhecidos: o Chrome como anfitrião envia só 4 a 10 Mbit/s numa conexão de 14 Mbit/s
com 0,1% de perda, e um salto para longe leva de 6 a 9 s; sem perda, envia 50 Mbit/s ou mais.
Atrasos de um lado só não aparecem no relógio da sala, e as imagens ficam separadas por cerca
de metade deles.

Não foram testados: Safari e celulares, execução em Ubuntu desta versão, duas casas com seus
próprios roteadores, as duas pessoas atrás do mesmo envio entupido, saída física de áudio e a
página publicada, que ainda é a da versão anterior.
