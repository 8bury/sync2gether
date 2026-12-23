# Migração para Blood

Workspace Blood 0.0.19 do sync2gether. O código Rust continua na raiz como
referência até a versão Blood ter o mesmo comportamento.

- `room/`: porte de `core/` sem criptografia nem remux: mensagens, relógio, sessão,
  anfitrião, convidado, driver do player, legendas, blocos e tema.
- `link/`: conexão cifrada do convidado e do anfitrião pelo relay, sem I/O.
- `remux/`: MKV para fMP4 e índice de quadros-chave de MKV e MP4, com leitura do
  arquivo pelo serviço `Film`. Substitui `matroska-demuxer` e `shiguredo_mp4`.
- `compare/`: programa que responde às mesmas entradas que o Rust.
- `secure/`: SPAKE2 e Noise sobre libsodium, compatíveis com `core/src/secure.rs`.
  BLAKE2s vem da biblioteca padrão do Blood. Código sem auditoria.
- `rtc/`: canal de dados WebRTC sobre libdatachannel.
- `relay/`: servidor intermediário (TCP, TLS 1.3 e WebSocket). `server.blood` tem as
  regras sem I/O e `serve.blood` o laço de eventos. As opções são as do relay em Rust.
- `trial/`: o mesmo relay com o limite de salas por endereço ajustável, só para testes.
- `video/`: libmpv desenhado numa janela `ui` (renderização por software).
- `web/`: exportações para WebAssembly.
- `interop/`: testes contra o Rust atual, o Firefox e o libsodium.js.
- `vendor/`: `ui` e `abi` do Blood v0.0.19 (MIT), sem testes e exemplos. A cópia
  local contorna https://github.com/anomalyco/blood/issues/229.

`ui` precisa do wgpu-native v29. Fora de `/usr/local`, use um wrapper em
`BLOOD_CC` que passe `-I`, `-L` e `-rpath` ao clang antes dos outros argumentos.

## Comparação com o Rust

`interop/compare.sh [SEMENTE]` compila as duas versões e exige respostas iguais
para mensagens, códigos, legendas, canal de dados e todos os bytes do remux, com
clipes sintéticos do ffmpeg. Também abre arquivos danificados, que nunca podem
derrubar a versão Blood. Diferenças conhecidas e intencionais:

- números decimais do JSON são lidos sem perder o último bit;
- `avcC` de perfil High sem a extensão de croma é aceito;
- cabeçalhos MKV com índices, tags ou capítulos defeituosos ainda são abertos;
- uma linha ASS com `{` sem `}` termina, enquanto a versão Rust não termina.

## Salas contra o app atual

`net/` tem as conexões do app: salas pelo relay, salas na rede local com aprovação,
entrada direta por chave e busca de salas. `interop/rooms.sh` troca as funções de
rede do app Rust por processos `talker` em Blood e roda os testes `network`,
`relay`, `web` e `web_host`. `SIDES=both` usa Blood nos dois lados; `host` e
`guest` colocam Blood de um lado e Rust do outro.

## Relay contra o app atual

`interop/relay.sh` compila o relay em Blood, exporta o último commit para `.cache/` e roda
os testes `relay`, `web` e `web_host` do app Rust com todas as conexões passando
pelo processo em Blood. Diferenças em relação ao relay em Rust:

- aceita apenas TLS 1.3, e não 1.2;
- o TLS vem do pacote `tls` do Blood, sem auditoria, que se declara impróprio para
  produção. Não publique este relay sem outro terminador TLS na frente;
- o binário depende da glibc, então a imagem Docker precisa de uma base diferente.
