# Navegador

A página do sync2gether faz quase tudo o que o app faz, sem instalar nada: quem recebeu o
convite assiste por ela, e também dá para abrir uma sala. O filme vai direto de um
computador para o outro (WebRTC), sem passar pelo servidor.

## Como usar

### Entrar com o convite

1. Abra o link, como `https://sync2gether.pedrosales.dev/#4821-gato-lua`. O código fica
   depois do `#`: o navegador nunca o envia a um servidor. Sem o link, abra a página,
   clique em **Recebi um convite** e digite o código.
2. Diga como quer aparecer para os outros e clique em **Entrar**. A página lembra o nome
   neste navegador.
3. O filme começa a chegar sozinho. Quem já tem o mesmo arquivo pode clicar em **Já tenho
   este arquivo**: o navegador compara o conteúdo inteiro (BLAKE3) e só usa o arquivo se
   for igual. Se não for, avisa e o filme continua chegando. Numa série, **Usar meus
   arquivos** aceita vários de uma vez, e **Escolher pasta** aparece onde o navegador
   permite; a página confere o episódio atual e os dois seguintes.
4. Qualquer pessoa pode clicar em **Começar** e, depois, pausar, continuar, saltar e trocar
   de episódio. Quem entra com o filme em andamento vai direto para o ponto atual.

Os círculos mostram quem está na sala. Durante o filme eles ficam no canto superior direito
e abrem o painel com as pessoas, o filme e os episódios. Se a conexão cair, o player fica
aberto enquanto a página volta para a sala. Quando quem abriu encerra, aparece **Esta sala
já acabou**; o mesmo acontece ao abrir um convite antigo.

Se quem abriu a sala tem uma fila de episódios, há botões de episódio anterior e próximo e
um cartão com contagem ao fim de cada um (**Assistir agora** ou **Cancelar**). O próximo
episódio chega sozinho, com a faixa de áudio e a legenda embutida equivalentes, e o cache do
anterior só é apagado depois que o novo está confirmado.

### Abrir uma sala

1. Clique em **Escolher o filme**. A sala é criada na hora, e **Copiar convite** copia o
   link. O convite vale para o app e para o navegador, para até 8 pessoas.
2. O filme sai desta aba: **deixe-a aberta e à vista**. Navegadores reduzem a atividade de
   abas escondidas; o envio usa os eventos do canal de dados e um Worker (`ticker.js`), mas
   isso não garante a mesma velocidade.
3. **Trocar filme** mantém a sala e as pessoas. Ao fim do filme, **Escolher outro** também.
   Escolher vários episódios pela página ainda não é possível.

A página guarda as **Últimas sessões** como o app: as cinco mais recentes, com o filme, onde
parou, o dia e os nomes, só no `localStorage` deste navegador. Ela não consegue reabrir o
arquivo sozinha, então **Continuar** pede para escolhê-lo de novo e abre uma sala nova no
minuto certo. O **X** tira a entrada da lista.

O que cada pessoa recebe depende do arquivo:

- **MP4 (H.264, VP9 ou AV1 com AAC, Opus ou MP3) e WebM** são enviados como estão, em blocos
  conferidos por BLAKE3, para navegadores e para o app.
- **MKV com vídeo H.264 ou HEVC e áudio AAC, Opus ou MP3** é reempacotado por um Worker em
  WebAssembly, sem recodificar o vídeo e com escolha da faixa de áudio.
- **Áudio AC-3, E-AC-3 e DTS** precisa de um decodificador que o navegador não tem. A página
  avisa para abrir a sala pelo app ou escolher outro arquivo.

Quem está na sala consegue ver o IP dos outros, porque o filme vai de um computador para o
outro. A página diz isso antes de entrar e antes de convidar.

## O que funciona no navegador

A reprodução usa o `<video>` do navegador, sem decodificação própria:

