# Arquitetura e sincronização

A implementação do MVP, a integração com libmpv e os limites da sincronização.

[Voltar ao README](../README.md)

## Estado atual

O MVP implementa reprodução local com libmpv, salas de até 8 pessoas pela
internet (via relay, com código e criptografia de ponta a ponta) ou por TCP direto na rede local,
verificação do conteúdo dos arquivos, play/pause/seek coordenados pelo anfitrião,
correção de desvio e reconexão automática do convidado. Volume e seleção de
faixas de áudio são locais. O anfitrião pode compartilhar legendas externas
com convidados do navegador e versões atuais do app; a presença anuncia essa
capacidade para manter compatibilidade com versões antigas. Convidados do app
podem abrir também um arquivo de legenda local.

A sessão só permite play quando quem está na sala tem o filme com o mesmo hash
BLAKE3 e nenhum player está bloqueado. O hash cobre o arquivo inteiro e é
calculado em segundo plano. Arquivos grandes podem levar algum tempo para
ficarem prontos. Cópias com remux ou metadados diferentes são consideradas
arquivos diferentes, mesmo quando o conteúdo audiovisual parece igual.

Um erro de reprodução ou o fim do filme pausa a sessão. Uma queda de conexão curta
não: por até 15 s os dois lados continuam o filme sozinhos, porque cada um já tem os
próximos segundos e os relógios quase não divergem nesse tempo. Se a conexão volta
antes disso, ninguém percebe; se não volta, ou se alguém usa um controle enquanto está
sem conexão, vale a regra de perda de conexão abaixo.
Quando um player precisa aguardar cache (`paused-for-cache`), a sessão entra em
espera de buffer (`waiting_buffer`) com indicador de carregamento em todos os PCs e
retoma automaticamente após a estabilização do cache (ou permanece pausada se o
usuário pausar manualmente). Após a reconexão de rede, os players mantêm o
player aberto quando o filme não mudou e recuperam a posição do anfitrião. Se a
sala estava tocando quando a conexão caiu e ninguém pausou, buscou ou trocou de
arquivo desde então, ela retoma sozinha pelo mesmo caminho da espera de buffer
(com "Carregando para retomar…") assim que os dois estiverem prontos, desde que
isso aconteça em até 60 s após a queda; caso contrário, aguarda um novo play e
o aviso de reconexão pede para reproduzir. Fechar o anfitrião encerra a sala; não há transferência
de coordenação. Quem sai da sala ou fecha o app envia `Bye` (com até 500 ms
para entregá-lo) antes de fechar a conexão. Ao recebê-lo, o convidado volta ao
início com o aviso de que o anfitrião encerrou a sala, e o anfitrião mostra que
a outra pessoa saiu, mantendo a sala aberta. Sem `Bye`, a queda é tratada como
perda de conexão e o convidado continua tentando reconectar até sair da sala.

A janela é do pacote `ui` do Blood e desenha com Vulkan (wgpu). O vídeo é
decodificado e desenhado pela API OpenGL do libmpv num contexto EGL próprio, sem
janela, e a imagem pronta é copiada para a janela Vulkan. A imagem é limitada a
2560 x 1440. Sem placa ou driver, o player desenha no processador;
`SYNC2GETHER_VIDEO_DRAWING=software` força esse caminho. Os comandos, a decodificação
e o áudio ficam em outra thread, e a janela só redesenha quando há imagem nova ou
mudança na tela, então pode ficar oculta sem travar o player.

O libmpv entrega cada imagem cerca de um quadro antes da hora e diz quando ela deve
aparecer. O app a copia para a placa assim que chega e só a troca na tela no momento
marcado: duas texturas se revezam (`Reel`, em `app/live.blood`), e a janela dorme até a
próxima troca (`Stage.pause`, em `app/window.blood`). O ritmo do filme não depende, assim,
de quanto demorou desenhar ou copiar cada imagem.

Com placa, a decodificação usa `hwdec=auto-safe`; se nenhum decodificador servir, o
libmpv usa o processador. HDR e fidelidade de cor ainda precisam de validação.

