# Guia de uso

Salas pela internet, convite, escolha do filme, controles e salas na rede local ou VPN.

[Voltar ao README](../README.md)

## Usar o aplicativo

Uma pessoa escolhe o filme, manda o convite e as outras entram. Cabem 8 pessoas.

1. Clique em **Escolher o filme**. Assim que o arquivo é escolhido, o app cria a sala e
   mostra o filme, quem está nela e o botão **Copiar convite**.
2. Mande o convite por qualquer mensageiro. É um link, como
   `https://sync2gether.pedrosales.dev/#4821-gato-lua`: quem não tem o app assiste por
   ele no navegador.
3. No app, quem recebeu clica em **Recebi um convite**, cola o link ou digita só o código
   (`4821-gato-lua`) e clica em **Entrar**. Maiúsculas, acentos e espaços no lugar dos
   hífens são aceitos.
4. Quem entra não precisa ter o arquivo: o filme começa a chegar sozinho, direto do PC de
   quem abriu a sala. Quem já tem o mesmo arquivo pode clicar em **Já tenho este arquivo**
   e usar o seu, o que poupa a conexão dos dois.
5. **Começar** vale para todos, e qualquer pessoa pode clicar. Dali em diante, qualquer
   uma pode pausar, continuar e saltar. O app não começa sozinho.

Um código errado mostra **Código incorreto**, mantém o texto para correção e avisa quem
abriu a sala; na terceira tentativa errada a sala fecha por segurança.

### Enquanto as pessoas chegam

Cada pessoa é um círculo com a inicial do nome. O nome vem do computador e pode ser
trocado em **Configurações → Seu nome**. Quem chega depois do começo entra direto no
ponto em que os outros estão, sem interrompê-los.

Abaixo do filme, quem abriu a sala tem **Trocar filme** e **Adicionar episódios**.
**Trocar filme** continua ali mesmo com uma fila de episódios montada, e a fila dá
lugar ao filme escolhido.
Enquanto o arquivo é conferido, aparece a porcentagem com **Cancelar**, que restaura o
arquivo anterior. Se a conexão de quem recebe for mais lenta que o filme, a tela sugere
quantos minutos esperar para evitar pausas.

O arquivo de quem clica em **Já tenho este arquivo** é comparado pelo conteúdo inteiro
(BLAKE3 e tamanho), não pelo nome. Se for diferente, o app avisa e o filme continua
chegando pela sala. O nome do arquivo é compartilhado dentro da sala, sem as pastas, com
caracteres de controle substituídos e no máximo 1024 bytes.

O filme vai de um computador para o outro, sem passar pelo servidor. Por isso **quem está
na sala consegue ver o IP dos outros**; o app lembra disso antes de entrar e antes de
convidar. As mensagens são cifradas de ponta a ponta, e o relay não vê o código completo,
os nomes dos arquivos nem os comandos. Os PCs só precisam de TCP de saída para
`relay.pedrosales.dev:7843`. Se duas redes não permitirem a conexão direta, em menos de 20
segundos a tela explica o motivo e oferece **Tentar de novo**; ter o próprio arquivo sempre
funciona. Quem abriu a sala vê o aviso **Ana está sem o filme** e pode começar mesmo assim.
Detalhes em [Salas pela internet e relay](relay.md).

Quando alguém usa uma versão antiga, o filme não vai pela sala e cada um precisa do próprio
arquivo. A tela diz quem precisa atualizar o app ou recarregar a página.

### Durante o filme

O vídeo ocupa a janela. No canto superior direito ficam os círculos de quem está
assistindo; um clique abre o painel com as pessoas, o convite, o filme, os episódios, as
legendas e os detalhes da conexão. Avisos curtos dizem quem chegou, saiu, ficou para trás
ou perdeu a conexão.

Na pausa, o vídeo escurece e mostra quem pausou, como **Ana pausou**, com a posição. Se a
internet de alguém falhar, a sala espera com **Esperando Ana…**: com duas pessoas, o tempo
que for preciso; com três ou mais, até 4 segundos, e quem ficou para trás alcança os
outros sozinho. Se a conexão cair, a pessoa volta sozinha, sem novo convite.

No fim, a tela **Fim** mostra com quem você assistiu. Quem abriu a sala pode **Escolher
outro** sem mandar um convite novo. Saltar para o fim leva ao último segundo.

### Sair e continuar outro dia

A ação no canto superior esquerdo se chama **Encerrar sala** para quem abriu e **Sair da
sala** para os outros; fora do player, **Esc** faz o mesmo. Com mais alguém na sala, o app
pergunta antes. Quem sai pode voltar pelo mesmo convite enquanto a sala existir.

A sala acaba quando quem abriu a encerra, e o convite deixa de valer. O que fica é a lista
**Últimas sessões**, no computador de quem abriu:

