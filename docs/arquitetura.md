# Arquitetura e sincronização

A implementação do MVP, a integração com libmpv e os limites da sincronização.

[Voltar ao README](../README.md)

## Estado atual

O MVP implementa reprodução local com libmpv, salas de duas pessoas pela
internet (via relay, com código e criptografia de ponta a ponta) ou por TCP direto na rede local,
verificação do conteúdo dos arquivos, play/pause/seek coordenados pelo anfitrião,
correção de desvio e reconexão automática do convidado. Volume e seleção de
faixas de áudio e legendas são locais.

A sessão só permite play quando ambos carregaram arquivos com o mesmo hash
BLAKE3 e nenhum player está bloqueado. O hash cobre o arquivo inteiro e é
calculado em segundo plano. Arquivos grandes podem levar algum tempo para
ficarem prontos. Cópias com remux ou metadados diferentes são consideradas
arquivos diferentes, mesmo quando o conteúdo audiovisual parece igual.

A perda de conexão, um erro de reprodução ou fim do filme pausa a sessão.
Quando um player precisa aguardar cache (`paused-for-cache`), a sessão entra em
espera de buffer (`waiting_buffer`) com indicador de carregamento nos dois PCs e
retoma automaticamente após a estabilização do cache (ou permanece pausada se o
usuário pausar manualmente). Após a reconexão de rede, os players mantêm o
player aberto quando o filme não mudou, recuperam a posição do anfitrião e
aguardam um novo play. Fechar o anfitrião encerra a sala; não há transferência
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

Com placa, a decodificação usa `hwdec=auto-safe`; se nenhum decodificador servir, o
libmpv usa o processador. HDR e fidelidade de cor ainda precisam de validação.

O modo demo permanece offline, com dezesseis cenários fictícios. Ele não inicia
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
  tem as telas em JavaScript. Veja [Navegador](navegador.md).

### Streaming P2P

O vídeo vai direto entre os dois participantes por canais de dados WebRTC
(libdatachannel no app, o próprio navegador na página), com descoberta por STUN; nenhum
byte de vídeo passa pelo relay. As impressões digitais DTLS são trocadas pelo canal
cifrado da sala.

- `stream` envia fragmentos de 16 KiB, ajusta a janela à vazão medida e cancela pedidos
  ao saltar. No convidado, guarda blocos de 256 KiB conferidos por BLAKE3 num cache em
  disco e os entrega ao libmpv por um proxy HTTP em `127.0.0.1` com token aleatório. Em
  quedas curtas, o cache e o proxy continuam ativos enquanto o túnel reconecta.
- `kitchen` prepara filmes que o navegador não abre direto (MKV, áudio AC-3/E-AC-3/DTS,
  `.ts` ou várias faixas de áudio), chamando os programas `ffmpeg` e `ffprobe`: copia o
  vídeo, converte só o áudio incompatível para AAC e extrai legendas de texto (SRT, ASS,
  WebVTT, `mov_text`). Legendas em imagem são ignoradas. Sem os programas, volta ao
  envio do arquivo original.
- `reel` monta as partes fMP4 e lê os quadros-chave do índice do arquivo, com a
  biblioteca [remux.blood](https://github.com/8bury/remux.blood).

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
2. Os dois players pausam, ajustam a posição e confirmam a preparação após
   o evento `playback-restart` do libmpv, com posição verificada.
3. Para reproduzir, o anfitrião escolhe um instante futuro comum. A margem é
   calculada a partir do atraso e da incerteza da conexão, entre 350 ms e 5 s.
4. O convidado confirma que recebeu e armou o agendamento. A thread de controle
   de cada player executa play no prazo local equivalente, sem esperar o
   heartbeat da rede ou um frame da interface.

Seek durante reprodução passa pela mesma preparação e retoma no horário
comum; seek em uma sessão pausada permanece pausado. Pause é imediato e
cancela preparações e agendamentos. A interface mostra essas fases e permite
cancelar a operação. Um novo seek substitui a operação anterior; confirmações
antigas não iniciam reprodução. A preparação expira após 10 s. Um agendamento
recebido tarde, não confirmado ou executado com atraso local superior a 80 ms
é cancelado e a sessão volta a ficar pausada.

Os relógios são monotônicos. Ping/pong usa quatro timestamps, medidos na
recepção e no envio da rede, para descontar o processamento remoto. O filtro
usa uma janela de até 16 amostras, priorizando as de menor atraso; três amostras
válidas são necessárias antes de iniciar. Uma medição vale por 10 s: relógios
monotônicos divergem menos de 0,1 ms por segundo, então uma retenção curta da
rede não invalida a estimativa nem pausa o filme. A conexão é considerada
perdida após 5 s sem receber nada do parceiro, que envia algo a cada 200 ms;
só então os dois lados pausam e o convidado tenta reconectar. Assimetria de
rede continua sendo uma fonte de incerteza, não eliminada por esse cálculo.

O player informa posição, instante da medição e velocidade efetiva a cada
50 ms. O controlador extrapola a posição para o instante atual e monitora a
sessão a cada 20 ms; posições com mais de 350 ms não provocam correções.
Desvios filtrados acima de 80 ms iniciam correção proporcional de velocidade,
limitada a ±2%; abaixo de 35 ms ela termina. Desvios acima de 600 ms que
persistem por 500 ms usam seek. Pausado, o limite é 100 ms por 200 ms.
Há intervalo mínimo de dois segundos entre seeks periódicos e um período
para o player estabilizar após operações. Play e pause não provocam seek
apenas por mudarem a revisão do estado.

Heartbeats e posições dos participantes são enviados a cada 200 ms; mudanças
de operação são enviadas imediatamente. A interface distingue o desvio contra
a linha do tempo da sala da diferença estimada entre os players, quando
existem medições recentes. Esses valores não medem o instante físico em que
cada monitor ou dispositivo de áudio apresentou o conteúdo.

O protocolo agora é versão 5, incluindo nomes, progresso de verificação, estado
de buffer (`buffering`, `waiting_buffer`), telemetria compacta de cache P2P
(`stream_progress`, com intervalos em cache em permille de bytes) e negociação
de streaming P2P direto por WebRTC (`WebStreamOffer`, `WebStreamAnswer`,
`StreamStop`) dentro da sala, usada tanto para convidados no app de desktop
quanto no navegador. O streaming só começa com um pedido do convidado: o
anfitrião anuncia um convite em `stream_invite` na presença, e uma oferta sem
pedido é recusada. `StreamStop` leva `ended` quando a pessoa parou de propósito;
esse fim vale para qualquer identificador de sessão e não é seguido de
reconexão, ao contrário das recusas e falhas de transporte. `web_host` e
`web_stream` na presença indicam quando o anfitrião está no navegador e pronto
para enviar por WebRTC. Esses campos têm valor padrão, então versões anteriores
do mesmo protocolo continuam compatíveis.

Salas na rede local recusam no handshake quem usa outro número de protocolo.
Salas pela internet não comparam esse número. O streaming entre aplicativos até
a versão 0.8.4 usava QUIC (`StreamRequest`, `StreamOffer`) e não conversa com o
WebRTC atual. Por isso cada lado anuncia `webrtc_stream` na presença. Quando o
outro lado não anuncia, o app não oferece streaming, explica que a outra pessoa
está com uma versão antiga e responde `StreamStop` a uma `StreamOffer` antiga
para que ela não fique esperando. A sincronização com cópias próprias continua
funcionando entre essas versões. Um convidado no navegador sempre usou WebRTC e
não depende desse anúncio.
