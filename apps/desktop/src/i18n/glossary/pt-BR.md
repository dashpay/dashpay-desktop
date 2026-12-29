# Glossário pt-BR (também usado por sistemas pt-PT)

Este arquivo prevalece sobre as traduções já presentes em `locales/pt-BR.json`: se houver diferença, corrija (há formas de Portugal como “Guardar”, “palavra-passe”, “Definições”, “ficheiro”, “Ecrã”, “Contactos”, “A ligar”).

## Style

- **Tratamento:** “você”, muitas vezes implícito (“Verifique a conexão.”). Nunca “tu”.
- **Português:** do Brasil; quando duas formas são igualmente boas, a que Portugal também entende. Sempre: salvar, senha, arquivo, tela, usuário, contato, conectar, telefone (não “celular”).
- **Tom:** curto, claro, sóbrio, como um bom app de banco. Sem exclamações, sem “por favor” em cada frase. Erros: “Não foi possível…” + o que fazer (“Tente novamente.”).
- **Botões e menus:** infinitivo (Enviar, Salvar, Voltar). Instruções em frase: imperativo de “você” (Digite, Escolha, Verifique, Aguarde). “Toque” no telefone; no computador, “clique” só se o inglês diz “click”, senão “escolha”.
- **Títulos e rótulos:** maiúscula só no começo e em nomes próprios (“Solicitação de pagamento”). Aviso em andamento: gerúndio (“Enviando…”), nunca “A enviar”.
- **Gênero neutro:** não suponha o gênero de ninguém. “Boas-vindas ao DashPay” (não “Bem-vindo”), “Você se conectou” (não “conectado”), “Deseja excluir?” (não “Tem certeza de que está seguro(a)?”). Sem “o(a)”, “@” ou “x”. “Você bloqueou {name}”, nunca “{name} foi bloqueado”.
- **{placeholders}:** nada pode concordar com o valor nem contrair com ele. Sem artigo antes de nome, valor ou endereço: “para {name}”, “de {name}” (nunca “do/da {name}”). Se precisar de artigo, ponha o substantivo: “na carteira {wallet}”, “o nome {username}”, “o endereço {address}”. Em vez de “{amount} foram enviados”: “Valor enviado: {amount}”.
- **Nomes latinos** (Dash, DASH, DashPay, CoinJoin, InstantSend, Platform, WalletConnect): sem mudança nem plural. Masculinos: o Dash, o DashPay, o CoinJoin, o InstantSend, o WalletConnect. Feminino: a Platform (“na Platform”, “saldo da Platform”, “a Dash Platform”).
- **Aspas:** “ ” (botões, telas, nomes de apps). Não usar « ».
- **Pontuação:** “…” é um só caractere, sem espaço antes. Sem espaço antes de : ; ? !. Depois de dois-pontos, minúscula. “100%” sem espaço.
- **Números:** só algarismos ocidentais; milhar com ponto (“1.000 Dash”, “4.000”, “100.000”), decimal com vírgula em texto corrido (“0,5%”). Não altere números que chegam em {placeholders}. Exemplos que a pessoa digita num campo mantêm o formato do inglês.
- **Plurais:** `one` e `other` (`many`, se pedido, igual a `other`). Em pt-BR, `one` vale para 0 e 1: use sempre {count}, nunca “1” fixo. Concorde tudo: “{count} moeda retida” / “{count} moedas retidas”.
- **Este aparelho:** “este computador”, “este telefone”; “dispositivo” quando servir para os dois.

## Terms

### Navegação e ações

