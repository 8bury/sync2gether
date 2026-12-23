# sync2gether

Assista ao mesmo filme com outra pessoa, à distância. Uma cópia local em cada
PC, com play, pause e posição de reprodução sincronizados pela internet, sem
VPN, ou pela rede local.

[Baixar](https://github.com/8bury/sync2gether/releases) ·
[Instalar](#instalação) · [Como funciona](#como-funciona) ·
[Screenshots](#screenshots) · [Desenvolver](#desenvolvimento)

![Tela inicial do sync2gether no tema escuro, com Criar sala, Entrar com código e Abrir um filme sozinho](docs/images/inicio.png)

*Captura do modo demo offline, com dados fictícios. As imagens desta página
mostram a interface; não demonstram reprodução ou sincronização real.*

## Como funciona

O sync2gether é um aplicativo de desktop para duas pessoas. Cada PC reproduz o
filme com libmpv. Quando ambos têm a cópia local, a conexão envia apenas
comandos e informações de sincronização; quando apenas o anfitrião tem o
arquivo, o convidado pode assistir por **streaming P2P direto (WebRTC cifrado)**
sem passar vídeo pelo servidor relay.

1. Uma pessoa clica em **Criar sala** e recebe um código como `4821-gato-lua`.
2. Ela envia o código para a outra pessoa, que abre **Entrar com código**, digita e clica em **Entrar**.
3. Cada pessoa escolhe sua cópia do filme, ou o convidado clica em **Assistir por streaming P2P**
   para receber o arquivo direto do anfitrião com cache progressivo em disco. Quando ambos estão prontos, qualquer participante pode clicar em
   **Começar a assistir** e os dois entram no player juntos.
4. Play, pause e mudanças de posição acompanham os dois players. Volume,
   áudio e legendas são ajustados separadamente em cada PC.

Pela internet, os dois apps se conectam com TLS a um [relay](docs/relay.md) que
só repassa mensagens cifradas de ponta a ponta com uma chave derivada do código.
Salas na rede local ou VPN, com descoberta e aprovação de entrada, continuam
disponíveis em **Configurações → Opções avançadas de rede**.

O app também verifica os arquivos, agenda o início, corrige desvios, reconecta
o convidado sozinho e permite montar uma **fila de episódios** (escolhendo
vários arquivos ou uma pasta) com troca automática ao
fim de cada episódio, navegação pelo painel da sala e atalhos `Shift+P` e
`Shift+N`. É possível abrir um filme sozinho.

Quem não tem o app pode entrar como convidado **pelo navegador**, com um link
que o anfitrião copia na sala: com a própria cópia do filme ou por streaming
P2P direto (WebRTC). Também é possível **criar uma sala pelo navegador** para
assistir com a própria cópia em ambos os lados (com convidado no app ou no
navegador) ou **enviar o filme por streaming P2P (WebRTC)** direto da aba do
navegador anfitrião para um convidado no navegador ou no app de desktop
(incluindo MP4/WebM e MKV com vídeo H.264/HEVC e áudio AAC/Opus/MP3
reempacotado em WebAssembly para convidados no navegador). Para MKV com áudio
AC-3/E-AC-3/DTS assistido no navegador, use o app de desktop como anfitrião;
veja [Navegador](docs/navegador.md).

A interface está disponível em português (Brasil) e inglês. Na primeira
abertura, o app segue o idioma do sistema (inglês quando ele não é português);
a escolha em **Configurações → Idioma** fica salva. O código da sala é o mesmo
nos dois idiomas, então pessoas com idiomas diferentes entram na mesma sala.

## Instalação

Há pacotes para **Arch Linux atualizado** e **Ubuntu 24.04**, em x86-64. No Windows e
no macOS, [entre pelo navegador](docs/navegador.md) ou use a
[0.9.0](https://github.com/8bury/sync2gether/releases/tag/v0.9.0), a última com
instaladores para esses sistemas, que entra nas mesmas salas.

As salas pela internet no relay padrão exigem a 0.4.0 ou mais nova nos dois PCs; o
streaming entre dois apps exige a 0.9.0 ou mais nova.

Baixe o pacote e o arquivo `SHA256SUMS` em
[Releases](https://github.com/8bury/sync2gether/releases) e instale:

```sh
sudo pacman -U ./sync2gether-0.11.0-1-x86_64.pkg.tar.zst   # Arch Linux
sudo apt install ./sync2gether_0.11.0_amd64.deb           # Ubuntu 24.04
```

Os gerenciadores instalam as dependências, incluindo libmpv. O app
precisa de um driver Vulkan e de uma fonte sem serifa. Abra
**sync2gether** pelo menu de aplicativos ou execute `sync2gether` no terminal.
O seletor de arquivos usa o portal do desktop; em ambientes mínimos, configure
um backend como `xdg-desktop-portal-gtk` ou `xdg-desktop-portal-kde`.

Para conferir os arquivos baixados, execute na pasta dos pacotes:

```sh
sha256sum --ignore-missing -c SHA256SUMS
```

O pacote Ubuntu não é compatível com 22.04. O pacote Arch requer as bibliotecas
de um sistema atualizado.

## Screenshots

Todas as capturas abaixo usam os cenários fictícios do modo demo offline.

### Escolham o filme

Os dois arquivos aparecem lado a lado, com o resultado da comparação de
conteúdo entre eles, antes de começar.

![Etapa Filme no modo demo, com os dois arquivos conferidos lado a lado e a ação Começar a assistir](docs/images/preparacao.png)

### Assistam juntos

O player reúne a linha do tempo, play/pause, saltos de 10 segundos, volume,
faixas de áudio, legendas e tela cheia. A presença, no canto, mostra se a
outra pessoa está em sincronia e abre os detalhes da sessão.

![Interface do player no modo demo, com vídeo fictício e controles de reprodução](docs/images/player.png)

<details>
<summary>Ver a preparação no tema claro</summary>

O tema claro fica disponível em **Configurações**, no ícone de engrenagem do cabeçalho.

![Preparação no tema claro, com dados fictícios do modo demo](docs/images/tema-claro.png)

</details>

## Antes da sessão

- Os arquivos precisam ter o mesmo conteúdo completo. O app compara tamanho e
  hash BLAKE3; nomes diferentes são aceitos, mas remuxes e alterações de
  metadados podem tornar os arquivos incompatíveis. A verificação ocorre em
  segundo plano e pode levar algum tempo em arquivos grandes.
- Pela internet, os dois PCs precisam de conexão TLS/TCP de saída para
  `relay.pedrosales.dev:7843`. Não é preciso abrir portas no roteador.
- Na rede local, a porta padrão da sala é TCP `7842` e a descoberta usa UDP
  `7841`, com multicast e broadcast IPv4. Se a sala não aparecer, use
  **Conectar por endereço**. O app não instala nem configura uma VPN.
- Uma desconexão, falha do player ou fim do filme pausa a sessão. Se um player
  precisar carregar cache durante o streaming P2P, a reprodução exibe o status
  de carregamento, a velocidade e a barra de cache nos dois PCs e retoma
  sozinha assim que o buffer estabiliza; quedas rápidas do túnel P2P reconectam
  em segundo plano preservando o que já está em cache. Após reconexão de rede,
  os players recuperam a posição do anfitrião e aguardam um novo play. Fechar o
  anfitrião encerra a sala e avisa o convidado; quando o convidado sai, o
  anfitrião vê que a outra pessoa saiu, não uma queda de conexão.

Veja o [guia de uso](docs/uso.md) para conexão manual, fila de episódios, troca de arquivos,
controles e atalhos (`Espaço`, `← / →`, `Shift+P` / `Shift+N`, `F`, `Esc`, `M`). Chamadas de voz podem acontecer em um aplicativo separado.

## Desenvolvimento

O app, o relay e a lógica da página são escritos em
[Blood](https://github.com/anomalyco/blood), uma linguagem ainda em fase inicial,
com libmpv para reprodução. `scripts/blood-tools.sh` baixa e confere a versão usada.

Depois de instalar as [dependências de desenvolvimento](docs/desenvolvimento.md#ambiente-de-desenvolvimento),
o comando abaixo verifica tudo e gera o app em `.cache/out/app`:

```sh
bash scripts/check.sh
.cache/out/app
```

Para explorar a interface com dados fictícios, sem carregar filmes ou abrir sockets:

```sh
.cache/out/app --demo --demo-state ready
```

| Guia | Conteúdo |
| --- | --- |
| [Uso](docs/uso.md) | Salas, rede, arquivos, controles e atalhos |
| [Desenvolvimento e testes](docs/desenvolvimento.md) | Dependências, demo, capturas e testes com vídeo sintético |
| [Arquitetura e sincronização](docs/arquitetura.md) | Módulos, libmpv, protocolo e correção de desvio |
| [Salas pela internet e relay](docs/relay.md) | Código da sala, criptografia, reconexão e publicação do servidor |
| [Convidado no navegador](docs/navegador.md) | Link para navegador, cópia própria, streaming WebRTC, limites e publicação da página |
| [Código em Blood](blood/README.md) | Pacotes do workspace, ferramentas, testes e limites |
| [Diagnóstico](docs/diagnostico.md) | Logs e pilhas das threads com GDB |
| [Empacotamento e Release](docs/empacotamento.md) | Pacotes para Arch Linux e Ubuntu e imagens do servidor |
| [Histórico de validação](docs/validacao.md) | Ambientes e cenários testados nas revisões anteriores |
| [Notas da versão 0.11.0](docs/releases/v0.11.0.md) | Fila de episódios e som convertido sem falhas |
| [Notas da versão 0.10.0](docs/releases/v0.10.0.md) | Primeira versão em Blood, só para Linux |
| [Notas da versão 0.9.0](docs/releases/v0.9.0.md) | Streaming por WebRTC entre apps, fluxos unificados de sala e remux pelo ffmpeg |
| [Notas da versão 0.8.4](docs/releases/v0.8.4.md) | Streaming P2P mais confiável para navegador e celular, cache persistente e reconexão automática |
| [Notas da versão 0.8.3](docs/releases/v0.8.3.md) | Streaming para o navegador sem travar a cada 4 segundos com áudio convertido |
| [Notas da versão 0.8.2](docs/releases/v0.8.2.md) | Correções de sincronização, relay, streaming e página do navegador |
| [Notas da versão 0.8.1](docs/releases/v0.8.1.md) | Streaming para o navegador sem travar em conexões distantes e filme inteiro baixado durante a sessão |
| [Notas da versão 0.8.0](docs/releases/v0.8.0.md) | Legendas, MKV e criação de sala pelo navegador, com streaming a partir da página |
| [Notas da versão 0.7.1](docs/releases/v0.7.1.md) | Aviso quando a outra pessoa sai ou o anfitrião encerra a sala |
| [Notas da versão 0.7.0](docs/releases/v0.7.0.md) | Nova interface minimalista, temas claro e escuro e fluxo de entrada por código |
| [Notas da versão 0.6.0](docs/releases/v0.6.0.md) | Builds oficiais para Windows e macOS, reconexão P2P e barra de cache |
| [Notas da versão 0.5.0](docs/releases/v0.5.0.md) | Streaming P2P direto (QUIC E2EE), cache progressivo e validação |
| [Notas da versão 0.4.0](docs/releases/v0.4.0.md) | TLS no transporte do relay, modularização e validação |
| [Notas da versão 0.3.0](docs/releases/v0.3.0.md) | Novo fluxo das telas, validação e limites |
| [Notas da versão 0.2.0](docs/releases/v0.2.0.md) | Salas pela internet, validação e limites |
| [Notas da versão 0.1.0](docs/releases/v0.1.0.md) | Pacotes, validação e limites da release |

As instruções para agentes estão em [AGENTS.md](AGENTS.md).

## Validação e limites

O código em Blood foi testado em CachyOS (Wayland, sessão oculta) e em containers
Arch e Ubuntu 24.04, com mídia sintética e o relay em localhost: dois apps com cópia
própria e por streaming, e o app como anfitrião de Firefox e Chrome. Veja os
[detalhes](docs/validacao.md#versão-em-blood) e os [limites conhecidos](blood/README.md#limites).

Não foram testados: dois PCs em redes diferentes, saída física de áudio, placas
NVIDIA e AMD, filmes longos e HDR. A criptografia não passou por auditoria.
