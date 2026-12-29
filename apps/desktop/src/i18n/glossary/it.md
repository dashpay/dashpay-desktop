# Italian (it) glossary

## Style

- **Address:** informal **tu** (tu, il tuo, ti), lower case. Never "Lei" or "voi". The official apps and this app's strings use tu.
- **Tone:** short, plain, calm, like a good banking app. No "Per favore" or "Si prega di", no exclamation marks, no "Ops".
- **Buttons and menu items:** imperative (tu), object after: "Invia", "Copia indirizzo", "Invia {amount}". Not the infinitive ("Inviare").
- **Instructions in text:** the same imperative: "Controlla Attività." "Inserisci il PIN."
- **Progress:** "Invio in corso…", "Sincronizzazione in corso…". **Done:** participle: "Inviato", "Copiato".
- **Titles:** sentence case: "Conferma pagamento".
- **Gender:** use verbs, not adjectives or participles that agree with the user: "Vuoi continuare?" not "Sei sicuro?"; "Ti diamo il benvenuto" not "Benvenuto"; "Hai effettuato l'accesso" not "Sei connesso". "Destinatario", "contatto" and "proprietario" are fine as field labels. No "*", "ə" or "o/a".
- **Quotes:** «…», no inner spaces. Use them for UI names and app-supplied names: «{who}».
- **Apostrophe:** ’. Accents must be correct: è, È (never E’), perché, più, può, già, né.
- **Ellipsis:** the single character …, no space before it.
- **Percent:** no space: "5%". **Colon:** no space before, lower case after. **Dash punctuation:** spaced en dash ( – ), never an em dash.
- **Numbers:** Western digits; grouping point, decimal comma: 1.000 DASH, 100.000.000 duffs, 0,5 DASH. Space between number and unit. "sec", "min", "ad es.".
- **Latin names:** unchanged, no plural -s, no hyphens: indirizzo Dash, contatto DashPay, saldo CoinJoin, commissione Platform, conferma InstantSend, connessione WalletConnect. "rete Dash"; "i Dash" for money. No article before Platform, DashPay or CoinJoin as names: "su Platform", "in DashPay"; "il mixing CoinJoin".
- **Placeholders:** put no article, elided preposition, adjective or verb agreement on an unknown value. Not "l'{amount}", "il {amount}", "{amount} sono stati aggiunti" (1 may be singular). Write "Hai ricevuto {amount}", "Aggiunti al saldo: {amount}", "Importo: {amount}", "Portafoglio di {name}". "a {name}" and "da {name}" are fine (never "ad {name}").
- **Genders:** il portafoglio, il PIN, la passphrase, la password, l'indirizzo, il nodo, il masternode, l'evonode, il token, il saldo, la rete, l'identità, l'aggiornamento, il backup.
- **Plurals:** forms `one` and `other`; add `many` (same text as `other`) only if the catalog asks for it. Keep {count} in `one`. Change noun, adjective, participle and verb together: "{count} moneta bloccata" / "{count} monete bloccate"; "{count} parola" / "{count} parole".

## Terms

In a row with several terms, ";" separates them in the same order.

### Navigation and actions

| English | Italian | Note |
|---|---|---|
| Home; Activity | Home; Attività | |
| Send; Pay | Invia; Paga | nouns Invio; Pagamento |
| Receive; Scan | Ricevi; Scansiona | noun Scansione; never "Analizza" |
| Transfer | Trasferisci | noun Trasferimento; also a username or token |
| Move | Sposta | between the user's own balances; noun Spostamento |
| Swap | Scambia | noun and title: Scambio |
| More; Settings | Altro; Impostazioni | |
| Tools; Contacts | Strumenti; Contatti | |
| Move money; Spend & buy | Sposta denaro; Spendi e compra | |
| Share (button); Copy / Copied | Condividi; Copia / Copiato | |
| Paste; Save | Incolla; Salva | |
| Cancel | Annulla | stops a step or a payment not yet sent |
| Close; Back | Chiudi; Indietro | |
| Next; Continue; Done | Avanti; Continua; Fatto | |
| Edit; Change (verb); change (a modification) | Modifica; Cambia; modifica | |
| Delete | Elimina | data is destroyed |
| Remove | Rimuovi | taken out of a list or this app |
| Discard | Scarta | a draft, edits, an unsent step |
| Add; Try again / Retry | Aggiungi; Riprova | |
| View; Show | Vedi; Mostra | |
| Hide; Dismiss; Details | Nascondi; Chiudi; Dettagli | |
| Review | Rivedi | "Rivedi pagamento"; "check it" in a sentence: Controlla |
| Confirm | Conferma | |
| Accept; Approve; Reject | Accetta; Approva; Rifiuta | |
| Ignore / Ignored | Ignora / Ignorato | |
| Lock / Unlock | Blocca / Sblocca | wallet and coins; state: Bloccato / Sbloccato |
| Sign; Sign in | Firma; Accedi | noun Firma; Accesso |
| Verify; Import / Export | Verifica; Importa / Esporta | |
| Restore | Ripristina | noun Ripristino |
| Back up; Reset | Fai il backup; Reimposta | narrow button: Backup |
| Rescan | Riscansiona | noun Nuova scansione |
| Abandon (a transaction) | Abbandona | chip: Abbandonata (transazione), Abbandonato (pagamento) |
| Disconnect | Disconnetti | |
| Hold / Release (coins) | Trattieni / Libera | held: trattenuto, -i; never "bloccato" |