- as últimas cinco, com o filme, onde parou, o dia e os nomes de quem estava. Cada grupo
  tem a sua entrada, mesmo com o mesmo filme;
- **Continuar** abre uma sala nova no minuto em que parou, com um convite novo. **Começar
  do início** fica logo abaixo. Se o arquivo mudou de lugar, o app pede para escolhê-lo de
  novo e mantém o minuto;
- numa série, a entrada passa para o episódio seguinte quando o anterior termina. Um filme
  visto até o fim sai da lista, e um fechado antes do primeiro minuto não entra;
- o **X** tira a entrada da lista.

A lista fica só nesse computador, em `~/.config/sync2gether/sessions.json`, com o caminho
dos arquivos. Nada dela é enviado.

## Assistir vários episódios

Para maratonar uma série sem escolher um arquivo a cada episódio, o anfitrião
pode montar uma fila. Em **Escolher o filme**, selecione vários arquivos de uma vez; com
um arquivo já aberto, use **Adicionar episódios**. A seção **Episódios** da sala também
oferece **Escolher pasta** e **Limpar lista**. Pela linha de comando, repita `--file` para
cada episódio.

Os arquivos adicionados de uma vez ou lidos de uma pasta são ordenados em ordem
natural pelo nome (por exemplo, `S01E02` antes de `S01E10` e `ep 9` antes de
`ep 10`), até o limite de 200 episódios. Apenas o anfitrião adiciona, reordena
ou remove itens da fila; o episódio atual não pode ser removido, e **Limpar
lista** desfaz a fila mantendo o vídeo aberto como arquivo único. Todos
podem pular para qualquer episódio clicando na lista (antes de começar ou no
painel da sala), pelos botões de episódio anterior e próximo no
player ou pelos atalhos **Shift+P** e **Shift+N**.

Quando um episódio termina, aparece no canto inferior direito do player um
cartão com contagem regressiva (**Próximo episódio em 10 s**), o título do
próximo episódio e os botões **Assistir agora** e **Cancelar**. Qualquer
participante pode iniciar na hora ou cancelar a contagem; se ninguém cancelar, o
próximo episódio carrega e começa sozinho. Durante a troca, o centro do vídeo
mostra **Carregando o próximo episódio…** ou **Esperando Ana abrir o episódio…**
assim que um lado termina de carregar antes do outro.

As faixas de áudio e legenda escolhidas continuam no episódio seguinte quando
ele tem uma equivalente. Se o anfitrião compartilhou uma legenda e cada episódio
tem um arquivo `.srt` ou `.vtt` com o mesmo nome na pasta, a legenda
compartilhada também troca sozinha.

Quem entra recebe a lista e pode assistir de duas formas:

- **Recebendo da sala:** é o normal. A cada troca de episódio, o próximo vídeo começa a
  chegar sozinho.
- **Com os próprios arquivos:** clica em **Usar meus arquivos** ou **Escolher
  pasta**. O app confere apenas os
  arquivos com tamanho compatível, priorizando o episódio atual e os próximos, e
  mostra o estado de cada linha (**Pronto**, **Conferindo…**, **Encontrado**,
  **Falta seu arquivo** ou **Conteúdo diferente**). Se faltar o arquivo do
  episódio atual e o filme não puder chegar pela sala, o botão principal vira
  **Escolher meu arquivo**.

Se a outra pessoa estiver em uma versão antiga do sync2gether sem suporte a
fila, o anfitrião vê um aviso na seção **Episódios** e a outra pessoa escolhe
cada episódio à mão.

## Rede local ou VPN

Em **Configurações** (ícone de engrenagem no cabeçalho), **Opções avançadas de
rede** mostra na tela inicial **Criar sala na rede local** e **Procurar na rede
local**, além da porta dessas salas e do servidor das salas pela internet. A
escolha vale até fechar o app; os argumentos `--host` e `--join` a ativam.

1. Conecte os PCs à mesma rede local ou VPN. O firewall precisa permitir a
   porta TCP da sala e UDP 7841 para descoberta.
2. O anfitrião clica em **Criar sala na rede local**. O app abre a porta TCP nas
   interfaces IPv4 do PC. A porta padrão é 7842 e pode ser alterada nas opções
   avançadas antes de criar.
3. O convidado escolhe **Procurar na rede local**. A lista acompanha anúncios UDP
   por multicast `239.255.78.42:7841` e broadcast de cada interface IPv4, inclusive
   interfaces de VPN. O anfitrião anuncia a cada 500 ms; a lista é atualizada
   aproximadamente a cada dois segundos. Portas TCP personalizadas também são
   anunciadas. Cada candidato é confirmado por TCP antes de aparecer. Salas
   ocupadas são removidas e anúncios expiram após cinco segundos. Até 128
   endereços são verificados, com 16 consultas simultâneas e prazo de 800 ms.
