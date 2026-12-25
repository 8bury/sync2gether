# Salas pela internet e relay

Como as salas funcionam fora da rede local, o que o servidor intermediário vê
e como publicá-lo.

[Voltar ao README](../README.md)

## Visão geral

Os dois aplicativos abrem conexões de saída para o relay, então funcionam atrás
de qualquer NAT ou firewall que permita TCP/TLS de saída na porta `7843`. O
relay só pareia as conexões e repassa bytes. O vídeo nunca passa por ele: cada
PC continua reproduzindo a própria cópia. O tráfego de uma sala é da ordem de
poucos kB/s.

O relay padrão é `relay.pedrosales.dev:7843`. Outro servidor pode ser
informado em **Configurações → Opções avançadas de rede**, por `--relay` ou
pela variável `SYNC2GETHER_RELAY`.

O endereço aceita os esquemas explícitos `tls://host[:porta]` e
`tcp://host[:porta]`, além de endereços sem esquema:

- **nomes de host públicos** sem esquema (como `relay.pedrosales.dev:7843`)
  usam **TLS por padrão**;
- **endereços IP literais** (`127.0.0.1:7843`, `[::1]:7843`) e `localhost` sem
  esquema usam **TCP puro**, facilitando testes e uso local;
- `tls://` força TLS (inclusive em IP ou `localhost`) e `tcp://` força TCP puro.

Uma conexão configurada para TLS nunca faz downgrade silencioso para TCP puro
em caso de erro de certificado ou handshake.

## Código da sala

O código tem a forma `4821-gato-lua`:

- o **número** é atribuído pelo relay e serve apenas para encontrar a sala;
- as **duas palavras** são sorteadas pelo anfitrião, numa lista de 256 palavras
  sem acentos, e nunca saem do computador dele.

A digitação aceita maiúsculas, acentos e espaços no lugar dos hífens.

## Segurança

- O transporte até o relay usa **TLS 1.3** (pacote `tls` do Blood, com
  as raízes do sistema), autenticando o certificado e o nome do servidor e protegendo
  em trânsito o canal de controle (`Host`, `Accept`, `Join`, `Alive`), o número
  da sala e o segredo de 128 bits do anfitrião. Certificados não confiáveis ou
  com nome incompatível são recusados sem downgrade para TCP puro.
- Por dentro do transporte, na primeira entrada, os dois aplicativos executam
  SPAKE2 (curva Ed25519) com o código completo. O resultado é uma chave de 256
  bits. Quem observa ou controla o caminho, inclusive o próprio relay ou um
  proxy TLS à frente dele, não aprende o código e só testa um palpite por
  conexão.
- Cada conexão faz um handshake Noise `NNpsk0_25519_ChaChaPoly_BLAKE2s` com essa
  chave e chaves efêmeras novas. As mensagens da sala seguem cifradas com
  ChaCha20-Poly1305 e nonces sequenciais: quadros alterados, repetidos ou
  reordenados encerram a conexão.
- O nome do computador é trocado já dentro do canal cifrado.
- Três tentativas com código errado travam as entradas novas por 10 s. O tempo dobra a
  cada nova trava, até 5 minutos, e volta ao início quando alguém acerta. Quem já está
  na sala não é afetado e pode reconectar. Quem acerta o código entra sem aprovação,
  até completar 8 pessoas.
- As reconexões repetem apenas o Noise com a chave guardada em memória. Uma
  nova entrada com o código substitui essa chave.
- O relay vê endereços IP, horários, tamanhos de pacote e o número da sala.
  Ele não vê as palavras, as chaves, os nomes dos computadores, os nomes dos
  arquivos nem os comandos. Mesmo comprometido, não consegue ler nem injetar
  mensagens; consegue apenas derrubar ou atrasar a conexão.

## Reconexão