- **Com o próprio arquivo**, funcionam os formatos que o navegador toca
  nativamente: em geral **MP4 com H.264 e AAC** e **WebM com VP8/VP9/AV1 e
  Opus**. Áudio **AC-3, E-AC-3 e DTS** não toca direto na maioria dos
  navegadores; a página avisa quando percebe que o áudio não está sendo
  decodificado.
- **Recebendo da sala**, formatos nativos de faixa única (como MP4 com
  H.264 e AAC ou WebM com VP8/VP9/AV1 e Opus) continuam usando o envio direto do
  arquivo original em blocos verificados por BLAKE3. Para **MKV** (e outros
  contêineres como AVI, TS e FLV), áudio **AC-3, E-AC-3 ou DTS**, ou arquivos
  com **múltiplas faixas de áudio**, o app do anfitrião reempacota o fluxo sob
  demanda para **MP4 fragmentado (fMP4)** usando os executáveis `ffmpeg` e
  `ffprobe` junto com `blood/reel`, o mesmo código que monta os trechos na página,
  **sem recodificar o vídeo** e convertendo apenas o áudio incompatível para AAC estéreo. A página
  reproduz o fluxo por **Media Source Extensions (MSE)**, usa um índice de
  quadros-chave para buscar qualquer posição rapidamente e permite escolher a
  faixa de áudio no menu de faixas do player sem perder a sincronia da sala.
- Se o computador do anfitrião não tiver `ffmpeg` e `ffprobe` disponíveis (no
  `PATH`, na pasta do executável ou em `SYNC2GETHER_FFMPEG_DIR`), o anfitrião
  faz fallback automático para o streaming direto do arquivo original com os
  avisos de formato habituais. Se o navegador não suportar o codec de vídeo (por
  exemplo, HEVC em navegadores sem decodificador), a página avisa para usar o
  app de desktop, já que recodificar vídeo fica fora do escopo.

A página também suporta legendas via `<track>` e WebVTT:
- **Legendas embutidas no streaming**: quando o anfitrião tem `ffmpeg` e
  `ffprobe` disponíveis, faixas de texto embutidas no arquivo (SRT/SubRip,
  ASS/SSA, WebVTT, `text` e `mov_text`) aparecem no menu de faixas do player. Ao
  escolher uma faixa, o anfitrião extrai as falas sob demanda, converte para
  WebVTT (no caso de ASS/SSA, remove tags de estilo e comandos de desenho,
  mantendo o texto puro) e envia pelo canal cifrado da sala usando o mesmo
  transporte em pedaços das legendas externas. Legendas baseadas em imagem (PGS,
  VobSub, DVB) não têm texto e são ignoradas na listagem.
- **Legendas externas (`.srt` e `.vtt`)**: o convidado pode abrir um arquivo
  local (`.srt` é convertido para WebVTT na página) ou receber a legenda que o
  anfitrião compartilhar pelo canal cifrado da sala. A escolha do convidado
  fica ativa ao reconectar. Uma faixa embutida permanece em preparo até o
  anfitrião concluir a extração. Quando existem faixas
  embutidas e arquivo compartilhado ou local ao mesmo tempo, todos aparecem
  juntos no menu de faixas, com controle para ativar, desativar e ajustar o
  atraso.

No modo MSE, a página baixa o filme inteiro enquanto vocês assistem. Ela mantém
até três segmentos de cerca de 4 segundos pedidos ao mesmo tempo, e o
anfitrião prepara o próximo segmento enquanto envia o atual, para a conexão
não ficar parada entre um trecho e outro. Cada segmento é montado em pedaços de
0,5 s, e a página entrega ao player cada pedaço que chega, sem esperar o segmento
inteiro; por isso o começo e os saltos ficam rápidos mesmo em conexões lentas. O plano
começa na posição atual da sala. Durante uma reconexão, o vídeo continua com o que já
está no cache, e a página tenta de novo até conseguir (depois de 0,3, 1, 2 e 4 s, e então
a cada 8 s). Um segmento que o anfitrião não consegue preparar é pulado; três seguidos
encerram o envio com um aviso. O MSE sinaliza o fim quando a reprodução chegar ao último
trecho.
Trocar a faixa de áudio preserva o trecho já reproduzido e deixa os novos
segmentos substituir o que vem adiante; os segmentos da faixa anterior são
removidos do cache.