### Money

| English | Italian | Note |
|---|---|---|
| balance | saldo | never "bilancio" |
| amount | importo | |
| fee | commissione | plural commissioni; never tariffa, costo, prezzo |
| network fee; Platform fee | commissione di rete; commissione Platform | |
| fee rate | tasso di commissione | |
| transaction / transaction ID | transazione / ID transazione | |
| payment; payment request | pagamento; richiesta di pagamento | |
| payment link; recipient | link di pagamento; destinatario | |
| address / address book | indirizzo / rubrica | |
| note (the user's own) / memo | nota / memo | memo: swap or Shielded memo |
| note (a hint or warning) | nota | warning: avviso |
| label | etichetta | |
| change (coins back); change address | resto; indirizzo di resto | |
| coin, coins / UTXO | moneta, monete / UTXO | UTXO is invariable |
| coin control | controllo monete | |
| confirmation / confirmed | conferma, conferme / Confermato | "Confermata" for a transaction |
| pending / unconfirmed | In sospeso / Non confermato | |
| locked by InstantSend | Confermato con InstantSend | never "bloccato"; noun: conferma InstantSend |
| block / block height | blocco / altezza del blocco | blockchain only |
| spendable / available | Disponibile | |
| on hold | trattenuto | |
| exchange rate | tasso di cambio | short: cambio |
| limit; minimum / maximum | limite; minimo / massimo | narrow: Min / Max |
| expires / expired | Scade / Scaduto | |
| refund / refunded | rimborso / Rimborsato | |
| order (purchase, swap); order (sorting) | ordine; ordinamento | |
| quote (price offer) | preventivo | |
| gift card | carta regalo, carte regalo | |
| merchant | commerciante | |
| barcode; card number | codice a barre; numero carta | |
| income / expense (tax) | Reddito / Spesa | |
| transfer in / transfer out (tax) | Trasferimento in entrata / in uscita | narrow: Trasf. in entrata / Trasf. in uscita |
| internal (tax) | Interna | agrees with "categoria"; one word only |

### Wallet and keys

| English | Italian | Note |
|---|---|---|
| wallet | portafoglio | never "wallet" |
| recovery phrase | frase di recupero | never "frase di ripristino", seed, mnemonica, parole di backup |
| extra recovery word | parola di recupero aggiuntiva | phone wording for the next row |
| BIP39 passphrase | passphrase BIP39 | never without "BIP39" |
| passphrase | passphrase | unlocks the wallet file |
| password | password | |
| PIN | PIN | |
| biometrics / fingerprint / face | biometria / impronta digitale / volto | face unlock: riconoscimento del volto; Face ID stays |
| private / public key | chiave privata / chiave pubblica | |
| extended public key | chiave pubblica estesa | |
| viewing key; key (of an identity) | chiave di visualizzazione; chiave | |
| watch-only wallet | portafoglio in sola lettura | chip: Sola lettura |
| hardware wallet | portafoglio hardware | |
| backup | backup | |
| encrypt / decrypt | Cripta / Decripta | criptato |
| auto-lock | blocco automatico | |
| derivation path; message signature | percorso di derivazione; firma del messaggio | |

### Shielded

| English | Italian | Note |
|---|---|---|
| Shielded (label alone, tile, chip) | Schermato | the official apps' word |
| Shielded balance | saldo schermato | |
| Move to Shielded / to Shielded | Sposta nel saldo schermato / nel saldo schermato | never "a Schermato" |
| from Shielded | dal saldo schermato | route label "Da": Schermato |
| in Shielded | nel saldo schermato | |
| Shielded address; Shielded payment | indirizzo schermato; pagamento schermato | |
| Shield (button) | Scherma | "Scherma {amount}" |
| shielding | schermatura | progress: Schermatura in corso… |
| Unshield (button) | Togli schermatura | with amount: "Togli {amount} dal saldo schermato" |
| unshielding | rimozione della schermatura | progress: Rimozione della schermatura in corso… |

### Platform

| English | Italian | Note |
|---|---|---|
| Platform | Platform | never "piattaforma" |
| Platform balance | saldo Platform | |
| identity; identity balance; DashPay balance | identità; saldo identità; saldo DashPay | |
| credits | crediti | |
| Top Up | Ricarica | noun ricarica |
| Withdraw / withdrawal | Preleva / prelievo | never "Ritira" |
| username | nome utente | not "username" |
| contested username; display name | nome utente contestato; nome visualizzato | |
| profile / profile picture | profilo / immagine del profilo | |
| contact request; invitation | richiesta di contatto; invito | |
| register | Registra | noun registrazione |
| token / document / contract | token / documento / contratto | token invariable |

### Sync and CoinJoin

| English | Italian | Note |
|---|---|---|
| network; Mainnet / Testnet | rete; Mainnet / Testnet | |
| sync / syncing / synced | Sincronizza / Sincronizzazione in corso… / Sincronizzato | noun sincronizzazione |
| up to date | Aggiornato | |
| peer / node / header | peer / nodo / header | peer, header invariable |
| connection / offline | connessione / Offline | |
| mix / mixing | Mixa / mixing | progress: Mixing in corso… |
| mixed coins | monete mixate | not "miscelate" |
| rounds; denomination; session | cicli; taglio; sessione | |

### Masternodes and governance

| English | Italian | Note |
|---|---|---|
| masternode / evonode | masternode / evonode | invariable: i masternode, gli evonode |
| shared masternode; share (of a masternode) | masternode condiviso; quota | |
| standby | riserva | file: file di riserva |
| dissolve / dissolution | Sciogli / scioglimento | |
| collateral; collateral transaction | collaterale; transazione collaterale | |
| owner key; operator key; voting key | chiave del proprietario; chiave operatore; chiave di voto | |
| payout address / payout; operator reward | indirizzo di pagamento / pagamento; ricompensa operatore | official apps' words |
| service address; registration | indirizzo del servizio; registrazione | |
| banned (PoSe) | Bannato (PoSe) | |
| proposal / budget / superblock | proposta / budget / superblocco | |
| vote | Vota | noun voto, votazione |
| yes / no / abstain | Sì / No / Astensione | button: Astieniti |
| voting deadline; funding | scadenza della votazione; finanziamento | |
| quorum | quorum | |

### Settings

| English | Italian | Note |
|---|---|---|
| appearance; light / dark | Aspetto; Chiaro / Scuro | |
| language; currency | Lingua; Valuta | |
| notifications; security | Notifiche; Sicurezza | |
| advanced; developer options | Avanzate; Opzioni sviluppatore | |
| experimental; discreet mode / hide balances | Sperimentale; Modalità riservata / Nascondi saldi | |
| permission; location / camera | autorizzazione; posizione / fotocamera | |
| update | aggiornamento | verb: Aggiorna |
| restart; release notes | Riavvia; Note di versione | |
| diagnostics / log | Diagnostica / log | log invariable |

## Traps

1. **InstantSend lock:** "Bloccato da InstantSend" says the money is frozen. Write "Confermato con InstantSend"; "Waiting for InstantSend lock" is "In attesa della conferma InstantSend".
2. **Unknown is not failed:** "Stato sconosciuto" / "Forse inviato. Controlla Attività prima di pagare di nuovo." Never "Non riuscito" or "Non inviato" unless nothing left the wallet.
3. **Pending:** "In sospeso". "may still go through" is "può ancora andare a buon fine", never "arriverà". "In arrivo" only when it will arrive.
4. **Secrets:** frase di recupero, passphrase, passphrase BIP39, password, PIN are five things. Never "password" for passphrase; never "seed" or "frase di ripristino".
5. **Fee:** never "tariffa", "costo" or "prezzo" (the current "Tariffa" strings are wrong). "prezzo" is only a market or listing price.
6. **Balance:** "saldo". "Bilancio" (in the official apps) is an accounting balance sheet.
7. **Withdraw:** "Preleva". "Ritira" (official iOS) reads as retract or take back. Delist a name: "Togli dalla vendita".
8. **Irreversible:** "Questa azione non può essere annullata." Not "disfatta". For money already sent, never suggest it can be reversed.
9. **Abandon:** "Abbandona" does not cancel the payment on the network. Never "Annulla" or "Elimina" for it; keep the warning that it may still go through.
10. **Blocco:** a blockchain block and a wallet lock share the noun. Say "Blocca / Bloccato / schermata di blocco" for the wallet, and add context for blocks ("in un blocco", "altezza del blocco"). Never "blocca" for hold.
11. **Change:** coins back are "resto", not "modifica" or "cambio"; the button is "Cambia"; "cambio" is the exchange rate.
12. **Calques:** not "Fatto con successo" (write "Fatto"), "Qualcosa è andato storto" (write "Si è verificato un errore."), "Assicurati di…" when "Controlla…" will do, "supportare/supporto" for a feature (write "compatibile"), "libreria", "domandare" for a request.
13. **Own moves:** name them (Sposta, Ricarica, Preleva, Scherma). Never "trasferimento interno".
14. **Claim vs request:** "claim" an invitation or name is "riscattare" or "ottenere"; "reclamare" means to complain.
