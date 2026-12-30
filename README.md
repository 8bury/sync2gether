# sync2gether

Assista ao mesmo filme com quem está longe, no mesmo segundo. Uma pessoa escolhe o arquivo
e manda um link; as outras assistem pelo app ou pelo navegador, sem precisar ter o filme.

[Baixar](https://github.com/8bury/sync2gether/releases) ·
[Instalar](#instalação) · [Como funciona](#como-funciona) ·
[Screenshots](#screenshots) · [Desenvolver](#desenvolvimento)

![Sala com o filme Aurora e quatro pessoas, com os botões Começar e Copiar convite](docs/images/sala.png)

*Captura do modo demo offline, com dados fictícios. As imagens desta página
mostram a interface; não demonstram reprodução ou sincronização real.*

## Como funciona

1. Clique em **Escolher o filme**. A sala já está criada.
2. Clique em **Copiar convite** e mande o link para o grupo. Cabem 8 pessoas.
3. Quem recebe abre o link no navegador ou cola no app, em **Recebi um convite**. O filme
   chega sozinho; quem já tem o arquivo pode usar o seu.
4. Qualquer pessoa clica em **Começar**. Pausar, continuar e saltar valem para todos;
   volume, áudio e legendas são de cada um.

Se a internet de alguém falhar, a sala espera. Se for um grupo, espera pouco: quem ficou
para trás alcança os outros sozinho.

A sala acaba quando quem abriu a encerra. Para terminar outro dia, **Continuar** abre uma
sala nova no minuto em que vocês pararam. As últimas sessões ficam só no computador de quem
abriu.

O filme vai direto de um computador para o outro (WebRTC cifrado), por isso quem está na
sala consegue ver o IP dos outros. Um [relay](docs/relay.md) apresenta os computadores e
repassa mensagens cifradas de ponta a ponta; ele não recebe o vídeo. Também há
**fila de episódios**, salas na rede local ou VPN (em **Configurações → Opções avançadas de
rede**) e legendas compartilhadas. O [guia de uso](docs/uso.md) explica cada parte, e
[Navegador](docs/navegador.md) mostra o que muda sem o app.

A interface está disponível em português (Brasil) e inglês. Na primeira
abertura, o app segue o idioma do sistema (inglês quando ele não é português);
a escolha em **Configurações → Idioma** fica salva. O código da sala é o mesmo
nos dois idiomas, então pessoas com idiomas diferentes entram na mesma sala.

## Instalação

Há pacotes para **Arch Linux atualizado** e **Ubuntu 24.04**, em x86-64. No Windows e
no macOS, [entre pelo navegador](docs/navegador.md). A
[0.9.0](https://github.com/8bury/sync2gether/releases/tag/v0.9.0) é a última com
instaladores para esses sistemas, mas não troca o filme com a versão atual.

Use a mesma versão em todos os PCs. Para o filme ir de um computador para o outro, todos
precisam da 0.12.0 ou mais nova; quem tem uma versão antiga é avisado na sala.

Baixe o pacote e o arquivo `SHA256SUMS` em
[Releases](https://github.com/8bury/sync2gether/releases) e instale:

```sh
sudo pacman -U ./sync2gether-0.14.0-1-x86_64.pkg.tar.zst   # Arch Linux
sudo apt install ./sync2gether_0.14.0_amd64.deb           # Ubuntu 24.04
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

### Comece por aqui

Da segunda vez em diante, a tela inicial mostra onde vocês pararam.

![Tela inicial com o filme Aurora parado em 1:12:40, o botão Continuar e a lista de últimas sessões](docs/images/sessoes.png)

### Assistam juntos

Os círculos no canto mostram quem está assistindo e abrem o painel da sala.

![Player no modo demo, com vídeo fictício, quatro pessoas e o aviso de quem chegou](docs/images/player.png)

<details>
<summary>Ver a primeira vez e o tema claro</summary>

![Tela inicial da primeira vez, com Escolher o filme e Recebi um convite](docs/images/inicio.png)

O tema claro fica em **Configurações**, no ícone de engrenagem.

![Sala no tema claro, com dados fictícios do modo demo](docs/images/tema-claro.png)

</details>

## Antes da sessão

- O computador de quem abre a sala envia o filme para cada pessoa que não tem o arquivo.
  Quanto mais gente, mais conexão de envio é preciso; quem já tem o arquivo e usa o seu
  alivia os outros.
- Quem usa o próprio arquivo precisa do mesmo conteúdo completo. O app compara tamanho e
  hash BLAKE3; nomes diferentes são aceitos, mas remuxes e metadados alterados não.
- Pela internet, os PCs precisam de conexão TLS/TCP de saída para
  `relay.pedrosales.dev:7843`. Não é preciso abrir portas no roteador.
- Na rede local, a porta padrão da sala é TCP `7842` e a descoberta usa UDP
  `7841`, com multicast e broadcast IPv4. Se a sala não aparecer, use
  **Conectar por endereço**. O app não instala nem configura uma VPN.
- Em algumas redes, a conexão direta entre dois computadores não é possível. Nesse caso, o
  filme não chega e a pessoa precisa ter o próprio arquivo.

Veja o [guia de uso](docs/uso.md) para fila de episódios, rede local,
reações, falas, controles e atalhos (`1` a `6`, `C`, `Espaço`, `← / →`, `Shift+P` / `Shift+N`, `F`, `Esc`, `M`). Chamadas de voz podem acontecer em um aplicativo separado.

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
| [Uso](docs/uso.md) | Salas, últimas sessões, rede, controles e atalhos |
| [Desenvolvimento e testes](docs/desenvolvimento.md) | Dependências, demo, capturas e testes com vídeo sintético |
| [Arquitetura e sincronização](docs/arquitetura.md) | Módulos, libmpv, protocolo e correção de desvio |
| [Salas pela internet e relay](docs/relay.md) | Código da sala, criptografia, reconexão e publicação do servidor |
| [Navegador](docs/navegador.md) | Entrar e abrir salas pela página, formatos, limites e publicação |
| [Código em Blood](blood/README.md) | Pacotes do workspace, ferramentas, testes e limites |
| [Diagnóstico](docs/diagnostico.md) | Logs e pilhas das threads com GDB |
| [Empacotamento e Release](docs/empacotamento.md) | Pacotes para Arch Linux e Ubuntu e imagens do servidor |
| [Histórico de validação](docs/validacao.md) | Ambientes e cenários testados nas revisões anteriores |
| [Notas da versão 0.14.0](docs/releases/v0.14.0.md) | Falas por escrito durante o filme e conversa da sala |
| [Notas da versão 0.13.0](docs/releases/v0.13.0.md) | Reações com caras durante o filme |
| [Notas da versão 0.12.0](docs/releases/v0.12.0.md) | Salas para oito pessoas, telas novas e streaming rápido em conexões ruins |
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
Arch e Ubuntu 24.04, com mídia sintética e o relay em localhost: dois apps, o app
com três navegadores e quatro navegadores na mesma sala, em Firefox e Chrome. Veja os
[detalhes](docs/validacao.md#versão-em-blood) e os [limites conhecidos](blood/README.md#limites).

Não foram testados: dois PCs em redes diferentes, saída física de áudio, placas
NVIDIA e AMD, filmes longos e HDR. A criptografia não passou por auditoria.
