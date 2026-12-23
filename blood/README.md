# sync2gether em Blood

Workspace Blood 0.0.20 com o app, o relay e a página do navegador. As releases
continuam saindo do código Rust na raiz, que também serve de referência nos
testes de `interop/`. As duas versões conversam entre si pelo mesmo protocolo.

## Organização

- `room/`: mensagens, relógio, sessão, anfitrião, convidado, driver do player,
  legendas, blocos e tema, sem I/O. Equivale a `core/`.
- `secure/`: SPAKE2 e Noise sobre libsodium, compatíveis com `core/src/secure.rs`.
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
- `rtc/`: canal de dados WebRTC sobre libdatachannel.
- `stream/`: streaming P2P, cache em disco e proxy HTTP. `kitchen/`: conversão
  para o navegador com os programas `ffmpeg` e `ffprobe`.
- `jobs/`: identidade dos arquivos e preferências. `dialog/`: portal de arquivos.
- `desk/`: regras entre salas, player e telas, sem janela.
- `screens/`: desenho das telas, sem I/O. `app/`: argumentos, janela, modo demo,
  tarefas em segundo plano e diagnóstico.
- `page/`: regras da página, testadas nativamente. `web/`: exportações para
  WebAssembly e o JavaScript que as expõe com os mesmos nomes da versão Rust.
  As telas da página continuam em `web/static/` na raiz.
- `relay/`: servidor intermediário (TCP, TLS 1.3 e WebSocket). `trial/`: o mesmo
  relay com o limite por endereço ajustável, só para testes.
- `compare/`, `talker/`, `video/` e `interop/`: programas e testes de comparação.
- `vendor/`: `ui` e `abi` do Blood v0.0.20 (MIT), sem testes e exemplos. A cópia
  local contorna https://github.com/anomalyco/blood/issues/229 e cria o wgpu só
  com Vulkan, o único que ela usa, para a janela abrir sem carregar o OpenGL.

## Ferramentas e verificações

`scripts/blood-tools.sh` usa o Blood 0.0.20 de `~/.blood` ou baixa o arquivo
oficial para `.cache/blood-tools/`, junto com o wgpu-native. O conteúdo é
conferido por SHA-256. Onde não há pacote de libdatachannel, como no Ubuntu
24.04, ele compila a versão fixada.

No Arch Linux:

```sh
sudo pacman -S --needed clang lld mpv ffmpeg libdatachannel libsodium wayland libxkbcommon libxcb harfbuzz fontconfig freetype2 libglvnd vulkan-icd-loader
bash scripts/check-blood.sh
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
dos dois a janela não abre. A versão Rust usa OpenGL e não tem essas exigências.

## Pacotes e imagens

Execute em containers limpos, cada um com seu próprio checkout, como descrito em
[Empacotamento](../docs/empacotamento.md#versão-em-blood):

```sh
bash scripts/release-container-blood.sh deb
bash scripts/release-container-blood.sh arch
docker build -f blood/relay/Dockerfile -t sync2gether-relay-blood .
docker build -f blood/web/Dockerfile -t sync2gether-web-blood .
```

Os pacotes levam `libwgpu_native.so` em `/usr/lib/sync2gether/`; o do Ubuntu leva
também a libdatachannel. O relay é um binário estático em `FROM scratch`.

## Comparação com o Rust

Os testes de `interop/` usam mídia sintética e, quando há janela, uma sessão oculta:

| Script | O que verifica |
| --- | --- |
| `compare.sh [SEMENTE]` | respostas iguais para mensagens, códigos e legendas, e partes de cada filme conferidas com o próprio filme |
| `kitchen.sh` | conversão com ffmpeg conferida com o próprio filme, e a mesma descrição do app Rust |
| `rooms.sh` | testes de rede do Rust com conexões em Blood (`SIDES=both`, `host` ou `guest`) |
| `relay.sh` | testes `relay`, `web` e `web_host` do Rust pelo relay em Blood |
| `stream.sh` | streaming entre app Rust e Blood nos dois sentidos |
| `page.sh` | página em Blood contra a em Rust, e salas misturando as duas |
| `browser.sh` | `tests/browser.rs` do Rust com a página em Blood |
| `player.sh` | libmpv real sem janela, com desenho na placa e no processador |
| `app.sh` | dois apps em Blood com janela, com cópia própria e streaming |
| `web.sh` | app em Blood com Firefox e Chrome reais |

Diferenças conhecidas e intencionais:

- números decimais do JSON são lidos sem perder o último bit;
- `avcC` de perfil High sem a extensão de croma é aceito;
- o som não perde pacotes na troca de segmento, os tempos descontam o atraso do
  codificador e um filme danificado continua depois do trecho ruim, por causa da
  biblioteca remux.blood;
- MP3 é anunciado ao navegador como `mp3`, o nome que o Firefox aceita em MP4;
- filmes `.ts` são cortados no lugar certo e têm o áudio convertido;
- cabeçalhos MKV com índices, tags ou capítulos defeituosos ainda são abertos;
- uma linha ASS com `{` sem `}` termina, enquanto a versão Rust não termina;
- um filme cujo vídeo começa tarde, sem faixa de áudio escolhida, é convertido,
  enquanto a versão Rust recusa.

## O que impede remover o Rust

- **Windows e macOS:** não há pacote nem execução testada. O seletor de arquivos
  só existe para Linux, e o Blood não tem compilador pronto para Mac Intel.
- **TLS:** o pacote `tls` do Blood se declara impróprio para produção e só fala
  TLS 1.3. O app o usa para chegar ao relay público. No relay, termine TLS num
  proxy à frente. O conteúdo da sala continua cifrado de ponta a ponta por
  dentro, mas esse código também não tem auditoria.
- **Vídeo:** a imagem é limitada a 2560 x 1440. Num ThinkPad T480 (Intel UHD 620),
  um filme 4K a 24 quadros por segundo fica em 24 numa janela 1920 x 1080, cerca
  de 23 em 2560 x 1440 e cerca de 16 em 3840 x 2160. No processador, fica em cerca
  de 8 em 2560 x 1440. NVIDIA e AMD não foram testadas.
- **Processadores:** os pacotes são gerados para x86-64 comum. Compilar sem
  `BLOOD_CPU` exige AVX2.
- **Testes:** `interop/` usa a versão Rust como referência.
