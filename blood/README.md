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