Quem recebe confirma, a cada 50 ms ou 256 KiB, os bytes que chegaram e quanto filme tem à
frente, em décimos de segundo. Com isso quem envia, no app ou na página, mede a vazão e o
menor atraso e deixa a caminho só o necessário, entre 128 KiB e 8 MiB
(`blood/room/pace.blood`). Com várias pessoas, quem já tem bem mais filme do que as outras
espera a vez, no app e na página. Só o app também divide a velocidade do envio enquanto
alguém tem menos de 4 s de filme.
Uma fila fixa pequena limitaria a vazão numa conexão distante: 128 KiB com 200 ms de ida e
volta são cerca de 5 Mbit/s, menos que um filme 1080p comum. Uma fila grande atrasaria a
resposta a um salto, porque o que já saiu chega antes do trecho novo. Sem nenhuma
confirmação por 20 s, o envio termina e quem recebe reconecta. A ordem é: os próximos 8
segmentos a
partir da posição atual, depois o resto do filme até o fim, depois o que ficou
para trás. Numa busca para um trecho que ainda não chegou, os pedidos em
andamento são cancelados e o download recomeça na nova posição.

Os segmentos e blocos verificados ficam no armazenamento local do navegador em
um espaço persistente identificado pelo arquivo: Origin Private File System
(OPFS) quando suportado (Chrome, Edge, Firefox no PC e Android), IndexedDB como
armazenamento em disco nos navegadores sem `createWritable` no OPFS (como Safari
no iOS, iPadOS e macOS), ou reserva limitada em memória com descarte LRU quando
o navegador bloqueia armazenamento persistente. O espaço em disco usa até 45% do
espaço livre reportado pelo navegador (limitado a 1,5 GiB em celulares e 4 GiB
no computador) e a reserva em memória fica em 48 MiB em celulares/aparelhos com
pouca memória e 128 MiB no computador. Quando o espaço acaba, a página descarta
primeiro o que já foi assistido e nunca o trecho atual. Em reconexões WebRTC,
trocas de rede ou suspensão em segundo plano no celular (`pagehide`/`pageshow`),
o cache permanece em disco e a reprodução retoma sem baixar tudo de novo. Ao
recarregar a página no modo de streaming, o navegador reconecta à sala, volta
a receber o filme automaticamente e reaproveita o cache em disco (o navegador pode
exigir um toque para ativar o som ou iniciar a reprodução por política de
autoplay). No modo com a própria cópia, o navegador exige escolher o arquivo
local de novo por segurança, mas um cache temporário no `sessionStorage` (nome
do arquivo sem caminho, tamanho, data de modificação e hash BLAKE3) evita
recalcular o hash ao escolher o mesmo arquivo. O cache do filme atual é apagado
ao sair explicitamente da sala; caches antigos de sessões abandonadas expiram
após 7 dias ou quando o espaço fica apertado.

O aviso sobre o vídeo mostra a velocidade e quanto do filme já foi baixado. Se
a conexão for mais lenta que o filme, a página estima quanto tempo pausado
evita travamentos até o fim, ou avisa que vai travar quando nem o espaço
disponível resolve. No modo MSE, a página também usa `ManagedMediaSource` (com
`disableRemotePlayback`) no Safari do iOS 17.1+, recusa perfis H.264 10-bit e
transcodifica áudio HE-AAC ou multicanal para AAC-LC estéreo. Em caso de queda
do canal direto WebRTC, o navegador mantém o vídeo em reprodução a partir do
cache e reconecta automaticamente com backoff exponencial, enquanto o relay
envia pings WebSocket periódicos para manter abas de celular ativas. No modo de
blocos diretos (formatos nativos como MP4 com H.264 e AAC), os blocos verificados
e a tabela de hashes também são persistidos no mesmo armazenamento em disco e
reaproveitados em buscas e reconexões.