4. O convidado clica em **Solicitar entrada**. O anfitrião aceita ou recusa na
   tela da sala. A solicitação expira após 60 segundos e pode ser cancelada pelo
   convidado. A tela de conexão distingue **Conectando à sala…** de
   **Aguardando aprovação**; só confirma **Anfitrião encontrado** depois que
   o anfitrião recebe a solicitação. **Cancelar solicitação** sai desse fluxo.
   Há uma vaga de convidado, inclusive durante a aprovação.
5. Depois da aprovação, tudo segue como nas salas pela internet.

**Conectar por endereço** permite informar `IP:porta` quando a sala não aparece.
O campo valida o IP antes de enviar e aceita Enter para solicitar entrada.
Numa sala local, a tela do anfitrião mostra os endereços, cada um com **Copiar
endereço**, que confirma a cópia.
IP sem porta usa 7842; IPv6 com porta usa `[IP]:porta`. A conexão manual aceita
IPs numéricos de destino IPv4 e IPv6, sem resolver nomes. Os detalhes da sala
mostram endereços IPv4 locais que podem ser copiados, além da porta.

A descoberta precisa de multicast ou broadcast entre os computadores. Uma VPN
como Radmin pode oferecer essa rede virtual, mas a descoberta depende das suas
configurações e do firewall. VPNs que só roteiam conexões unicast, como o uso
habitual do Tailscale, podem exigir entrada manual. O app não instala nem
configura VPNs. A descoberta automática pela internet fora dessa rede não é
suportada; a conexão manual exige que o endereço e a porta sejam alcançáveis.

O anfitrião identifica a solicitação pelo IP de origem, sem confiar no nome
fornecido pelo cliente. Os anúncios incluem apenas identificação do aplicativo e da sala,
versão, nome do computador, porta e disponibilidade. Não incluem filmes, hashes
nem tokens. A aprovação emite um token aleatório mantido em memória, associado
ao IP do convidado, para reconexão sem nova aprovação. Uma nova aprovação
substitui o token anterior. O token não aparece na interface nem é persistido.
Na rede local, o TCP do aplicativo não tem criptografia própria; ela depende da
VPN utilizada. As salas pela internet são sempre cifradas.
Falhas de descoberta mantêm a conexão manual disponível. A demo continua offline.

## Controles

Os controles ficam sobre o vídeo e aparecem ao mover o mouse. Durante a
reprodução, somem após três segundos sem atividade, ou oito com o mouse parado
sobre eles. Permanecem visíveis na pausa, durante operações pendentes, com um
menu aberto e ao arrastar a barra ou o volume. Quando os controles somem,
**Tab** os traz de volta e o Tab seguinte passa de um controle para o outro. Volume, áudio
e legendas afetam somente este PC;
play, pause e mudanças de posição continuam passando pelo coordenador da sala.
O menu de faixas mostra os títulos e idiomas fornecidos pelo arquivo.

O tema padrão é minimalista: grafite neutro, texto quase branco, ações
principais claras e um único tom de alerta, sem gradientes decorativos. O tema
claro inverte os mesmos neutros. A tipografia é Geist, com Geist Mono em códigos,
nomes de arquivo e tempos, incorporada ao executável. Os dois temas
ficam no menu **Configurações**, aberto pelo ícone de engrenagem no cabeçalho,
inclusive durante a conexão; o menu também reúne o idioma, as opções avançadas de
rede e, durante o filme, a lista de atalhos de reprodução.
O idioma (português do Brasil ou inglês) muda a interface na hora e fica salvo em
`~/.config/sync2gether/preferences.json`. Sem preferência salva, o app usa o idioma
do sistema, com inglês para idiomas sem tradução. `--lang en` ou `--lang pt-BR`
(ou `SYNC2GETHER_LANG`) escolhe o idioma só para aquela execução. As palavras
do código da sala vêm de uma lista única, em português, para que um código
criado em qualquer idioma funcione no outro.
O cabeçalho permanece visível ao rolar o conteúdo. Os controles
do player usam ícones com dicas e nomes acessíveis para play/pause, saltos de
10 segundos, volume, áudio/legendas e tela cheia. Em janelas com 860 pixels ou
mais, o volume fica numa barra ao lado do ícone, que silencia com um clique; em
janelas menores, o ícone abre o menu de volume. O ícone de legendas abre o menu
de faixas; quando você é o anfitrião, esse menu e o painel da sala também
permitem compartilhar um arquivo de legenda `.srt` ou `.vtt` (até 1 MiB) pelo
canal cifrado da sala, carregando-o no seu player e enviando-o a convidados no
navegador ou em versões atuais do app. Versões antigas do app não recebem a
legenda: atualize o app ou abra o arquivo localmente. O convidado do app também
pode usar **Abrir legenda neste PC**; esse arquivo fica somente no computador
de quem abriu. O título omite a extensão de vídeo. Avisos sobre
reconexão, preparação e falhas aparecem sobre o vídeo quando necessários;
o estado normal da sessão fica nos detalhes da sala.

