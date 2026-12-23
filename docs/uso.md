# Guia de uso

Salas pela internet com código, escolha dos arquivos, controles e salas na rede local ou VPN.

[Voltar ao README](../README.md)

## Usar o aplicativo

O fluxo passa por três momentos: **sala**, **filme** e **assistir**. Na tela
inicial ficam **Criar sala**, **Entrar com código** e **Abrir um filme sozinho**.
As salas na rede local ficam nas opções avançadas, descritas em
[Rede local ou VPN](#rede-local-ou-vpn).

1. O anfitrião clica em **Criar sala**. O app abre a sala no relay e mostra o
   código, como `4821-gato-lua`, em destaque, abaixo de **Envie este código**,
   com o botão **Copiar código**, que passa a dizer **Copiado**. Enquanto o
   código não chega, a tela mostra **Gerando o código…**; sem contato com o
   servidor, avisa e tenta de novo. O filme é escolhido na etapa seguinte, quando a outra
   pessoa entrar.
2. O anfitrião envia o código por qualquer mensageiro. O convidado abre
   **Entrar com código**, digita o código ou cola o link da sala e clica em **Entrar** (ou Enter). Maiúsculas,
   acentos e espaços no lugar dos hífens são aceitos. O botão só fica disponível
   com o número e duas palavras da lista. Enquanto a sala responde, o botão
   mostra **Entrando** e **Cancelar**, no cabeçalho, desiste da tentativa.
   **Voltar** retorna à tela inicial.
3. Quem acerta o código entra direto na etapa **Filme**, sem aprovação. Um
   código errado mostra **Código incorreto** na linha abaixo do campo, mantém o
   texto para correção e avisa o anfitrião; na terceira tentativa errada a sala
   fecha por segurança. Há uma vaga de convidado por vez.
4. Cada pessoa escolhe sua cópia do filme e aguarda a verificação. O botão
   **Começar a assistir** só fica disponível quando a sessão estiver pronta;
   qualquer participante pode iniciar, e os dois entram no player juntos. O app
   não dá play automaticamente.

Quem não tem o arquivo clica em **Assistir por streaming P2P**: o pedido parte
sempre de quem vai receber. O anfitrião vê **Ana pediu para assistir por
streaming** e depois **Enviando o filme para Ana**, com **Parar** ao lado; não
é preciso aceitar. Se preferir, o anfitrião clica em **Convidar para assistir
por streaming**: a outra pessoa vê o convite e o envio só começa quando ela
aceitar. **Cancelar convite** desfaz. Quando a sala foi criada no navegador, o
streaming só funciona para quem também abre o link no navegador, e o app avisa.

Depois da entrada, o código da sala fica discreto no cabeçalho; um clique copia.

Os dois PCs só precisam de TCP de saída para `relay.pedrosales.dev:7843`.
As mensagens são cifradas de ponta a ponta; o relay não vê o código completo,
os nomes dos arquivos nem os comandos. Se a conexão cair, o convidado volta
sozinho, sem digitar o código de novo. Detalhes em [Salas pela internet e relay](relay.md).

A etapa **Filme** mostra os dois arquivos lado a lado, **Você** à esquerda e a
outra pessoa à direita; em janelas estreitas as cópias ficam empilhadas. Cada
cópia é uma linha compacta com o estado acima e, dentro dela, o nome do arquivo
com extensão; o app não exibe prévia do vídeo. Durante a verificação, a linha
mostra a porcentagem ao lado do nome.
**Escolher arquivo** fica em destaque quando falta sua cópia; depois,
**Trocar arquivo** permanece junto ao nome. A escolha da outra pessoa não pode
ser alterada neste PC. Entre as cópias, dois círculos resumem a comparação:
separados enquanto esperam ou conferem, sobrepostos quando são iguais e com o
contorno de alerta quando são diferentes.

O título acompanha o estado: **Escolham o mesmo filme**, **Conferindo as
cópias**, **As cópias são diferentes**, **Quase pronto** e **Vocês têm o mesmo
filme** (**Tudo pronto** ao assistir sozinho). O
estado é dito uma vez, numa frase acima do botão principal. Enquanto não dá
para começar, o botão fica desativado e diz o que falta, como **Escolha seu
arquivo para começar** ou **Esperando o arquivo de Ana**. Com conteúdos
diferentes, as duas cópias mostram **Conteúdo diferente** e o botão vira
**Trocar meu arquivo**. Quando a sessão está pronta, o botão passa a ser
**Começar a assistir**.

Os dois participantes veem as duas escolhas. Ao passar o mouse sobre um nome,
a dica mostra o nome completo e **Clique para copiar**. O clique copia o nome:
por um instante, o nome dá lugar a **✓ Nome copiado** (ou **✓ Copiado**, se
faltar espaço); a dica passa a dizer **Copiado**. Os nomes têm rótulos acessíveis que
distinguem seu arquivo do arquivo da outra pessoa.
Apenas o nome é compartilhado
dentro da sala, após a conexão autorizada, sem o caminho das pastas e sem
incluí-lo nos anúncios de descoberta. Caracteres de controle são substituídos
e o nome compartilhado é limitado a 1024 bytes.

Os nomes ajudam a comparar escolhas; a identidade continua sendo o hash BLAKE3
do conteúdo completo e o tamanho. Nomes diferentes podem resultar em arquivos
iguais; nomes iguais não liberam o play quando o conteúdo é diferente.
A verificação mostra porcentagem nos dois PCs. **Cancelar verificação** interrompe
a leitura entre blocos, restaura o arquivo anterior e mantém a sala aberta,
com reprodução pausada. A janela nativa de seleção tem seu próprio cancelamento.

Em janelas altas, o botão principal fica junto às cópias. O conteúdo pode ser
rolado e, abaixo de 600 pixels de altura, a frase de estado e o botão ficam no
rodapé, inclusive em 480 × 480. Uma solicitação de entrada recebe destaque
antes dos arquivos. Os detalhes da conexão ficam no painel da sala, dentro do
player.

A ação no canto superior esquerdo volta ao início em todas as etapas, inclusive
no player, e **Esc** faz o mesmo fora do player. Nas salas,
voltar é sair: a ação se chama **Encerrar sala** no anfitrião e **Sair da sala**
no convidado. Com a outra pessoa conectada, o app pergunta antes (**Encerrar a
sala?** ou **Sair da sala?**) e oferece **Continuar na sala**; sozinho na sala,
sai na hora. A tela inicial permite continuar um filme que ficou carregado após
sair. Esse filme não segue para outra sala: ao criar ou entrar em uma nova, a
escolha recomeça do zero. Um filme aberto na tela inicial depois disso é
mantido ao criar a sala.
Durante a reprodução, o vídeo ocupa a janela sem rolagem. No canto superior
direito, dois círculos, o nome e o estado mostram a presença: **Ana em
sincronia** com a conexão ativa, ou **reconectando** (no anfitrião,
**desconectado**) quando ela cai. Nesse caso, um aviso no centro do vídeo diz
**Reconectando com Ana…** ou **Esperando Ana voltar…**, e os controles
permanecem visíveis. Na pausa, o vídeo escurece e mostra quem pausou, como **Ana pausou** ou
**Você pausou**, com a posição. Pausas automáticas, como a espera pelo
carregamento ou a queda da conexão, mostram apenas **Pausado**. A linha do tempo marca a posição da outra pessoa enquanto essa
informação estiver atualizada. A ação no canto superior esquerdo sai da sala,
com a mesma confirmação. Um clique na presença abre um painel com
participante, troca do filme, saída e detalhes da conexão; em janelas
estreitas, abre uma janela sobre o vídeo. **Trocar filme** pausa a sessão e
retorna à preparação. Sair da sala retorna ao início e deixa o arquivo
carregado e pausado. Estatísticas não ficam permanentemente no player.

## Assistir vários episódios

Para maratonar uma série sem escolher um arquivo a cada episódio, o anfitrião
pode montar uma fila na tela de preparação. Antes de abrir qualquer vídeo,
**Escolher vários episódios** e **Escolher pasta** aparecem junto a **Escolher
arquivo**; depois que um arquivo já está aberto, a seção **Episódios** oferece
**Adicionar episódios**, **Escolher pasta** e **Limpar lista**. Pela linha de
comando, repita `--file` para cada episódio.

Os arquivos adicionados de uma vez ou lidos de uma pasta são ordenados em ordem
natural pelo nome (por exemplo, `S01E02` antes de `S01E10` e `ep 9` antes de
`ep 10`), até o limite de 200 episódios. Apenas o anfitrião adiciona, reordena
ou remove itens da fila; o episódio atual não pode ser removido, e **Limpar
lista** desfaz a fila mantendo o vídeo aberto como arquivo único. Os dois
participantes podem pular para qualquer episódio clicando na lista (na
preparação ou no painel da sala), pelos botões de episódio anterior e próximo no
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

O convidado recebe a lista do anfitrião e pode assistir de duas formas:

- **Com os próprios arquivos:** clica em **Usar meus arquivos** ou **Escolher
  pasta**. O app confere apenas os
  arquivos com tamanho compatível, priorizando o episódio atual e os próximos, e
  mostra o estado de cada linha (**Pronto**, **Conferindo…**, **Encontrado**,
  **Falta seu arquivo** ou **Conteúdo diferente**). Se faltar o arquivo do
  episódio atual, um cartão em destaque oferece **Escolher meu arquivo** ao lado
  da opção de streaming.
- **Por streaming P2P:** quando o convidado já está assistindo por streaming, a
  troca de episódio reinicia o envio automaticamente para o próximo vídeo, sem
  precisar pedir o streaming de novo.

Se a outra pessoa estiver em uma versão antiga do sync2gether sem suporte a
fila, o anfitrião vê um aviso na seção **Episódios** e a outra pessoa escolhe
cada episódio à mão na tela de preparação.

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
   etapa **Sala**. A solicitação expira após 60 segundos e pode ser cancelada pelo
   convidado. A tela de conexão distingue **Conectando à sala…** de
   **Aguardando aprovação**; só confirma **Anfitrião encontrado** depois que
   o anfitrião recebe a solicitação. **Cancelar solicitação** sai desse fluxo.
   Após a aprovação, o convidado passa à preparação dos arquivos.
   Há uma vaga de convidado, inclusive durante a aprovação.
5. A preparação segue como nas salas pela internet.


**Conectar por endereço** permite informar `IP:porta` quando a sala não aparece.
O campo valida o IP antes de enviar e aceita Enter para solicitar entrada.
Enquanto ninguém entra numa sala local, a etapa **Sala** do anfitrião mostra os
endereços em destaque, cada um com **Copiar endereço**, que confirma a cópia.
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
reprodução, somem após três segundos sem atividade. Permanecem visíveis na
pausa, durante operações pendentes, com um menu aberto, ao arrastar a barra
ou ao manter o mouse sobre os controles. A navegação por Tab também mantém
os controles visíveis. Volume, áudio e legendas afetam somente este PC;
play, pause e mudanças de posição continuam passando pelo coordenador da sala.
O menu de faixas mostra os títulos e idiomas fornecidos pelo arquivo.

O tema padrão é minimalista: grafite neutro, texto quase branco, ações
principais claras e um único tom de alerta, sem gradientes decorativos. O tema
claro inverte os mesmos neutros. A tipografia é Geist, com Geist Mono em códigos,
nomes de arquivo e tempos, incorporada ao executável. Os dois temas
ficam no menu **Configurações**, aberto pelo ícone de engrenagem no cabeçalho,
inclusive durante a conexão; o menu também reúne o idioma, as opções avançadas de rede e os atalhos.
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

Com a barra de volume focada pelo teclado, ← e → ajustam o volume em 5%.

A demo usa os mesmos controles visuais, mas as ações de reprodução ficam
desativadas e nenhum player é iniciado. Tela cheia e ocultação dos controles
podem ser exploradas na demo.

Também é possível abrir um arquivo ou conectar por argumentos:

```sh
sync2gether --file /caminho/filme.mkv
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
Na rede local, os dois apps precisam usar o protocolo 5. O streaming P2P entre
apps exige uma versão posterior à 0.8.4 nos dois lados; com uma versão mais
antiga do outro lado, dá para assistir com a própria cópia de cada um.

A biblioteca `libmpv.so.2` é carregada em execução. Se ela faltar, o app exibe
um erro de instalação. A demo não precisa dela.
