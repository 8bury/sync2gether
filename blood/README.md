# Migração para Blood

Workspace Blood 0.0.19 do sync2gether. O código Rust continua na raiz como
referência até a versão Blood ter o mesmo comportamento.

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