Um clique na imagem reproduz ou pausa a sala depois do intervalo de clique
duplo (cerca de 0,3 s); um clique duplo alterna a tela cheia sem pausar. O
clique que apenas traz a janela para a frente não muda a reprodução. Os atalhos funcionam com o mouse
sobre o vídeo, com o vídeo focado ou em tela cheia, sem interceptar a digitação
nos campos da sala:

| Atalho | Ação |
| --- | --- |
| Espaço | Reproduzir, pausar ou cancelar uma operação pendente |
| ← / → | Voltar ou avançar 10 segundos |
| Shift+P | Episódio anterior na fila |
| Shift+N | Próximo episódio na fila |
| F | Alternar tela cheia |
| Esc | Sair da tela cheia, depois de fechar menus abertos |
| M | Silenciar ou restaurar o volume local |
| 1 a 6 | Reagir: rir, chorar, susto, amor, dúvida e sono |
| C | Falar com a sala |

Durante o filme, cada pessoa pode reagir com uma das seis caras pelas teclas de 1 a 6
ou clicando no próprio círculo, no canto superior direito. O círculo de quem reagiu
cresce e vira um rosto por 4 segundos, com o nome embaixo, em todas as telas da sala.
Com os controles escondidos, só aparece quem reagiu, longe da legenda, e as teclas não
trazem os controles de volta. Quando todos os presentes têm a mesma cara ao mesmo tempo,
os rostos se juntam com o texto **Todo mundo**. Clicar nos outros círculos continua
abrindo o painel da sala. Reações não pausam o filme nem ficam guardadas. Quem está numa
versão anterior do app continua na sala, mas não vê nem envia reações.

Para falar com a sala por escrito, aperte **C** ou clique no próprio círculo, escreva e
aperte **Enter**. Cada fala tem uma linha de até 140 letras e aparece para todos no canto
superior direito, com o nome e o tom de quem falou. Se a pessoa também reagiu, a cara
aparece dentro da fala. Com o filme rodando, a fala some sozinha em 4 a 10 segundos,
conforme o tamanho, sem trazer os controles. Com o filme pausado, as falas ficam na tela e
somem pouco depois de o filme voltar. **Esc** fecha o campo e guarda o rascunho. Enquanto
você escreve, os números entram no texto em vez de reagir. As versões até a 0.13.0 não veem
nem enviam falas.

O painel da sala tem duas abas: **Sala** e **Conversa**. A **Conversa** guarda o que foi dito
desde que você entrou, até as 200 últimas falas, com o horário do seu computador em que cada
uma foi mandada, e tem um campo para escrever. Com ela aberta, as falas novas aparecem só ali,
não sobre o filme. O histórico some quando você sai da sala, nunca vai para o disco, e quem
chega depois não vê o que já foi dito.

O balão na barra do filme, ao lado das legendas, desliga as falas na tela só para você. Elas
continuam chegando à **Conversa**, e **C** passa a abrir essa aba. A escolha vale até fechar o
app ou recarregar a página.

Com a barra de volume focada pelo teclado, ← e → ajustam o volume em 5%.

A demo usa os mesmos controles visuais, mas as ações de reprodução ficam
desativadas e nenhum player é iniciado. Tela cheia e ocultação dos controles
podem ser exploradas na demo.

Também é possível abrir um arquivo ou conectar por argumentos:

```sh
sync2gether --file /caminho/filme.mkv                  # abre só neste PC
sync2gether --internet --file /caminho/filme.mkv
sync2gether --internet --file ep1.mkv --file ep2.mkv
sync2gether --code 4821-gato-lua --file /caminho/filme.mkv
sync2gether --host --file /caminho/filme.mkv
sync2gether --host --port 7843
sync2gether --join 192.168.1.10:7842 --file /caminho/filme.mkv
```

`--relay nome:porta`, ou a variável `SYNC2GETHER_RELAY`, troca o servidor das
salas pela internet. Para testes locais, `--host 127.0.0.1:7842` abre uma sala com aprovação nesse
endereço, sem consultar qualquer VPN. `--join` solicita aprovação, sem código.
Na rede local, os dois apps precisam ser da mesma versão. Pela internet, com uma versão
antiga do outro lado, cada um precisa ter o próprio arquivo.

A biblioteca `libmpv.so.2` é carregada em execução. Se ela faltar, o app exibe
um erro de instalação. A demo não precisa dela.