- O convidado reconecta sozinho, sem pedir o código de novo: na hora, depois de 0,5, 1
  e 2 s, e então a cada 3 s, com até 250 ms de variação para que várias pessoas não
  voltem juntas. A espera conta do começo de uma tentativa ao começo da outra. No app,
  uma chamada que ninguém atende é largada depois de 5 s e repetida na hora, então
  uma linha lenta tem tempo de responder e uma queda não atrasa a volta.
- O anfitrião mantém uma conexão de controle com mensagens de vida a cada 15 s.
  Se ela cair, a sala fica reservada por 2 minutos e o anfitrião a retoma com o
  mesmo número.
- Se o relay reiniciar, o anfitrião recria a sala com o mesmo número e segredo,
  e o convidado volta a entrar com a chave guardada. Durante essa janela, o
  convidado tolera até 130 s de "sala inexistente" antes de avisar que a sala
  foi encerrada.
- Fechar o app do anfitrião ou clicar em **Encerrar sala** fecha a sala no
  relay imediatamente.
- Quem sai envia `Bye` pelo canal cifrado. O outro lado mostra que a pessoa
  saiu ou que a sala foi encerrada, em vez de "Conexão perdida", e o
  convidado para de reconectar.

A latência acrescentada é o desvio geográfico até o relay. A margem do início
agendado já se ajusta ao RTT medido, que inclui esse desvio.

## Protocolo do relay

Mensagens de controle em JSON com prefixo de tamanho de 32 bits, até 1 KiB,
versionadas por `VERSION` em `blood/room/relay.blood` (independente do protocolo da sala):

| Conexão | Pedido | Resposta |
| --- | --- | --- |
| Controle do anfitrião | `Host { room?, secret }` | `Hosting { room }`, depois `Incoming { ticket }` e `Alive` |
| Dados do anfitrião | `Accept { room, secret, ticket }` | `Paired` e bytes do convidado |
| Dados do convidado | `Join { room }` | `Paired` e bytes do anfitrião, ou `Unknown`, `Away`, `Limited` |

O segredo do anfitrião tem 128 bits aleatórios e trafega protegido pelo TLS
entre cliente e relay. Sem ele, ninguém assume o número nem aceita entradas na
sala. O handshake TLS tem prazo de 5 s para evitar esgotamento de vagas.

Limites padrão: 4096 conexões, 32 por IP, 10 000 salas, 8 salas por IP, 8
entradas pendentes e 10 conexões pareadas por sala, 256 KiB/s por sentido e
30 s de silêncio numa conexão pareada. Os registros mostram apenas contadores
agregados a cada hora, sem números de sala nem endereços.

## Navegadores por WebSocket

A página no [navegador](navegador.md) não abre TCP puro, então o relay pode
escutar também um WebSocket em `/relay`, numa porta separada (`--ws-listen` ou
`RELAY_WS_LISTEN`). Cada mensagem binária do WebSocket carrega um trecho do
mesmo fluxo de bytes da conexão TCP: o navegador envia `Host`, `Accept`, `Alive`
ou `Join`, SPAKE2 e Noise exatamente como o app, com as mesmas validações e
limites por endereço e globais. O outro participante (no app ou no navegador)
não percebe diferença de transporte. Para criar salas pelo navegador em
produção, o relay publicado precisa estar atualizado com essa versão.

O WebSocket não tem TLS próprio: publique-o atrás de um proxy HTTPS (Coolify,
Traefik, Caddy ou Cloudflare). Opções:

| Opção | Variável | Efeito |
| --- | --- | --- |
| `--ws-listen ENDEREÇO:PORTA` | `RELAY_WS_LISTEN` | Ativa o WebSocket |
| `--ws-origin ORIGEM` (repetível) | `RELAY_WS_ORIGINS` (vírgulas) | Só aceita páginas dessas origens; sem a opção, qualquer origem |
| `--ws-client-ip-header NOME` | `RELAY_WS_CLIENT_IP_HEADER` | Lê o IP do cliente nesse cabeçalho |

