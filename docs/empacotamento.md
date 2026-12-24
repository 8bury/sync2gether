# Empacotamento e Release

Pacotes para Arch Linux e Ubuntu 24.04 (x86-64) e imagens do servidor. Execute os
comandos na raiz do projeto.

[Voltar ao README](../README.md)

## Gerar os pacotes pelo GitHub Actions

O workflow **Pacotes e Release**, acionado manualmente, verifica, compila, empacota,
instala e abre o app em containers Arch (`*.pkg.tar.zst`) e Ubuntu 24.04 (`*.deb`).
Não há pacotes para Windows ou macOS desde a mudança para Blood; os últimos são os da
0.9.0.

Para lançar uma versão, atualize `VERSION` em `blood/app/options.blood` e `pkgver` em
`packaging/arch/PKGBUILD`, envie o commit e abra **Actions → Pacotes e Release → Run
workflow**. A opção **rascunho** (padrão) cria a release `vX.Y.Z` como rascunho, com os
pacotes, `SHA256SUMS`, instruções de instalação e as mudanças desde a release anterior.
Revise o texto e publique pela página de releases. **publicada** publica direto, e
**nenhuma** só deixa os pacotes como artifacts da execução. O workflow para antes de
compilar se a versão já tiver release ou tag.

## Builds locais

Com Docker, use um checkout separado para cada distribuição:

```sh
mkdir -p target/package-work/ubuntu target/package-work/arch
git archive HEAD | tar -x -C target/package-work/ubuntu
git archive HEAD | tar -x -C target/package-work/arch
docker run --rm --init -v "$PWD/target/package-work/ubuntu:/work" -w /work \
  ubuntu:24.04 bash scripts/release-container.sh deb
docker run --rm --init -v "$PWD/target/package-work/arch:/work" -w /work \
  archlinux:base-devel bash scripts/release-container.sh arch
```

Os resultados ficam em `target/package-work/{ubuntu,arch}/target/dist/`. Use
`-e SKIP_CHECKS=1` para só gerar e testar o pacote. O Docker grava arquivos como root;
para editar ou remover os diretórios depois, ajuste a propriedade com
`sudo chown -R "$(id -u):$(id -g)" target/package-work`.

Os pacotes levam `libwgpu_native.so` e a libdatachannel compilada por
`scripts/blood-tools.sh` em `/usr/lib/sync2gether/`. O executável é gerado para x86-64 comum; compilar sem `BLOOD_CPU` exige
AVX2.

## Imagens do servidor

```sh
docker build -f relay/Dockerfile -t sync2gether-relay .
docker build -f web/Dockerfile -t sync2gether-web .
```

Veja [Salas pela internet e relay](relay.md#publicar-com-docker-e-coolify) e
[Navegador](navegador.md#publicação).