| English | pt-BR | Nota |
|---|---|---|
| Home / Activity | Início / Atividade | |
| Pay / Send / Receive | Pagar / Enviar / Receber | Substantivos: pagamento, envio, recebimento. |
| Scan | Escanear | “Escanear QR”. |
| Transfer | Transferir; transferência | Mover saldo entre bolsos ou a posse de um nome. Não substitui Enviar. |
| Move / Move money | Mover / Mover dinheiro | Substantivo: movimentação. |
| Swap | Trocar; troca | “Troco” é só o dinheiro que volta. |
| More / Settings | Mais / Configurações | Espaço estreito: “Ajustes”. |
| Tools / Contacts | Ferramentas / Contatos | |
| Spend & buy | Gastar e comprar | |
| Share (botão) | Compartilhar | |
| share (parte de masternode) | cota | “Sua cota”. |
| Copy / Copied / Paste | Copiar / Copiado / Colar | Concorde: “Endereço copiado”, “Chave copiada”. |
| Save / Cancel / Close / Back | Salvar / Cancelar / Fechar / Voltar | |
| Next / Continue / Done | Avançar / Continuar / Concluído | |
| Edit / Add | Editar / Adicionar | |
| Delete | Excluir | Apaga para sempre. |
| Remove | Remover | Tira de uma lista ou do app. “Delist”: “Retirar da venda”. |
| Try again / Retry | Tentar novamente | Em frase: “Tente novamente.” |
| View / Show / Hide | Ver / Mostrar / Ocultar | |
| Details / Review / Confirm | Detalhes / Revisar / Confirmar | |
| Accept / Ignore / Unignore | Aceitar / Ignorar / Deixar de ignorar | |
| Approve / Reject | Aprovar / Rejeitar | |
| Dismiss / Discard | Dispensar / Descartar | Dispensar fecha um aviso; descartar joga fora um rascunho ou dados. |
| Stop / Resume / Finish | Parar / Retomar / Concluir | |
| Lock / Unlock | Bloquear / Desbloquear; bloqueada | Carteira e app. “Block a contact”: “Bloquear contato”. |
| Sign / Verify / Sign in | Assinar / Verificar / Entrar | |
| Import / Export / Restore | Importar / Exportar / Restaurar | |
| Back up | Fazer backup | Nunca só “Copiar” nem “Exportar”. |
| Reset / Restart | Redefinir / Reiniciar | |
| Rescan | Reverificar; reverificação | |
| Abandon (transação) | Abandonar; abandonada | Nunca “Cancelar” nem “Excluir”. |
| Hold / Release (moedas) | Reter / Liberar; retida, liberada | |
| hold (ter) | ter | “tokens you hold”: “tokens que você tem”. |
| Hold (the QR, a button) | Segurar | |

### Dinheiro

| English | pt-BR | Nota |
|---|---|---|
| balance | saldo | |
| amount | valor | Não “quantia” nem “montante”. |
| fee / fees | taxa / taxas | Nunca “custo”, “preço” ou “tarifa”. |
| network fee / Platform fee | taxa de rede / taxa da Platform | |
| fee rate | taxa por kB | Sem unidade: “valor da taxa por tamanho”. |
| transaction / transaction ID | transação / ID da transação | |
| payment | pagamento | |
| payment request / payment link | solicitação de pagamento / link de pagamento | |
| recipient | destinatário | Rótulo curto: “Para”. |
| address / address book | endereço / livro de endereços | Estreito: “Endereços”. |
| note / memo | nota / memo | Memo: só o de depósito ou troca. “Message”: “Mensagem”. Aviso “Note:”: “Atenção:”. |
| label | etiqueta | |
| change (moedas que voltam) / change address | troco / endereço de troco | |
| Change (verbo) / a change | Alterar / alteração | Nunca “Trocar” (é Swap). |
| coin / UTXO | moeda / UTXO | |
| coin control | controle de moedas | |
| confirmation / confirmed | confirmação / confirmada (-o) | Concorde com transação (f.) ou pagamento (m.). |
| pending / unconfirmed | pendente / não confirmada (-o) | |
| locked by InstantSend | confirmada pelo InstantSend | Pagamento travado pela rede é uma boa notícia: nunca “bloqueado”. |
| Locked (chip de recompensa minerada ainda indisponível) | Bloqueada | Só quando ainda não dá para gastar. |
| block / block height | bloco / altura do bloco | |
| spendable / available | disponível para gastar / disponível | |
| on hold / reserved | retido (-a) / reservado (-a) | |
| exchange rate | taxa de câmbio | Nunca abreviar para “taxa”. |
| limit / minimum / maximum | limite / mínimo / máximo | Botão “Max”: “Máx”. |
| expires / expired | expira / expirado (-a) | |
| refund | reembolso; reembolsar | |
| order (compra) / order (sequência) | pedido / ordem | |
| quote | cotação | |
| gift card | cartão-presente | Plural: “cartões-presente”. |
| merchant | loja | Rótulo “Merchant” num pedido de pagamento: “Comerciante”. |
| barcode / card number | código de barras / número do cartão | |