Não há servidor TURN. Quando as duas redes bloqueiam conexão direta (NAT
simétrico nos dois lados, por exemplo), a página explica o motivo em menos de 20
segundos, oferece **Tentar de novo** e aceita o arquivo da própria pessoa. Quem abriu a
sala é avisado de quem está sem o filme. O vídeo nunca passa pelo relay.

Se o navegador bloquear o início com som, a página tenta começar sem som e
mostra **Toque para ativar o som**; se nem assim conseguir, mostra **Toque para
iniciar** (o botão some quando a reprodução começa ou ao sair da sala, e o clique
também pede reprodução respeitando o estado da sala).

No player do navegador:
- Atalhos de teclado (`Espaço`, `←`, `→`, `F`, `M`, `Shift+N` para o próximo
  episódio e `Shift+P` para o anterior) são ignorados quando um
  campo de texto ou controle deslizante (volume, barra de progresso) está em
  foco, e buscas por repetição de tecla são limitadas para não inundar a sala.
- As teclas de `1` a `6`, ou um toque no próprio círculo, enviam uma reação, com as
  mesmas regras do [app](uso.md). Com a preferência do sistema por menos movimento, as
  caras aparecem sem animação.
- A tecla `C`, um toque no próprio círculo ou **Falar com a sala**, com o filme pausado,
  abre o campo para escrever uma fala, com as mesmas regras do [app](uso.md).
- Em telas sensíveis ao toque, tocar sobre o vídeo mostra ou esconde os
  controles sem pausar a sala. No computador, um clique simples alterna
  reprodução após o intervalo de duplo clique, e dois cliques abrem ou saem da
  tela cheia (que mantém visíveis os controles e a barra superior com presença e
  saída).
- Comandos externos de mídia (`MediaSession`, teclas de mídia, fone,
  Picture-in-Picture e controles nativos de tela cheia) acionam play, pause,
  busca e troca de episódio (`nexttrack`/`previoustrack` registrados apenas
  quando há próximo/anterior na fila). Pausas feitas pelo navegador em aba oculta não pausam a sala
  para a outra pessoa.

## Segurança e privacidade

- A página entra no relay por WebSocket e envia exatamente os mesmos bytes que o
  app: `Join` (convidado) ou `Host`/`Accept`/`Alive` (anfitrião), SPAKE2 com o
  código e o canal Noise. O relay continua sem ver o código nem o conteúdo da
  sala.
- No convidado, o código é lido do fragmento do link e removido da barra de
  endereço logo em seguida. Para sobreviver a um recarregamento, o estado da
  sala (código, chave, modo de streaming e cache de hash do arquivo escolhido no
  convidado, sem caminhos de pasta; número da sala, segredo, palavras e chave de
  retomada no anfitrião) fica apenas no `sessionStorage` da aba, apagado ao sair
  ou encerrar a sala, nunca em logs ou URLs.
- O nome da pessoa e as últimas sessões (filme, minuto, dia e nomes) ficam no
  `localStorage` deste navegador e não são enviados. O nome é visto só por quem está na
  mesma sala.
- No streaming, a oferta e a resposta WebRTC (incluindo as impressões digitais
  DTLS) passam pelo canal cifrado da sala, então outro computador não consegue
  se passar pelo anfitrião. No envio direto do arquivo original, cada bloco é
  conferido com a tabela de hashes BLAKE3, cujo resumo também veio pelo canal
  cifrado. No modo MSE, o índice de quadros-chave, o segmento de inicialização e
  os fragmentos fMP4 são gerados sob demanda pelo anfitrião e trafegam pelo
  mesmo canal de dados WebRTC (SCTP sobre DTLS autenticado com as impressões
  digitais trocadas no canal Noise), mantendo integridade e autenticidade de
  ponta a ponta sem envolver o relay.
