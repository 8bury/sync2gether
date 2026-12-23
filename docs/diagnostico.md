# Diagnóstico de travamentos

Captura de checkpoints e pilhas das threads. Execute os comandos na raiz do projeto.

[Voltar ao README](../README.md)

```sh
sync2gether --diagnostics
```

O terminal informa o arquivo `sync2gether-diagnostics-PID.log`, gravado em `.cache/` na
pasta atual ou, se não for possível, na pasta de cache do app. Uma thread própria grava
uma amostra por segundo, por até uma hora, mesmo quando a janela para de avançar. O log
mostra há quanto tempo cada parte do app deu sinal. Não inclui nomes ou caminhos de
filmes, IPs, códigos da sala ou argumentos de execução. Sem `--diagnostics`, essa thread
não é iniciada.

Um checkpoint antigo sozinho não prova travamento: uma janela oculta pode parar de
desenhar normalmente. Para ver onde o app está parado, instale GDB e, com o travamento em
andamento, capture as pilhas:

```sh
sudo gdb -p "$(pidof sync2gether)" -batch -ex 'set print frame-arguments none' \
  -ex 'thread apply all bt 25' > backtrace.log
```

O arquivo não inclui os valores dos argumentos das funções.