### Categorias fiscais

| English | pt-BR | Nota |
|---|---|---|
| income / expense | Receita / Despesa | |
| transfer in / transfer out | Transferência recebida / enviada | Estreito: “Transf. recebida”, “Transf. enviada”. |
| internal | Interna | Sozinha. Nunca “transferência interna”. |

### Carteira e chaves

| English | pt-BR | Nota |
|---|---|---|
| wallet / wallet file | carteira / arquivo da carteira | |
| recovery phrase | frase de recuperação | 12 ou 24 palavras. Nunca “semente”, “seed” ou “frase secreta”. |
| extra recovery word | palavra de recuperação extra | Quando o inglês diz “Extra recovery word” (telefone). |
| BIP39 passphrase | frase secreta BIP39 | Quando o inglês diz “BIP39 passphrase” (computador). |
| passphrase | senha | A que desbloqueia o arquivo da carteira. |
| password | senha | Só de outras coisas, sempre qualificada: “gerenciador de senhas”, “senha da sua conta”. |
| PIN | PIN | |
| biometrics / fingerprint / face | biometria / impressão digital / reconhecimento facial | Estreito: “Digital”, “Rosto”. Touch ID, Face ID, Windows Hello sem traduzir. |
| private key / public key | chave privada / chave pública | |
| extended public key | chave pública estendida | |
| viewing key | chave de visualização | |
| watch-only wallet | carteira somente leitura | Chip: “Somente leitura”. |
| hardware wallet | carteira de hardware | |
| backup | backup | “o backup”. |
| encrypt / decrypt | criptografar / descriptografar | Nunca “encriptar”. |
| auto-lock | bloqueio automático | |
| derivation path / message signature | caminho de derivação / assinatura da mensagem | |

### Shielded (traduzido, como nos apps oficiais)

| English | pt-BR | Nota |
|---|---|---|
| Shielded (rótulo sozinho, bloco de saldo) | Blindado | Masculino: “saldo” subentendido. “Platform → Blindado”. |
| Shielded balance | saldo blindado | |
| Move to / from / in Shielded | Mover para o saldo blindado / do saldo blindado / no saldo blindado | Dentro de frase nunca “para Blindado” nem “de Blindado”. |
| Shielded address / payment / transaction | endereço blindado / pagamento blindado / transação blindada | Concorda com o substantivo. |
| Shield / Unshield | Blindar / Desblindar | Botão: “Blindar {amount}”, “Desblindar {amount}”. |
| shielding / unshielding | Blindando… / Desblindando… | Substantivos: blindagem, desblindagem. |
| Shielded notes / pool | notas blindadas / pool blindado | |

### Platform

| English | pt-BR | Nota |
|---|---|---|
| Platform / Platform balance | Platform / saldo da Platform | Nunca “Plataforma”. |
| identity / identity balance | identidade / saldo da identidade | |
| credits | créditos | |
| Top Up | Recarregar; recarga | “Reload” de tela é “Carregar novamente”. |
| Withdraw / withdrawal | Sacar / saque | |
| username / contested username | nome de usuário / nome de usuário contestado | Estreito: “Usuário”, “Contestado”. |
| display name / profile / profile picture | nome de exibição / perfil / foto de perfil | |
| contact request / invitation | solicitação de contato / convite | |
| register / token / document / contract | registrar / token / documento / contrato | |

### Sincronização e CoinJoin

| English | pt-BR | Nota |
|---|---|---|
| network / Mainnet / Testnet | rede / Mainnet / Testnet | Femininos: “na Testnet”. “test network”: “rede de teste”. |
| sync / syncing / synced | sincronizar, sincronização / Sincronizando… / Sincronizado | |
| up to date | Atualizado | |
| peer / node / header | par (pares) / nó / cabeçalho | |
| connection / offline | conexão / Sem conexão | Chip estreito: “Offline”. |
| mix / mixing / mixed coins | misturar / mistura / moedas misturadas | |
| rounds / denomination / session | rodadas / denominação / sessão | |

### Masternodes