- **Limite importante:** quem publica a página controla o JavaScript que lê o
  fragmento. A garantia de "o servidor não vê o código" vale enquanto a página
  servida for a deste repositório. O app de desktop não depende disso.
- A página publicada usa uma política de conteúdo estrita (`script-src 'self'`,
  `connect-src 'self'`, `frame-ancestors 'none'`) e não carrega nada de
  terceiros. Os servidores STUN públicos da Cloudflare e do Google são usados só
  para descobrir o endereço externo no WebRTC.

## Publicação

A página e o relay são dois containers:

- `relay/Dockerfile`: o relay de sempre. Com `RELAY_WS_LISTEN=0.0.0.0:8080` ele
  também aceita navegadores por WebSocket em `/relay`. Veja
  [Salas pela internet e relay](relay.md#navegadores-por-websocket).
- `web/Dockerfile`: compila o WebAssembly e serve a página com Caddy na porta
  `8080`. O caminho `/relay` é repassado para `RELAY_UPSTREAM` (por padrão
  `sync2gether-relay:8080`), então a página e o WebSocket ficam na mesma origem.

No Coolify, publique o `web` com um domínio HTTPS (por exemplo
`assistir.exemplo.com`) e o relay na mesma rede Docker. No relay, configure:

```sh
RELAY_WS_LISTEN=0.0.0.0:8080
RELAY_WS_ORIGINS=https://assistir.exemplo.com
RELAY_WS_CLIENT_IP_HEADER=x-real-ip
```

Use `cf-connecting-ip` em vez de `x-real-ip` quando a página estiver atrás do
proxy da Cloudflare.

A página publicada é `https://sync2gether.pedrosales.dev`, usada por padrão
quando a sala está no relay padrão. Com outro relay, informe a página dele com
`--web-url URL` (ou `SYNC2GETHER_WEB_URL`); sem isso o app não mostra o link,
porque a página só conversa com o relay da própria origem. `--web-url ""`
desliga o link.

## Desenvolvimento

Depois de `bash scripts/check.sh`:

```sh
SYNC2GETHER_WEB_RELAY_URL=ws://127.0.0.1:7844/relay bash scripts/build-web.sh   # gera target/web
.cache/out/relay --listen 127.0.0.1:7843 --ws-listen 127.0.0.1:7844 \
  --ws-origin http://127.0.0.1:8000
python3 -m http.server -d target/web 8000
.cache/out/app --internet --relay 127.0.0.1:7843 --web-url http://127.0.0.1:8000
```

Abrir o app com janela segue as regras do [guia de desenvolvimento](desenvolvimento.md).

Para revisar ou capturar telas do navegador com estados fictícios, sem conectar
a um relay, gere o build de desenvolvimento com `--preview`:

```sh
bash scripts/build-web.sh --preview
python3 -m http.server -d target/web 8000
firefox --headless --screenshot="$PWD/.cache/web-paused.png" --window-size=1440,900 \
  "http://127.0.0.1:8000/?preview=paused"
```

Os cenários de `web/preview/` são:

- início: `entry`, `sittings`, `invite`, `join`, `connecting` e `room-over`;
- quem abriu a sala: `host-empty`, `host-waiting`, `host-ready`, `host-resuming` e
  `host-refused`;
- quem entrou: `guest-choosing`, `guest-ready`, `guest-own`, `guest-different` e `episodes`;
- filme: `player`, `panel`, `host-panel`, `paused`, `awaited`, `loading`, `reconnecting`,
  `ended`, `guest-ended`, `countdown`, `faces`, `reacting`,
  `reacting-together`, `talking`, `talking-paused`, `conversation`, `quiet`,
  `audio-menu`, `subtitles` e `subtitles-menu`.

`&theme=light` e `&theme=dark` são opcionais. O build padrão
(`bash scripts/build-web.sh`) e o `web/Dockerfile` nunca incluem `web/preview/` e ignoram
`?preview=`.

O código fica em:

- `blood/room/`, `blood/secure/`, `blood/link/` e `blood/reel/`: o mesmo código do app;
- `blood/page/`: convidado, anfitrião, cache de blocos, planejador do download e servidor
  do canal de dados, sem I/O e testados nativamente;
- `blood/web/`: as exportações para WebAssembly e o JavaScript que as carrega;
- `web/static/`: a página, os tokens CSS gerados a partir de `blood/room/theme.blood`
  (`tokens.css`, conferidos por `scripts/check.sh`), o controlador do anfitrião
  (`host.js`), as pessoas, a sala e as últimas sessões (`people.js`, `lobby.js`,
  `sittings.js`), o streaming WebRTC e MSE local do anfitrião (`host-stream.js`), a fila
  de episódios (`episodes.js`), o
  controlador MSE (`mse.js`), o armazenamento dos segmentos baixados
  (`segment-store.js`), o Worker de remux MKV (`remux-worker.js`), os controles e avisos
  sobre o vídeo (`ui.js`, `subtitles.js`, `style.css`), o adaptador do `<video>`, o Worker
  de hash e o Service Worker que responde aos pedidos de trecho do vídeo;
- `web/preview/`: fixtures e ponto de entrada usados apenas com
  `scripts/build-web.sh --preview` para revisão visual e capturas em `.cache/`;
- `blood/stream/` e `blood/kitchen/`: o streaming no app e a conversão com ffmpeg.

Testes:

- `blood test page`: papéis, download, cache e protocolo do canal de dados;
- `tests/page.sh`: a página compilada contra respostas gravadas, partes de cada
  filme iguais às do app e duas páginas numa sala pelo relay (código errado, início em
  sincronia, pausa, salto, filme recebido, queda e volta de cada lado), e as regras das
  últimas sessões;
- `tests/group.sh`: quatro páginas numa sala; em outra, arquivo próprio, arquivo diferente,
  troca de filme, sala acabada e **Continuar** no minuto certo; na última, um filme cujo
  primeiro trecho não pode ser preparado;
- `tests/web.sh`: app como anfitrião de Firefox e Chrome reais, com um MKV sintético com
  duas faixas AC-3 e legendas SRT e ASS: conexão direta bloqueada e refeita com **Tentar de
  novo**, conversão, início em sincronia, legendas, salto,
  troca de áudio e filme inteiro baixado; depois várias páginas na mesma sala, uma fila de
  episódios e, no sentido contrário, uma sala aberta no navegador com o app assistindo.

Nos dois últimos, qualquer erro lançado pela página reprova o teste.

## Validação

Em CachyOS (Arch), com relay e anfitrião no mesmo computador e o Firefox e o Chrome sem janela,
`tests/page.sh`, `tests/web.sh` e `tests/group.sh` passam na versão em Blood: a página entra
pelo link, tira o código da barra de endereço, confere a cópia local ou recebe o filme (MP4
direto e MKV com duas faixas AC-3), começa junto, salta, troca de áudio e de episódio, e abre a
sala como anfitriã para o app. Os testes usam reprodução sem som e autoplay liberado nas
preferências do navegador de teste.

Em conexões emuladas e pela internet até um servidor a 185 ms, a página também recebeu e enviou
um filme de 1080p sem parar; os números estão em
[Streaming, saltos e quedas de conexão](validacao.md#streaming-saltos-e-quedas-de-conexão).
A imagem do navegador fica em geral a cerca de 0,1 s ou menos da do anfitrião.

Ainda não foram testados: Safari (desktop e iOS), navegadores de celular, duas casas com seus
próprios roteadores e a página atrás do proxy da Cloudflare.
