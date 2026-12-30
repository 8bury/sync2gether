# Código em Blood

Workspace Blood 0.0.27 com o app, o relay e a lógica da página do navegador.

## Organização

- `room/`: mensagens, relógio, sessão, anfitrião, convidado, driver do player,
  legendas, blocos e tema, sem I/O.
- `secure/`: SPAKE2 e Noise sobre libsodium.
  BLAKE2s e HKDF vêm da biblioteca padrão do Blood. Código sem auditoria.
- `link/`: conexão cifrada do convidado e do anfitrião pelo relay, sem I/O.
- `reel/`: partes fMP4 do filme para o navegador e quadros-chave de MKV e MP4. A
  leitura e a escrita dos arquivos são da biblioteca
  [remux.blood](https://github.com/8bury/remux.blood), fixada por commit nos
  `package.blood`; aqui ficam só as faixas aceitas, os limites e os textos.
- `words/`: idiomas e todos os textos visíveis (português do Brasil e inglês).
- `peer/`: endereços de rede. `net/`: salas pelo relay e na rede local, com
  aprovação, entrada direta por chave e descoberta.
- `player/`: libmpv carregada em tempo de execução. `card.c` cria um contexto
  OpenGL sem janela, onde o vídeo é decodificado e desenhado na placa, e copia a
  imagem pronta para a janela Vulkan. Sem placa ou driver, `shim.c` desenha no
  processador. `SYNC2GETHER_VIDEO_DRAWING=software` força esse caminho.
- `rtc/`: canal de dados WebRTC sobre libdatachannel. `steady.patch` troca o controle de
  velocidade do usrsctp por um que não para em redes com perda.
- `stream/`: streaming P2P, cache em disco e proxy HTTP. `kitchen/`: conversão
  para o navegador com os programas `ffmpeg` e `ffprobe`.
- `player/probe/` e `kitchen/check/`: programas usados por `tests/player.sh` e
  `tests/kitchen.sh`.
- `jobs/`: identidade dos arquivos, preferências e últimas sessões. `dialog/`: portal de arquivos.
- `desk/`: regras entre salas, player e telas, sem janela.
- `screens/`: desenho das telas, sem I/O. `app/`: argumentos, janela, modo demo,
  tarefas em segundo plano e diagnóstico.
- `page/`: regras da página, testadas nativamente. `web/`: exportações para
  WebAssembly e o JavaScript que as expõe.
  As telas da página continuam em `web/static/` na raiz.
- `relay/`: servidor intermediário (TCP e WebSocket, com PROXY protocol atrás de um
  proxy TLS).
- `compare/`: programa usado pelos testes de `tests/`.
- `vendor/`: `ui`, `abi`, `color`, `gpu` e `motion` do Blood v0.0.27 (MIT), sem testes
  e exemplos. A cópia local contorna https://github.com/anomalyco/blood/issues/229 e
  muda só o `ui`: cria o wgpu só com Vulkan, o único que ela usa, para a janela abrir
  sem carregar o OpenGL; reaproveita a textura de cada quadro do filme; esconde o
  ponteiro e o desenha pelo tema onde falta o cursor-shape; mantém a tela acesa durante
  o filme; e redesenha animações contínuas a 30 quadros por segundo.

## Ferramentas e verificações

`scripts/blood-tools.sh` usa o Blood 0.0.27 de `~/.blood` ou baixa o arquivo
oficial para `.cache/blood-tools/`, junto com o wgpu-native. O conteúdo é
conferido por SHA-256. Ele também compila a versão fixada da libdatachannel com o
controle de velocidade de `rtc/steady.patch`; a do sistema não serve.

No Arch Linux:

```sh
sudo pacman -S --needed clang lld cmake mpv ffmpeg openssl libsodium wayland libxkbcommon libxcb harfbuzz fontconfig freetype2 libglvnd vulkan-icd-loader
bash scripts/check.sh
```

O script verifica todos os pacotes, roda os testes e gera o app, o relay e a
página em `.cache/out/`. Não execute dois comandos `blood` ao mesmo tempo no
mesmo checkout: o mais novo cancela o outro.

```sh
.cache/out/app --lang pt-BR
.cache/out/app --demo --demo-state ready
.cache/out/relay --listen 127.0.0.1:7843
```

O app precisa de um driver Vulkan e de uma fonte sem serifa instalada; sem um
dos dois a janela não abre.

## Testes de ponta a ponta

`scripts/check.sh` roda os testes dos pacotes e confere respostas gravadas. Os testes
de `tests/` usam mídia sintética e, quando há janela, uma sessão oculta. Com
`SKIP_BUILD=1`, usam o que já está em `.cache/out/`.

| Script | O que verifica |
| --- | --- |
| `app.sh` | dois apps com janela, com o próprio arquivo e recebendo o filme, num filme e numa fila de episódios |
| `web.sh` | app como anfitrião de Firefox e Chrome reais, num filme, com três pessoas recebendo o filme e numa fila de episódios |
| `group.sh` | uma página abre um MKV e transmite para outras três, em Firefox e Chrome reais: início, pausa, salto, entrada com o filme em andamento e fim; em outra sala, arquivo próprio ou diferente, troca de filme, sala acabada e continuação |
| `player.sh` | libmpv real sem janela, com desenho na placa e no processador, e filmes com um trecho sem imagem |
| `page.sh` | respostas gravadas da página e duas páginas numa sala pelo relay e regras das últimas sessões |
| `films.sh [SEMENTE]` | partes de cada filme conferidas com o próprio filme, e filmes danificados |
| `kitchen.sh` | conversão com ffmpeg conferida com o próprio filme |
| `relay.sh [IMAGEM]` | imagem do relay: TLS, salas e limites por cliente |

`tests/saved/` tem respostas gravadas da versão 0.9.0, em Rust: mensagens, códigos,
legendas, planejamento do download, protocolo do canal de dados e as telas de uma sala
inteira. Elas mantêm a compatibilidade com quem ainda usa essa versão. Foram
regravadas só onde a fila de episódios acrescentou campos e a troca da faixa de áudio
passou a recomeçar a medição do download, e onde as salas com várias pessoas
acrescentaram a lista de quem está presente e a página passou a receber o filme sozinha.

## Limites

- **Windows e macOS:** não há pacote nem execução testada. O seletor de arquivos
  só existe para Linux, e o Blood não tem compilador pronto para Mac Intel.
- **Arrastar arquivos:** o pacote `ui` do Blood ainda não entrega arquivos soltos na
  janela; a fila usa o seletor de arquivos, o de pasta ou `--file`.
- **TLS:** o pacote `tls` do Blood se declara impróprio para produção e só fala
  TLS 1.3. O app o usa para chegar ao relay público. No servidor, quem termina o TLS
  é o HAProxy. O conteúdo da sala continua cifrado de ponta a ponta por dentro, mas
  esse código também não tem auditoria.
- **Vídeo:** a imagem é limitada a 2560 x 1440. Num ThinkPad T480 (Intel UHD 620),
  um filme 4K a 24 quadros por segundo fica em 24 numa janela 1920 x 1080, cerca
  de 23 em 2560 x 1440 e cerca de 16 em 3840 x 2160. No processador, fica em cerca
  de 8 em 2560 x 1440. NVIDIA e AMD não foram testadas.
- **Processadores:** os pacotes são gerados para x86-64 comum. Compilar sem
  `BLOOD_CPU` exige AVX2.