Os limites por IP usam o endereço da conexão. Atrás de um proxy, todas as
conexões vêm do proxy; com `RELAY_WS_CLIENT_IP_HEADER`, o relay usa o último
endereço do cabeçalho indicado, mas **só quando a conexão vem de um endereço
local ou privado** (o proxy na mesma rede). Escolha um cabeçalho que o proxy
mais próximo sempre sobrescreve: `x-real-ip` no Traefik ou `cf-connecting-ip`
atrás da Cloudflare. Pedidos sem o cabeçalho configurado são recusados.

O upgrade e o primeiro quadro têm 5 s de prazo, no máximo 256 upgrades ficam
pendentes ao mesmo tempo e cada mensagem tem até 24 KiB. Os registros continuam
só com contadores agregados.

## Executar localmente

Sem certificados (TCP puro, padrão para `127.0.0.1` e `localhost`), depois de
`bash scripts/check.sh`:

```sh
.cache/out/relay --listen 127.0.0.1:7843
.cache/out/app --internet --relay 127.0.0.1:7843
.cache/out/app --code 4821-gato-lua --relay 127.0.0.1:7843
```

O executável também aceita `--tls-cert` e `--tls-key`, só para testes: o TLS do Blood
não é indicado para um servidor público e só fala TLS 1.3.

Para forçar TLS ou TCP explicitamente no cliente, use `tls://host:7843` ou
`tcp://host:7843`.

Abrir janelas segue as regras do [guia de desenvolvimento](desenvolvimento.md).

## Publicar com Docker e Coolify

```sh
docker build -f relay/Dockerfile -t sync2gether-relay .
bash tests/relay.sh sync2gether-relay
```

A imagem tem o relay e um HAProxy, e roda sem privilégios (`65534:65534`). Monte os
arquivos PEM do certificado e da chave, legíveis por esse usuário, e informe os dois:

```sh
docker run --rm -p 7843:7843 \
  -v /etc/certs:/certs:ro \
  -e RELAY_TLS_CERT=/certs/fullchain.pem \
  -e RELAY_TLS_KEY=/certs/privkey.pem \
  sync2gether-relay
```

O HAProxy termina o TLS (1.2 e 1.3) na porta `7843` e repassa o fluxo ao relay, que só
escuta dentro do container (`RELAY_INNER_LISTEN`, padrão `127.0.0.1:7844`). O
certificado é lido ao iniciar: reinicie o container depois de renová-lo.

Sem as duas variáveis, a imagem roda só o relay, em TCP puro, para uso local ou atrás
de outro proxy TLS (Traefik ou Caddy). Nesse caso, ligue o PROXY protocol v1 no proxy
e defina `RELAY_PROXY_PROTOCOL=1` (ou `--proxy-protocol`). Sem isso, todos os clientes
parecem vir do endereço do proxy e dividem os mesmos limites. Com a opção, o relay só
aceita conexões de endereços locais ou privados que se apresentem assim.

Para receber navegadores, defina também `RELAY_WS_LISTEN=0.0.0.0:8080` e
publique essa porta atrás do proxy HTTPS (ou pelo container `web/Dockerfile`,
que repassa `/relay`), como descrito em [Convidado no navegador](navegador.md#publicação).

No Coolify, a aplicação usa este repositório com o build pack Dockerfile:

- base directory `/` e Dockerfile `/relay/Dockerfile`;
- sem proxy HTTP e sem health check HTTP (o protocolo não é HTTP);
- porta `7843:7843`, com o certificado montado e `RELAY_TLS_CERT` e `RELAY_TLS_KEY`.

O registro DNS do relay precisa apontar direto para o servidor. Com Cloudflare,
use o modo **somente DNS** (nuvem cinza): o proxy da Cloudflare só repassa HTTP.
Libere `7843/tcp` em firewalls do servidor ou do provedor.

Um reinício do relay derruba as conexões por alguns segundos; as salas se
recompõem sozinhas, como descrito em [Reconexão](#reconexão).
