# Français (fr)

## Style
- **Address:** « vous », always. Never « tu ».
- **Tone:** short, plain, warm-neutral, like a good banking app. Say what the user needs, in few words.
- **Buttons, menu items, links:** infinitive (« Envoyer », « Annuler », « Voir les détails »). **Instructions in sentences:** vous imperative (« Saisissez le montant »).
- **Titles, tabs, labels:** sentence case (« Phrase de récupération »), never Title Case. No final period on buttons and titles.
- **Devices:** desktop « cliquez » or, better, a neutral verb (« choisissez »); phone (`@mobile`) « touchez ».
- **Gender-neutral:** avoid participles and adjectives that agree with the user. « Connexion réussie », not « Vous êtes connecté(e) ». No « (e) », no point médian.
- **Quotes:** « … » with U+00A0 inside: « {who} ». Never “ ” or " ".
- **Apostrophe:** typographic ’.
- **Spacing:** type a real no-break space (U+00A0) before `:` `?` `!` `;` `%` (« Frais : {fee} », « 50 % »). Ellipsis is one character « … », no space before.
- **Numbers:** Western digits; group thousands with U+202F, decimal comma: « 1 000 DASH », « 0,5 DASH ». Keep the unit after the number.
- **Names:** Dash, DashPay, CoinJoin, InstantSend, Platform, WalletConnect unchanged, never pluralised (« des Dash », not « dashs »). « sur Platform », « le réseau Dash », « un paiement CoinJoin ».
- **Placeholders:** the value is unknown, so nothing may depend on its gender, number or first letter. Avoid elision and agreement: « Destinataire : {name} », « Contact : {name} » rather than « de {name} » where possible; never « d’{name} », « le {name} », « {name} est connecté ». Put a noun first: « le portefeuille {wallet} », « le masternode {label} », « un montant de {amount} ».
- **Plurals:** `one` covers 0 and 1, `other` the rest (« 0 pièce », « 1 pièce », « 2 pièces »). Agree the noun, adjective and verb in each form. Keep `{count}` in `one` so that 0 reads right.

## Terms