| English | pt-BR | Nota |
|---|---|---|
| masternode / evonode | masternode / evonode | Masculinos; plural com -s. |
| shared masternode / share | masternode compartilhado / cota | |
| standby (dissolution) | dissolução de reserva | Sozinha: “reserva”. |
| dissolve / dissolution | dissolver / dissolução | |
| collateral / collateral transaction | garantia / transação de garantia | Também no CoinJoin. |
| owner / operator / voting key | chave do proprietário / do operador / de votação | |
| payout address / payout | endereço de pagamento / pagamento | |
| operator reward / service address | recompensa do operador / endereço do serviço | |
| registration | registro | |
| banned (PoSe) | banido (PoSe) | “Unban”: “Desbanir”. |
| proposal / budget / superblock | proposta / orçamento / superbloco | |
| vote (yes / no / abstain) | votar; voto Sim / Não / Abstenção | Botão: “Abster-se”. |
| voting deadline / funding / quorum | prazo de votação / financiamento / quórum | “Funding limit”: “limite de fundos”. |

### Configurações

| English | pt-BR | Nota |
|---|---|---|
| appearance / light / dark | Aparência / Claro / Escuro | |
| language / currency / notifications | Idioma / Moeda / Notificações | “Local currency”: “Moeda local”. |
| security / advanced | Segurança / Avançado | |
| developer options / experimental | Opções de desenvolvedor / Experimental | |
| discreet mode / hide balances | modo discreto / Ocultar saldos | |
| permission / location / camera | permissão / localização / câmera | |
| update / restart | atualizar, atualização / reiniciar | |
| release notes / diagnostics / log | notas da versão / diagnóstico / logs | “registro” fica para registration. |

## Traps

1. **Passphrase não é frase de recuperação.** O app Android antigo confunde os dois. “Enter your passphrase” → “Digite sua senha”, nunca “sua frase”. “The BIP39 passphrase isn't the passphrase you unlock with” → “A frase secreta BIP39 não é a senha que desbloqueia a carteira”.
2. **Desconhecido não é falha.** Failed → “Pagamento não enviado”. Unknown → “Não sabemos se foi enviado. Não pague de novo por enquanto.” Nunca “Falha ao enviar” se pode ter saído.
3. **“May” é dúvida.** “The payment may have been sent” → “O pagamento pode ter sido enviado”, não “pode ser enviado”.
4. **Não prometa mais que o inglês.** Mantenha “usually”, “about”, “can take” (“normalmente”, “cerca de”, “pode levar”). “Pendente” e “A caminho” não são “Recebido” nem “Concluído”.
5. **“Can't be undone”** → “Não é possível desfazer.” Não “não pode ser cancelado”.
6. **Remover uma carteira** não apaga o Dash: “Remover carteira”, nunca “Excluir seu Dash” nem algo que sugira perda na rede.
7. **Falsos amigos:** “actually” é “na verdade” (não “atualmente”); “eventually” é “com o tempo” ou “mais tarde” (não “eventualmente”); “once” é “quando” (“Once it syncs” → “Quando sincronizar”); “support” é “aceitar” ou “ser compatível” (não “suportar”); “apply” é “aplicar”, mas pedir um nome é “solicitar”.
8. **Withdraw × Remove × Abandon × Cancel:** Sacar (dinheiro da Platform) × Remover (tirar do app) × Abandonar (desistir de uma transação não confirmada) × Cancelar. Não misture. “Retirar” só em “Retirar da venda”.
9. **Fee e exchange rate** usam “taxa”: escreva “taxa de rede” e “taxa de câmbio” por extenso quando puder haver dúvida. “No Dash for the fee” → “Não há Dash para a taxa”.
10. **Português de máquina:** evite “por favor, note que”, “com sucesso” (“Pagamento enviado”, não “enviado com sucesso”), “o mesmo” como pronome, “seu/sua” em toda frase e gerúndio futuro (“vamos estar enviando”).
11. **Trancado, travado, bloqueado:** carteira fechada é “bloqueada”; moeda separada é “retida”; pagamento “locked by InstantSend” é “confirmado” (o chip “Locked” de recompensa imatura é “Bloqueada”); transferência parada é “parada” ou “pendente”.
12. **“Your funds are safe”** → “Seus fundos estão seguros”, só quando o inglês diz. “Still yours” → “continua sendo seu”.
