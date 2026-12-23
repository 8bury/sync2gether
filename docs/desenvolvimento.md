# Desenvolvimento e testes

Dependências, modo demo e verificações. Execute os comandos na raiz do projeto.

[Voltar ao README](../README.md)

## Ambiente de desenvolvimento

O app é compilado em Linux x86-64. `scripts/blood-tools.sh`, chamado pelos outros
scripts, usa o Blood 0.0.20 de `~/.blood` ou baixa o arquivo oficial para
`.cache/blood-tools/`, junto com o wgpu-native, conferindo o conteúdo por SHA-256. Ele
não mexe na versão global.

No Arch Linux:

```sh
sudo pacman -S --needed git curl python clang lld mpv ffmpeg libdatachannel libsodium wayland libxkbcommon libxcb harfbuzz fontconfig freetype2 dbus libglvnd vulkan-icd-loader
```

No Ubuntu 24.04, use os pacotes listados em `scripts/release-container.sh` e exporte
`SYNC2GETHER_CLANG=clang-19`. A libdatachannel não existe nessa distribuição, então o
script compila a versão fixada.

O app precisa de um driver Vulkan e de uma fonte sem serifa instalada.

## Compilar e abrir

```sh
bash scripts/check.sh
.cache/out/app
```

`check.sh` verifica e testa todos os pacotes e deixa em `.cache/out/` o app, o relay e a
página. Para compilar só o app:

```sh
bash -c 'source scripts/blood-tools.sh app && cd blood && blood build app.main -o ../.cache/out/app'
```

Não execute dois comandos `blood` ao mesmo tempo no mesmo checkout: o mais novo cancela
o outro.

## Modo demo

```sh
.cache/out/app --demo --demo-state synchronized
```

Os valores de `--demo-state` são `idle`, `browsing`, `connecting`,
`pending-approval`, `waiting`, `approval`,
`choosing`, `verifying`, `mismatch`, `stabilizing`, `player-error`, `ready`,
`synchronized`, `paused`, `reconnecting`, `peer-left` e `room-closed`. Eles usam as mesmas telas
do app, com dados fictícios e sem abrir player ou rede. Use `--demo-light` para o tema claro
e `--lang en` ou `--lang pt-BR` para escolher o idioma; sem `--lang`, a demo segue o idioma do sistema.

Para revisar o fluxo inicial, use `idle` para a tela de boas-vindas,
`browsing` para a lista e conexão manual, `connecting` para a tentativa de
conexão e `pending-approval` para a espera do convidado. `approval` continua
mostrando a solicitação na tela do anfitrião. `join-code` mostra a entrada com
código. As fontes Geist (regular e medium) e Geist Mono (regular) estão
incorporadas em `assets/fonts/`, com a licença SIL OFL 1.1; a interface não lê
fontes do disco durante o desenho.

Os cenários `choosing`, `verifying`, `ready`, `mismatch` e `player-error`
permitem revisar a lista de arquivos, progresso, liberação do play e falhas.
Use os menus **⋯** para consultar e copiar os nomes fictícios. `approval` e
`waiting` exercitam a solicitação e o convite na preparação do anfitrião.
`peer-left` mostra o anfitrião depois que o convidado saiu da sala, e
`room-closed` mostra o convidado de volta ao início depois que o anfitrião
encerrou a sala.

Para salvar uma captura sem abrir janela:

```sh
mkdir -p .cache
.cache/out/app --demo --lang pt-BR --demo-state reconnecting --demo-shot .cache/reconnecting.png --headless-daemon
```

Para abrir qualquer janela sem mostrá-la nem roubar o foco, instale `sway` e use
`bash scripts/headless.sh COMANDO`.

Capturas de revisão e arquivos temporários ficam em `.cache/`, ignorada pelo Git.
Para capturar telas da página do navegador com estados fictícios (somente em
desenvolvimento, com `bash scripts/build-web.sh --preview`), veja
[Convidado no navegador](navegador.md#desenvolvimento).

O fluxo das telas foi decidido num protótipo React em `prototype/`, com o kit
Stageshow. Ele roda com `npm install` e `npm run dev` dentro da pasta e serve
de referência visual; veja `prototype/README.md`.
As quatro imagens do README, em `docs/images/`, foram geradas pela versão 0.9.0 em
960 × 640 e usam dados fictícios.

## Idiomas

Todo texto visível do app fica em `blood/words/`, com um arquivo por idioma e os mesmos
campos; o compilador aponta campos faltando. Os textos da página ficam em `web/static/`.

## Verificações

As instruções do projeto estão em [AGENTS.md](../AGENTS.md). `bash scripts/check.sh`
também confere que o código não tem comentários, que as respostas gravadas em
`tests/saved/` continuam iguais e que `web/static/tokens.css` corresponde ao tema do app.

Os [testes de ponta a ponta](../blood/README.md#testes-de-ponta-a-ponta) exigem mais
programas e não fazem parte do `check.sh`:

```sh
bash tests/app.sh        # sway, grim, wtype, wl-clipboard e ImageMagick
bash tests/web.sh        # os mesmos, mais Node 22 ou mais novo, Firefox e Chrome ou Chromium
bash tests/player.sh     # libmpv e ffmpeg
bash tests/page.sh       # Node 22 ou mais novo e ffmpeg
bash tests/films.sh      # ffmpeg
bash tests/kitchen.sh    # ffmpeg
docker build -f relay/Dockerfile -t sync2gether-relay . && bash tests/relay.sh
```

Os que abrem janelas usam uma sessão oculta e saída de áudio nula. Eles não comprovam
saída física de som, desempenho em outras placas nem rede entre dois PCs.

O CI roda em cada push para `main` e em cada pull request: verifica, empacota, instala e
abre o app em containers Arch e Ubuntu 24.04, roda `page.sh`, `films.sh` e `kitchen.sh`, e
constrói e testa as imagens do relay e da página.

## Comparar com a versão em Rust

O código da 0.9.0 está na tag `v0.9.0`. Para gravar de novo as respostas depois de uma
mudança intencional na página, compile tudo e rode, com o relay em execução para o
segundo comando:

```sh
node tests/page.mjs .cache/out/page tests/saved/page.json .cache/clips .cache/out/compare --record
node tests/pages.mjs .cache/out/page tests/saved/room.json ws://127.0.0.1:7844/relay --record
```