O modo demo permanece offline, com vinte e cinco cenários fictícios. Ele não inicia
player, lê filmes ou abre sockets. Os testes de layout não validam áudio,
vídeo, GPU ou sincronização entre PCs.

## Organização do código

A lista de pacotes está em [Código em Blood](../blood/README.md#organização). As
partes se ligam assim:

- **Sem I/O:** `room` tem mensagens, relógio, sessão, papéis de anfitrião e convidado,
  driver de reprodução e legendas; `secure` e `link` cuidam do código, da cifra e da
  reconexão pelo relay. O app e a página usam exatamente esse código, o que mantém os
  dois lados com o mesmo comportamento.
- **App:** `app` abre a janela e roda uma tarefa em segundo plano que chama `desk`, com
  as regras entre salas, arquivos, player e streaming. `desk` produz a visão que
  `screens` desenha; `screens` devolve pedidos e não faz I/O.
- **Textos:** `words` tem todos os textos nos dois idiomas. Uma mensagem já exibida
  mantém o idioma em que foi criada até ser substituída.
- **Rede:** `net` cuida das salas pelo relay e na rede local, com descoberta, aprovação
  limitada a uma vaga e tokens internos para reconexão.
- **Relay:** `relay` só conhece as mensagens de controle, nunca as da sala.
- **Página:** `page` tem o convidado, o anfitrião, o cache de blocos, o planejador do
  download (até três segmentos ao mesmo tempo, prioridade para a posição atual) e o
  servidor do canal de dados. `web` exporta tudo isso para WebAssembly e `web/static/`
  tem as telas em JavaScript. O MSE conserva o player e o cache durante reconexões,
  inicia o download na posição da sala e mantém a faixa de áudio atual em buffer
  enquanto chegam segmentos da nova. Veja [Navegador](navegador.md).

### Streaming P2P

O vídeo vai direto de quem abriu a sala para cada pessoa por canais de dados WebRTC
(libdatachannel no app, o próprio navegador na página), com descoberta por STUN; nenhum
byte de vídeo passa pelo relay. As impressões digitais DTLS são trocadas pelo canal
cifrado da sala.

- `stream` envia fragmentos de 16 KiB e cancela pedidos ao saltar. Quem recebe confirma,
  a cada 50 ms, os bytes que já leu e quanto filme tem à frente, em décimos de segundo
  (`Ack`). Com isso quem envia mede a vazão e o menor atraso, e mantém a caminho só o
  necessário: entre 128 KiB e 8 MiB (`room/pace.blood`). Assim um salto não espera uma
  fila longa na rede, e um enlace rápido e distante não fica ocioso.
- Com várias pessoas, o app de quem abriu a sala mede também a vazão somada de todas
  (`Uplink`). Enquanto alguém tem menos de 4 s de filme, como depois de um salto, cada
  transmissão ganha um limite de velocidade: quanto menos filme a pessoa tem, maior a
  parte dela. Quando todos têm folga, ninguém é limitado. Quem já tem bem mais filme do
  que os outros espera a vez, recebendo um fragmento a cada 500 ms para o enlace continuar
  medido.
- No convidado, `stream` guarda blocos de 256 KiB conferidos por BLAKE3 num cache em
  disco e os entrega ao libmpv por um proxy HTTP em `127.0.0.1` com token aleatório. Em
  quedas curtas, o cache e o proxy continuam ativos enquanto o túnel reconecta. Antes de
  receber um filme, o app apaga os mais antigos do cache até caber (no máximo 20 GiB
  guardados, com 1 GiB sempre livre no disco); se ainda faltar espaço, diz quanto liberar.
- A libdatachannel é compilada com `blood/rtc/steady.patch`, que troca o controle de
  congestionamento do SCTP: a perda isolada de um pacote, comum em Wi-Fi, não derruba
  mais a vazão pela metade. O mesmo patch faz a biblioteca guardar só um pouco mais do que
  cabe na janela atual. O resto fica em `stream`, onde um salto ainda pode descartar o que
  não saiu.
- Não há servidor TURN: sem caminho direto entre os dois computadores, o filme não chega.
  O app desiste 12 s depois da resposta de quem abriu a sala e a página, 15 s, ou antes, se
  o navegador avisar que a conexão falhou. A tela mostra o motivo e **Tentar de novo**.
  Uma conexão que já funcionou e caiu é refeita sozinha enquanto a sala existir.
- Cada pessoa tem a própria transmissão, com início, fim e falhas independentes. Os
  trechos convertidos ficam num cache comum (24 trechos no app; na página, 64 MB mais 32 MB
  por pessoa, até 256 MB), então quem está no mesmo ponto recebe a mesma conversão. O envio de quem abriu a sala
  cresce com o número de pessoas que assistem por streaming.
- `kitchen` prepara filmes que o navegador não abre direto (MKV, áudio AC-3/E-AC-3/DTS,
  `.ts` ou várias faixas de áudio), chamando os programas `ffmpeg` e `ffprobe`: copia o
  vídeo, converte só o áudio incompatível para AAC e extrai legendas de texto (SRT, ASS,
  WebVTT, `mov_text`). Legendas em imagem são ignoradas. Sem os programas, volta ao
  envio do arquivo original.
- `reel` monta as partes fMP4, em pedaços de 0,5 s, e lê os quadros-chave do índice do
  arquivo, com a biblioteca [remux.blood](https://github.com/8bury/remux.blood).
- Os identificadores das transmissões vão até 2^53 - 1: acima disso o JavaScript arredonda
  o número, e a página não reconheceria a própria resposta.

### Áudio contínuo no streaming para o navegador

O Chrome para o vídeo quando falta áudio entre dois segmentos do MSE; o Firefox
tolera buracos pequenos. Todo áudio convertido segue uma única grade de quadros
AAC de 1024 amostras a 48 kHz, contada desde o início do filme. `kitchen` converte
dois quadros a mais antes de cada segmento e `reel` os descarta, junto com o
atraso do codificador. Assim o último quadro de um segmento é igual ao primeiro
do seguinte e a emenda não tem buraco, repetição nem atraso. O filtro do FFmpeg
preenche com silêncio o áudio que começa depois, termina antes ou falta no
arquivo. A leitura começa pelo menos 0,5 s antes do segmento, porque o MKV pode
guardar o áudio antes do quadro-chave correspondente. `tests/kitchen.sh` compara o
som decodificado com o do filme, inclusive nas emendas; os tempos em milissegundos
do MKV ainda deslocam cada segmento em até 1 ms.

O som que termina antes do início do filme fica de fora. No Firefox, um quadro de áudio
que não ocupa tempo nenhum na linha do tempo faz o player descartar o vídeo até o próximo
quadro-chave.

Como proteção para anfitriões antigos e arquivos com defeito, `mse.js` salta
buracos de até 1,5 s em segmentos que já chegaram por inteiro.

## Reações

`room/reaction.blood` cuida das reações, sem I/O. Quem reage mostra a própria cara na
hora e envia `React`; o anfitrião repassa `Reacted`, com o número de quem reagiu, para os
outros. Uma versão que não conhece essas mensagens cairia ao recebê-las, então cada lado
anuncia `Presence.reactions` e só recebe reações quem anunciou. O limite é de uma reação a
cada 250 ms por pessoa, conferido por quem envia e pelo anfitrião. O tempo em que o rosto
fica na tela é decidido por cada tela (`screens/reactions.blood` e
`web/static/reactions.js`); nada é guardado.

## Falas

`room/talk.blood` cuida das falas do mesmo jeito: quem fala vê a própria fala na hora e
envia `Say`; o anfitrião repassa `Said`, com o número de quem falou, a quem anuncia
`Presence.talks`. O texto é uma linha de até 140 caracteres, sem controles nem marcas que
invertem a direção; `saying` limpa o que foi digitado e `valid_saying` recusa o resto,
derrubando a conexão como em qualquer mensagem inválida. Quem fala pode mandar 5 falas
seguidas e depois uma a cada 700 ms. O anfitrião aceita mais do que isso (12 e uma a cada
500 ms), para não perder falas que chegaram juntas depois de um atraso da rede.

O relay só vê a mensagem cifrada. O texto não vai para o disco nem para o diagnóstico. O
tempo na tela é decidido por `screens/talk.blood` e `web/static/talk.js`: enquanto o filme
está pausado, as falas ficam, até as 12 últimas.

O histórico da aba **Conversa** fica só na memória da interface (`Talk.keep` e
`screens/conversation.blood` no app, `web/static/chat.js` na página), com no máximo 200 falas.
O horário não vai na mensagem: cada lado marca a hora local em que a fala chegou, que é a hora
do envio mais o atraso da rede e fica certa em fusos diferentes. Desligar as falas na tela
também é local e não muda nada para os outros.

O decodificador que o Blood 0.0.20 gera para `Message` deixa de compilar quando o tipo
cresce demais (`inconsistent unit input`). Por isso `room/message.blood` lê à mão a chave
das mensagens grandes (`State`, `Presence` e `WebStreamAnswer`), como já fazia com
`Request`, sem mudar o formato delas.

### Fila de episódios

A fila pertence ao anfitrião e vive em `room/episodes.blood` (sem I/O):
ordem, episódio atual, contagem regressiva e troca em andamento. O anfitrião
anuncia tudo sem mudar a versão do protocolo: `Presence.episodes` indica que o par
conhece a fila, `Snapshot.episodes` leva um cursor (atual, anterior, próximo,
contagem e troca em andamento) em cada `State`, e a lista completa vai em páginas
`Episodes` de até 16 itens, uma por ciclo, apenas para quem anunciou suporte.
O convidado remonta as páginas em `EpisodeBook` e pede mudanças com
`EpisodeRequest`, que nomeia o episódio de destino: dois pedidos simultâneos de
"próximo" não pulam dois episódios.

Quando o arquivo termina nos dois lados, `room/host_episodes.blood` inicia a
contagem de 10 s e então pede que o próximo arquivo seja aberto (`LoadEpisode`).
Durante a troca os dois continuam na tela do player. Assim que ambos estão prontos
com o mesmo conteúdo, o anfitrião agenda o início comum, como em um play normal. Se
ninguém ficar pronto em 60 s (prazo estendido enquanto um dos lados confere o
arquivo), a troca termina e os dois voltam à preparação. Um salto feito fora da
reprodução não inicia sozinho.

No app, `desk` confere com antecedência o episódio atual e os dois seguintes, um
por vez, limitado a 40 MB/s durante a reprodução e parado enquanto alguém carrega
buffer. O convidado encontra a própria cópia pelo tamanho e confirma pelo hash;
sem cópia, quem assistia por streaming pede o novo filme automaticamente. As
faixas de áudio e legenda escolhidas seguem para o próximo episódio quando há uma
equivalente, e uma legenda compartilhada é trocada pelo arquivo `.srt` ou `.vtt`
de mesmo nome do novo episódio. Para convidados do navegador, o índice do próximo
episódio é preparado durante o atual.

### Salas com várias pessoas

Cabem 8 pessoas: quem abriu a sala e até 7 convidados. Cada convidado só conversa com
quem abriu, que ordena os pedidos e repassa o estado. Qualquer pessoa pode reproduzir,
pausar e saltar. Quem chega com a sala cheia recebe um aviso.

- **Lugares** (`room/session.blood`): cada convidado ocupa um lugar com presença,
  preparação e confirmação próprias. O início espera quem está acompanhando o filme.
- **Quem chega depois** não interrompe os outros: carrega o filme, recebe o ponto atual
  e entra tocando. Numa sala parada, espera-se por essa pessoa por até 4 s (8 s se ela é
  a única convidada). Quem acabou de entrar conta como a caminho mesmo antes de avisar que
  está recebendo o filme.
- **Quem fica sem o filme:** depois de 3 s sem o filme da sala e sem estar recebendo, a
  pessoa aparece como `stranded`, e os outros leem **Ana está sem o filme**. O início não
  espera por ela.
- **Internet ruim com duas pessoas:** a sala pausa e espera o tempo que for preciso, como
  sempre foi.
- **Internet ruim com três ou mais:** a sala espera até 4 s e segue. Quem ficou para trás
  alcança os outros sozinho. Se a mesma pessoa travar de novo em menos de 3 minutos, a
  sala não para por ela. Se mais da metade travar ao mesmo tempo, a sala espera.
- **Queda de conexão:** por até 15 s o filme continua para todos. Depois disso, com duas
  pessoas a sala pausa e espera; com três ou mais, segue sem quem caiu. O lugar fica
  guardado por 60 s, e a pessoa volta para ele com uma chave própria. Sair de propósito
  libera o lugar na hora.
- **Fim da sala:** a sala é efêmera e termina quando quem abriu a encerra. O código deixa
  de valer.
- **Últimas sessões** (`desk/sitting.blood` no app, `sittings.js` na página): só quem abriu
  a sala guarda o filme, a posição, o dia e os nomes, a cada 15 s e ao encerrar.
  **Continuar** cria uma sala nova e salta para a posição antes de alguém começar.

O estado da sala leva `crowd`: a lista de pessoas (nome e situação), o número de quem
recebe e quem pausou. Dela saem os avisos de quem entrou, saiu, caiu, voltou ou ficou para
trás. O campo é opcional: aplicativos e páginas anteriores à 0.12.0 entram numa sala com
várias pessoas e acompanham o filme, mas só mostram quem abriu.

### Salas pela internet

As conexões com o relay usam TLS por padrão para nomes públicos (terminado pelo
HAProxy da imagem do relay), protegendo o
canal de controle, o número da sala e o segredo de 128 bits do anfitrião. O
anfitrião mantém uma conexão de controle com o relay. Cada entrada chega
como um aviso nessa conexão; o anfitrião abre uma conexão de dados própria e
o relay junta as duas, passando a repassar bytes. Assim o lado do anfitrião se
comporta como um `accept` de TCP, e cada reconexão do convidado é uma nova
conexão de dados. Na conexão pareada, dentro do transporte TLS, o convidado
envia SPAKE2 (primeira entrada) ou pedido de retomada, e os dois fazem o
handshake Noise antes de qualquer mensagem da sala. Formato, limites e
garantias estão em [Salas pela internet e relay](relay.md).

O relógio filtrado mede o RTT através do relay, então a margem do início
agendado já inclui o desvio geográfico.

Ao fechar a janela, o aplicativo aguarda o encerramento da tarefa em segundo plano, do
player e das threads nativas do libmpv.

A sincronização usa preparação confirmada e início agendado:

1. O anfitrião ordena cada play ou seek e atribui um identificador à operação.
2. Os players pausam, ajustam a posição e confirmam a preparação após
   o evento `playback-restart` do libmpv, com posição verificada.
3. Para reproduzir, o anfitrião escolhe um instante futuro comum. A margem é
   calculada a partir do atraso e da incerteza da conexão, entre 250 ms e 5 s. Só
   passa disso quando a ida e volta é maior que 2 s: a margem então cresce o
   bastante para a confirmação do convidado chegar antes do prazo.
   O convidado anuncia em `rtt_ms` uma estimativa alta do atraso (percentil 90,
   pelo posto mais próximo, das amostras recentes de ping, que descarta um único
   pico isolado), e não o menor atraso, para que um uplink congestionado do
   anfitrião não faça a confirmação chegar depois do prazo. O prazo para a
   confirmação do convidado também usa essa estimativa.
4. O convidado confirma que recebeu e armou o agendamento. A thread de controle
   de cada player executa play no prazo local equivalente, sem esperar o
   heartbeat da rede ou um frame da interface.

Alguns arquivos têm um trecho sem imagem: a primeira só aparece depois do som, ou faltam
imagens no meio. O libmpv começaria direto na imagem seguinte, adiantado em relação à sala,
e seria levado de volta várias vezes. O módulo `player` segura essa imagem parada até a hora
dela e, quando o filme passa por um trecho assim, segue a posição do som.

Seek durante reprodução passa pela mesma preparação e retoma no horário
comum; seek em uma sessão pausada permanece pausado. O anfitrião lê os quadros-chave do
índice do arquivo (`kitchen/keys.blood`) e leva o salto para um deles, sem passar de um
quarto do salto nem de 8 s do ponto pedido. Um player que começa num quadro-chave não
precisa baixar e decodificar tudo desde o anterior, então o salto fica mais rápido em
todas as telas. **Continuar** uma sessão usa o quadro-chave anterior ao minuto guardado.

Num salto curto, vale o quadro-chave mais próximo. Num salto longo, a sala evita cair no
meio de uma fala. Para não perder uma linha da legenda que ainda está na tela, o libmpv
começa a ler no bloco (`Cluster`) do arquivo em que ela começa, até 10 s antes, e quem
recebe o filme teria de baixar esse trecho antes da primeira imagem. O índice de um MKV
costuma dizer quando cada linha aparece, quanto dura e em que bloco está
(`kitchen/lines.blood`). Por isso cada quadro-chave traz quantos segundos de filme ele
obriga a ler a mais, e `landing` (`room/session.blood`) escolhe o de menor custo entre essa
leitura e a distância do ponto pedido. Se cada pessoa tem a própria cópia, só a distância
conta.

Um seek que cai no fim do filme vai para o último segundo, porque vários players não
confirmam uma posição sem imagem; se ele já terminar ali nos dois lados, a sala não espera
uma retomada. A tela final aparece quando o player termina ou quando a sala para sozinha
nesse último segundo. Quem já está no último segundo não é corrigido: voltar um player que
terminou apagaria o fim do filme, e o próximo episódio não começaria.

Pause é imediato e cancela preparações e agendamentos. A interface mostra essas fases e
permite cancelar a operação. Um novo seek substitui a operação anterior; confirmações
antigas não iniciam reprodução. A preparação expira após 10 s. Um agendamento
recebido tarde, não confirmado ou executado com atraso local superior a 100 ms
é cancelado. Se a operação era uma retomada (play, seek durante reprodução ou
retomada automática) e falhou por buffer, por confirmação tardia ou por início
atrasado, a sala volta para a espera de buffer e tenta de novo após 500 ms
estável, com 500 ms a mais de margem a cada tentativa; depois de três novas
tentativas sem sucesso ela fica pausada de verdade e mostra o aviso de início
cancelado. O anfitrião ignora `Failed` de uma operação que já começou (a sala
já está tocando): quem falhou alcança os outros sozinho, pela regra de
reconciliação abaixo, sem pausar a sala. O convidado só mostra o aviso de
início cancelado quando o estado seguinte da sala é uma pausa definitiva.
O convidado no app tolera, como o do navegador, uma oscilação do indicador de
buffer durante o agendamento: só desiste antes do início se o relógio ou o
player deixarem de estar prontos ou se o player estiver bloqueado sem estar
carregando (fim do arquivo, erro).

Os relógios são monotônicos. Ping/pong usa quatro timestamps, medidos na
recepção e no envio da rede, para descontar o processamento remoto. O filtro
guarda as cinco amostras mais confiáveis: metade da ida e volta mais 0,05 ms por
segundo de idade. Assim, as medidas feitas com a rede livre continuam valendo
enquanto o filme é baixado, quando a fila atrasa só um dos sentidos e entortaria a
estimativa. Uma amostra impossível de conciliar com as guardadas, como depois de um
computador dormir, descarta todas e vale na hora. Três amostras recentes são
necessárias antes de iniciar, e uma medição vale por 60 s: relógios
monotônicos divergem menos de 0,1 ms por segundo, então uma retenção da
rede não invalida a estimativa nem pausa o filme. Respostas que levam mais de 5 s
não contam. O convidado pergunta a cada 200 ms, mas nunca deixa mais de três
perguntas sem resposta: numa subida entupida, por exemplo por um backup, presenças e
perguntas se acumulariam sem fim e as respostas chegariam velhas demais para valer.
Enquanto espera, ele ainda manda algo a cada 2 s. A conexão é considerada
perdida após 5 s sem receber nada do parceiro;
só então o convidado tenta reconectar. O filme continua nos dois lados por até 15 s, e
depois disso a sala segue a regra da seção anterior. Se a sala estava
tocando (ou retomando), a sessão do anfitrião guarda a intenção de retomar por
60 s e mantém `waiting_buffer`; quando o convidado volta, o anfitrião não faz a
busca de recuperação e, com todos prontos por 500 ms, inicia a retomada normal.
Um pedido de pause, de seek (que então permanece pausado), outro arquivo do
convidado, a saída explícita (`Bye`) ou o fim do prazo cancelam essa retomada.
Assimetria de
rede continua sendo uma fonte de incerteza, não eliminada por esse cálculo.

O player informa posição, instante da medição e velocidade efetiva a cada
50 ms. O controlador extrapola a posição para o instante atual e monitora a
sessão a cada 20 ms; posições com mais de 350 ms não provocam correções.
Desvios filtrados acima de 80 ms iniciam correção proporcional de velocidade,
limitada a ±4%; abaixo de 35 ms ela termina. A velocidade muda em passos de 0,005, só
quando o valor desejado se afasta pelo menos 0,75 passo do atual e no máximo a cada
500 ms (voltar a 1,0 é imediato), para o som não oscilar.
Desvios acima de 600 ms que
persistem por 500 ms usam seek. Pausado, o limite é 100 ms por 200 ms.
Nos 2,5 s seguintes a um início ou a outra operação, o limite de seek cai para
150 ms por 300 ms.
Há intervalo mínimo de dois segundos entre seeks periódicos e um período
para o player estabilizar após operações. Play e pause não provocam seek
apenas por mudarem a revisão do estado.

No convidado do navegador o seek é caro (um seek exato em vídeo com GOP longo
leva de 200 a 800 ms e o elemento `<video>` para enquanto isso), e o
`playbackRate` preserva o tom por padrão, então uma velocidade de 5% não é
audível como mudança de tom. Por isso, nesse modo, o limite de seek após o
início sobe para 450 ms, e desvios menores são corrigidos com velocidade de até
±5%, a partir de 60 ms e até ficarem abaixo de 20 ms. O app mantém ±4% e os limites
acima. Os navegadores demoram pelo menos 40 ms entre a ordem de tocar e o primeiro
som, então a página dá essa ordem 45 ms antes do instante combinado.

Reconciliação: fora de transições, sem preparação ou agendamento pendente, com
os dois arquivos iguais, relógio pronto e player pronto e sem buffer, se o
player local continua pausado por mais de 1,5 s enquanto a sala toca, o driver
reenvia `Pause { paused: false }`, antecedido de um seek para a posição da sala
se a diferença passa de 250 ms; se o player toca por mais de 1,5 s com a sala
pausada, reenvia `Pause { paused: true }`. A regra vale para o anfitrião e para
o convidado, no máximo uma vez a cada 2 s, nunca nos 2,5 s após um início e
nunca nos 2,5 s seguintes a um pedido local (play, pause ou seek enviado pelo
convidado), para não brigar com um pedido ainda em trânsito. Enquanto o player
diverge da sala, as correções por seek e por velocidade ficam suspensas: elas
não servem para um player parado e, em navegadores com seek lento, reiniciavam
a contagem de 1,5 s. Isso recupera pausas que o navegador fez sozinho com a aba
oculta (a página não as envia à sala) e convidados cujo início falhou depois
que a sala já tocava.

Espera de buffer: cada lado mantém uma trava (`BufferLatch`) que fica ativa
enquanto o player está realmente parado por falta de dados e só libera quando
há folga suficiente (3 s de cache demultiplexado, lidos do `demuxer-cache-time`
do libmpv, ou os tempos mínimos de cada modo). Depois de um salto demorado, 1 s
basta se o filme estiver chegando pelo menos 25% mais rápido do que toca. Quando
a pessoa para de novo pouco depois, a folga pedida dobra, até quatro vezes: numa
conexão mais lenta do que o filme, são menos interrupções em vez de uma a cada
poucos segundos. Um salto ou um bom tempo sem parar volta ao começo. Um
seek do próprio player não conta como buffer, mesmo que o player
informe buffer durante o seek; só um seek que fica sem resolver por mais de
1,5 s enquanto a sala quer tocar (sala tocando, em espera de buffer ou em uma
retomada) conta como travamento, como acontece num seek para uma região ainda
não baixada no streaming. No convidado do app em streaming, a reconexão do
WebRTC só conta como travamento quando o tempo de reprodução à frente (o
`demuxer-cache-time` do libmpv menos a posição, mais os bytes contíguos do
cache P2P que o libmpv ainda não leu, convertidos em segundos pela taxa média
do arquivo) fica abaixo de 2 s, e a trava pode liberar durante a reconexão
quando esse tempo chega a 3 s. Essa conta é refeita durante toda a tentativa de
reconexão. Quem trava avisa na hora, sem esperar a próxima presença. O anfitrião só
pausa a sala por buffer de um dos lados depois que ele persiste por 350 ms, o que filtra
uma oscilação sem atrasar um travamento real de forma perceptível.

As presenças, com a posição de cada pessoa, são enviadas a cada 200 ms junto com a
pergunta do relógio, ou mais devagar quando as respostas demoram. O estado da sala
é enviado imediatamente quando muda e repetido uma vez por segundo. A interface distingue o desvio contra
a linha do tempo da sala da diferença estimada entre os players, quando
existem medições recentes. Esses valores não medem o instante físico em que
cada monitor ou dispositivo de áudio apresentou o conteúdo.

O protocolo agora é versão 6, incluindo nomes, progresso de verificação, estado de buffer
(`buffering`, `waiting_buffer`), telemetria compacta de cache P2P (`stream_progress`, com
intervalos em cache em permille de bytes) e negociação de streaming P2P direto por WebRTC
(`WebStreamOffer`, `WebStreamAnswer`, `StreamStop`) dentro da sala, usada tanto para
convidados no app de desktop quanto no navegador. O streaming só começa com um pedido do
convidado, e uma oferta sem pedido é recusada. O app e a página fazem esse pedido sozinhos
ao entrar, a não ser que a pessoa use o próprio arquivo; `stream_invite` na presença existe
só para versões antigas, que ainda mostram um convite. `StreamStop` leva `ended` quando a
pessoa parou de propósito; esse fim vale para qualquer identificador de sessão e não é
seguido de reconexão, ao contrário das recusas e falhas de transporte. `web_host` e
`web_stream` na presença indicam quando o anfitrião está no navegador e pronto para enviar
por WebRTC.

Salas na rede local recusam no handshake quem usa outro número de protocolo. Salas pela
internet não comparam esse número. O streaming tem número próprio: cada lado anuncia
`stream_version` na presença. Até a versão 0.11.0 quem recebia não confirmava o que chegava
(`Ack`), e o anfitrião atual pararia de enviar. Quando o número é outro, o app e a página
não pedem nem enviam o filme e dizem quem está com a versão antiga. Um pedido vindo dela
recebe `StreamStop` com `ended`, mesmo com um identificador que o protocolo atual recusaria,
para que ela continue na sala sem ficar esperando nem tentar de novo. Um valor que ela não
conhece impediria a leitura da mensagem inteira e a faria reconectar sem parar; por isso o
anfitrião troca `stranded` (quem está sem o filme) por `idle` na lista de pessoas que manda
para ela. A sincronização com cópias próprias continua funcionando entre essas versões. A
página é sempre servida na versão atual; uma aba aberta antes de uma atualização precisa ser
recarregada.