### Navigation and actions
| English | French | Note |
|---|---|---|
| Home / Activity | Accueil / Activité | « Voir dans Activité » |
| Pay / Send / Receive | Payer / Envoyer / Recevoir | « Envoyer » is also the nav item; received: « Reçu » |
| Scan | Scanner | a QR code: « code QR » |
| Transfer (verb/noun) | Transférer / transfert | |
| Move (between the user's own balances) | Transférer / transfert | never « transfert interne » |
| Move money | Transférer des fonds | |
| Swap | Échanger (button) / Échange (noun, nav) | |
| More / Settings / Tools / Contacts | Plus / Réglages / Outils / Contacts | not « Paramètres » |
| Spend & buy | Dépenser et acheter | short: « Dépenser » |
| Share (button) | Partager | |
| Copy / Copied | Copier / Copié | agree with the noun: « Adresse copiée » |
| Paste | Coller | |
| Save / Cancel / Close / Back | Enregistrer / Annuler / Fermer / Retour | cancel stops something not yet done |
| Next / Continue / Done | Suivant / Continuer / Terminé | |
| Edit / Change (button) | Modifier | |
| Delete | Supprimer | |
| Remove | Supprimer | wallet, key, address, picture, order, filter. Only « Retirer de … » for a list, favorites or sale; never a bare « Retirer » (that is Withdraw) |
| Add | Ajouter | |
| Try again / Retry | Réessayer | |
| Start over | Recommencer | |
| View | Voir | |
| Show / Hide | Afficher / Masquer | |
| Dismiss (a card) | Masquer | |
| Details | Détails | |
| Review | Vérifier | « Vérifier le paiement » |
| Confirm / Accept / Ignore | Confirmer / Accepter / Ignorer | state: « Demande ignorée » |
| Lock / Unlock | Verrouiller / Déverrouiller | wallet, and locked coins |
| Sign (message, transaction) | Signer / signature | |
| Sign in / Sign out | Se connecter / Se déconnecter | |
| Verify | Vérifier | |
| Import / Export | Importer / Exporter | noun: importation, exportation |
| Restore | Restaurer / restauration | |
| Back up | Sauvegarder | |
| Reset | Réinitialiser | |
| Rescan | Réanalyser / réanalyse | not « Scanner », which is the camera |
| Abandon (a transaction) | Abandonner | never « Annuler la transaction »: it may still confirm |
| Hold (coins) / held | Retenir / retenu | « Pièces retenues » |
| Release (coins, collateral) | Libérer | |
| Hold (the QR code) | Placez | « Placez le code QR devant la caméra » |

### Money
| English | French | Note |
|---|---|---|
| balance | solde | |
| amount | montant | |
| fee | frais (masc. plural) | « Les frais ont changé » |
| network fee | frais de réseau | |
| Platform fee | frais Platform | |
| fee rate | taux de frais | narrow: « Taux » |
| transaction / payment | transaction / paiement | |
| transaction ID | identifiant de transaction | narrow: « ID de transaction » |
| payment request | demande de paiement | not « requête » |
| payment link | lien de paiement | |
| payment address (DashPay) | adresse de paiement | |
| recipient / address / address book | destinataire / adresse / carnet d’adresses | |
| note (user's own) | note | |
| note (Shielded pool) | note | « notes Shielded » → « notes blindées » |
| memo (sent with a payment or swap) | mémo | on a payment request: « Message » |
| label | libellé | not « étiquette » |
| change (coins back) | monnaie | |
| change address | adresse de monnaie | |
| coin / UTXO | pièce / UTXO | « pièces (UTXO) » where both help |
| coin control | contrôle des pièces | choosing coins: « sélection des pièces » |
| confirmation / confirmed | confirmation / confirmé | |
| pending | en attente | |
| unconfirmed | non confirmé | |
| locked by InstantSend | verrouillé par InstantSend | |
| block | bloc | |
| block height | hauteur de bloc | |
| spendable / available | disponible | « dépensable » only to contrast with « disponible » |
| on hold | retenu | |
| exchange rate | taux de change | |
| limit / spending limit | limite / limite de dépense | |
| minimum / maximum | minimum / maximum | « montant minimum » |
| expires / expired | expire / expiré | « Expire dans {time} » |
| refund | remboursement (noun), rembourser | |
| order (gift card, swap) | commande | |
| order (sorting) | ordre | |
| quote | devis | « Actualiser le devis » |
| gift card | carte-cadeau, pl. cartes-cadeau | |
| merchant / barcode / card number | commerçant / code-barres / numéro de carte | |

### Tax categories
| English | French |
|---|---|
| income / expense / transfer in / transfer out / internal | Revenu / Dépense / Transfert entrant / Transfert sortant / Interne |

### Wallet and keys
| English | French | Note |
|---|---|---|
| wallet | portefeuille | |
| recovery phrase | phrase de récupération | 12 or 24 words; never « phrase secrète », « graine », « seed » |
| extra recovery word (phone) | mot de récupération supplémentaire | |
| BIP39 passphrase | phrase de passe BIP39 | always with « BIP39 » |
| passphrase (unlocks the wallet file) | phrase de passe | never « mot de passe » |
| password | mot de passe | accounts, protected files or keys |
| PIN | code PIN | |
| biometrics / fingerprint / face | biométrie / empreinte digitale / visage | Face ID, Touch ID unchanged |
| private key / public key | clé privée / clé publique | |
| extended public key | clé publique étendue | |
| viewing key | clé de consultation | |
| key (keyboard) | touche | |
| watch-only wallet | portefeuille en lecture seule | |
| hardware wallet | portefeuille matériel | |
| backup | sauvegarde | |
| encrypt / decrypt | chiffrer / déchiffrer | never « crypter » |
| auto-lock | verrouillage automatique | narrow: « Verrouillage auto » |
| derivation path | chemin de dérivation | |
| message signature | signature de message | |

### Shielded
| English | French | Note |
|---|---|---|
| Shielded (tile, label, chip) | Blindé | alone, stands for « solde blindé » |
| Shielded balance | solde blindé | « vers le solde blindé », « depuis le solde blindé », « dans le solde blindé » |
| Move to Shielded / from Shielded | Transférer vers le solde blindé / depuis le solde blindé | narrow: « Vers Blindé », « Depuis Blindé » |
| Shield (verb) | Blinder | « Blinder {amount} » |
| Unshield (verb) | Déblinder | not « Retirer », which is Withdraw |
| shielding / unshielding | blindage / déblindage | « Blindage en cours » |
| shielded address / payment | adresse blindée / paiement blindé | |

### Platform
| English | French | Note |
|---|---|---|
| Platform balance | solde Platform | |
| identity | identité | |
| identity balance | solde d’identité | « le solde de votre identité » |
| credits | crédits | |
| Top Up | Recharger / recharge | |
| Withdraw / withdrawal | Retirer / retrait | |
| username | nom d’utilisateur | |
| contested username | nom d’utilisateur contesté | |
| display name | nom affiché | |
| profile / profile picture | profil / photo de profil | |
| contact request | demande de contact | |
| invitation | invitation | |
| register / registration | inscrire / inscription | « Enregistrer » is Save |
| token | jeton | |
| document / contract | document / contrat | |

### Sync and CoinJoin
| English | French | Note |
|---|---|---|
| network | réseau | |
| Mainnet / Testnet | réseau principal / réseau de test | chips: « Mainnet », « Testnet » |
| sync / syncing / synced | synchroniser / synchronisation / synchronisé | |
| up to date | à jour | |
| peer / node / header / connection / offline | pair / nœud / en-tête / connexion / hors connexion | |
| mix / mixing | mélanger / mélange | |
| mixed coins | pièces mélangées | |
| rounds / denomination / session | tours / coupure / session | |

### Masternodes and governance
| English | French | Note |
|---|---|---|
| masternode / evonode | masternode / evonode | both masculine |
| shared masternode | masternode partagé | |
| share (of a shared masternode) | part | « {share} % » → « Part : {share} % » |
| standby (dissolution) | dissolution de secours | |
| dissolve / dissolution | dissoudre / dissolution | |
| collateral | garantie | not « caution », « collatéral » |
| collateral transaction | transaction de garantie | |
| owner / operator / voting key | clé de propriétaire / clé d’opérateur / clé de vote | |
| payout / payout address | versement / adresse de versement | not « adresse de paiement » |
| operator reward / service address / registration | récompense de l’opérateur / adresse de service / inscription | |
| banned (PoSe) | banni (PoSe) | |
| proposal | proposition | |
| budget / superblock / funding / quorum | budget / superbloc / financement / quorum | voting deadline: « date limite de vote » |
| vote / yes / no / abstain | voter / Oui / Non / S’abstenir | noun « vote » |

### Settings
| English | French | Note |
|---|---|---|
| appearance / light / dark | apparence / clair / sombre | |
| language | langue | |
| currency | devise | « monnaie » is change |
| notifications / security | notifications / sécurité | |
| advanced / developer options | avancé / options pour les développeurs | « Options avancées » |
| experimental | expérimental | |
| discreet mode / hide balances | mode discret / masquer les soldes | |
| permission | autorisation | |
| location / camera | localisation / caméra | |
| update | mise à jour / mettre à jour | |
| restart / release notes / diagnostics / log | redémarrer / notes de version / diagnostic / journal (journaux) | |

## Traps
1. **Fee** is « frais », never « coût » or « prix ». « Free » of charge: « sans frais ».
2. **Four secrets, four words:** phrase de récupération (the words), phrase de passe (unlocks the file), phrase de passe BIP39 (extra, at creation), code PIN. « mot de passe » only for a real password. The official apps mix these up; do not copy them.
3. **Unknown is not failed.** « Le paiement est peut-être parti », « Statut inconnu », « Ne payez pas à nouveau avant d’être fixé ». Never « Échec » there. Failed, when certain: « Paiement non envoyé ».
4. **May still go through:** « peut encore aboutir ». Abandoning or closing never means « annulé ».
5. **Pending** is « en attente », never « pendant » or « en suspens ». Work running now: « en cours » (« Envoi en cours… »).
6. **Cannot be undone:** « Cette action est irréversible. » or « Impossible de revenir en arrière. »; for a payment « Les paiements sont irréversibles. »
7. **Held** coins are « retenues », not « bloquées » (sounds lost) or « verrouillées » (a user lock).
8. **False friends:** eventually → « à terme », not « éventuellement »; actually → « en réalité », not « actuellement »; support → « assistance » / « prendre en charge », not « supporter »; digital → « numérique »; balance → « solde », not « balance ».
9. **Display name** is « Nom affiché », not « Afficher le nom » (a mistake in the official app).
10. **Machine-sounding:** « Veuillez … avec succès », « a été complété », « faire une transaction ». Write « Réessayez. », « Paiement envoyé ».
11. **Older strings in fr.json** use « Protéger (Shield) », « Retirer de Shielded », « solde Shielded » and « Réinitialiser le mot de passe » (for the passphrase). Use « Blinder », « Déblinder », « solde blindé », « phrase de passe ».
