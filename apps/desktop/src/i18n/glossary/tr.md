# Türkçe (tr)

## Style

- **Address:** "siz" in every sentence ("Cüzdanınız", "Tekrar deneyin", "Emin misiniz?"). Never "sen" in a sentence, never "Sayın", "Bey" or "Hanım". Turkish has no grammatical gender; keep it that way.
- **Tone:** short, plain, calm, like a good banking app. Drop "lütfen", "başarıyla" and exclamation marks.
- **Buttons and menu items:** bare imperative, the usual Turkish UI form: "Gönder", "Kaydet", "Kilidi aç". A button is not a sentence, so it does not take "-in".
- **Titles, labels, settings rows:** nouns ("Ayarlar", "Yedekleme", "Ödeme isteği"). A title that asks for an action uses "-in": "Cüzdanınızı yedekleyin".
- **Progress / results:** passive: "Gönderiliyor…", "Senkronize ediliyor…", "Gönderildi", "Kaydedildi". Never "Gönderiyorum".
- **Capitals:** sentence case ("Alıcı adresi", not "Alıcı Adresi"). Upper-case of i is İ, of ı is I.
- **Quotes:** “…”. **Apostrophe:** ’ (U+2019). **Ellipsis:** the one character "…", no space before.
- **Percent:** sign first, no space: "%50", "%{percent}".
- **Colon:** no space before. Capital after it only for a full sentence or a name.
- **Dashes:** spaced "–" in a sentence, unspaced in ranges ("2–8").
- **Numbers:** Western digits, "." groups thousands, "," for decimals: "1.000 DASH", "4.000 DASH", "0,5". No suffix on a number if you can avoid it; app-formatted values are never edited.

### Suffixes

Hard rules:

1. **Never put a suffix on "DashPay Desktop".** A phone replaces it with "DashPay", which takes different suffixes. Not "DashPay Desktop’u", "…’ta", "…’un". Reword: "DashPay Desktop uygulamasını yeniden başlatın", "DashPay Desktop uygulamasında".
2. **Never put a suffix or a sound-dependent particle on a {placeholder}** (name, amount, address, wallet, coin, date, count). That includes "’e/’a", "’de/’da", "’den/’dan", "’in/’ın", "’i/’ı", "-le/-la", "-dir", "mi/mı/mu/mü", "de/da". Use a carrier noun, a colon or a separate postposition:
   - "Alıcı: {name}", "Gönderen: {name}"
   - "{name} adlı kişiye", "{name} adlı kişiden"
   - "{wallet} cüzdanında", "{address} adresine", "{amount} tutarındaki", "{date} tarihinden sonra"
   - "{name} için", "{name} ile", "{time} içinde"
   - "{name} eklensin mi?" ("mi" sits on the verb, never on the placeholder)

Latin names (spelling never changes):

- **Dash, DASH, mDASH, duffs:** no suffix at all. "Dash ağı", "Dash cüzdanı", "Dash gönderin", "Dash bakiyeniz", "{amount} DASH".
- **DashPay** (alone): prefer "DashPay profiliniz"; where needed DashPay’i, DashPay’e, DashPay’de, DashPay’den, DashPay’in.
- **Platform:** Platform’u, Platform’a, Platform’da, Platform’dan, Platform’un; labels: "Platform bakiyesi".
- **CoinJoin:** prefer "CoinJoin karıştırması", "CoinJoin bakiyesi"; where needed CoinJoin’i, CoinJoin’e, CoinJoin’de, CoinJoin’den, CoinJoin’in.
- **InstantSend, WalletConnect:** with a noun or "ile": "InstantSend ile", "WalletConnect bağlantısı".

### Plurals

Give `one` and `other`. The noun stays singular after a number ("1 alıcı", "5 alıcı"), so both forms are usually the same text. Without a number, use "-ler/-lar" in `other` ("Bu coin" / "Bu coinler").

## Terms

### Navigation and actions

| English | Turkish | Note |
|---|---|---|
| Home | Ana sayfa | tab and screen |
| Activity | Etkinlik | the history list; not "Faaliyet" |
| Pay | Öde | noun: ödeme |
| Send | Gönder | progress: Gönderiliyor…; done: Gönderildi |
| Receive | Al | received: Alındı |
| Request (ask for money) | İste | noun: istek |
| Scan | Tara | "QR kodu tara" |
| Transfer (own balances) | Transfer et | noun: transfer |
| Transfer (a username or token to someone else) | Devret | noun: devir |
| Move (funds) | Taşı | "Shielded" moves below have their own verbs |
| Swap | Takas et | noun and title: Takas |
| More · Move money · Spend & buy | Daha fazla · Para işlemleri · Harca ve satın al | More: narrow: Diğer; Move money: title of the Send/Receive/Scan sheet |
| Settings · Tools · Contacts | Ayarlar · Araçlar · Kişiler | |
| Share (button) | Paylaş | a masternode share is "pay" |
| Copy / Copied · Paste | Kopyala / Kopyalandı · Yapıştır | |
| Save / Saved | Kaydet / Kaydedildi | not for Register |
| Cancel · Close / Dismiss | İptal · Kapat | Cancel: state: İptal edildi |
| Back | Geri | never "Geri al" (that is Undo) |
| Next · Continue · Done · Edit | İleri · Devam · Bitti · Düzenle | |
| Change (verb) | Değiştir | noun: değişiklik |
| Delete | Sil | data is destroyed |
| Remove | Kaldır | taken off a list or device; delist: "Satıştan kaldır" |
| Discard | At | a draft, changes: "Taslağı at" |
| Clear | Temizle | filters, search, clipboard |
| Add · Try again / Retry | Ekle · Tekrar dene | Try again / Retry: in sentences: Tekrar deneyin |
| View · Show / Hide · Details | Görüntüle · Göster / Gizle · Ayrıntılar | |
| Review | İncele | never "Değerlendir" (rate) |
| Confirm / Approve | Onayla | |
| Accept / Reject | Kabul et / Reddet | |
| Ignore | Yoksay | state: Yoksayıldı |
| Lock / Unlock | Kilitle / Kilidi aç | state: Kilitli; noun: kilit |
| Block (a person) | Engelle | |
| Sign (cryptography) | İmzala | sign in: Giriş yap |
| Verify | Doğrula | not "Onayla" |
| Import / Export · Restore · Reset | İçe aktar / Dışa aktar · Geri yükle · Sıfırla | Restore: wallet or backup |
| Back up | Yedekle | noun: yedek, yedekleme |
| Rescan | Yeniden tara | noun: yeniden tarama |
| Abandon (a transaction) | Vazgeç | "İşlemden vazgeç"; state: Vazgeçildi. Never "İptal" |
| Withdraw | Çek | noun: çekim |
| Hold (coins) / on hold | Tut / tutuluyor | "Tutulan tutar"; not "beklemede" (pending) |
| Hold (the QR code at the camera) | Sabit tutun | |
| Release (coins, collateral) | Serbest bırak | |
| Stop | Durdur | |

### Money

| English | Turkish | Note |
|---|---|---|
| balance · amount | bakiye · tutar | amount: not "miktar" |
| fee | ücret | never "maliyet" or "fiyat" |
| network fee · Platform fee · fee rate | ağ ücreti · Platform ücreti · ücret oranı | |
| transaction · transaction ID · payment | işlem · işlem kimliği · ödeme | transaction · transaction ID: narrow: TXID |
| payment request · payment link | ödeme isteği · ödeme bağlantısı | |
| recipient · address · address book | alıcı · adres · adres defteri | |
| note, memo | not | swap protocol memo: "memo" |
| Note: (heads-up) | Dikkat: | |
| label | etiket | |
| change (coins coming back) · change address | para üstü · para üstü adresi |  |
| coin / UTXO · coin control | coin / UTXO · coin seçimi | coin / UTXO: plural: coinler |
| confirmation · confirmed / unconfirmed · pending | onay · onaylandı / onaylanmamış · beklemede | confirmation: "{count} onay"; pending: before a noun: bekleyen |
| locked by InstantSend | InstantSend ile kilitlendi | |
| block / block height · spendable / available · exchange rate | blok / blok yüksekliği · harcanabilir / kullanılabilir · döviz kuru | exchange rate: short: kur |
| limit | limit | |
| minimum / maximum | en az / en fazla | field labels: Asgari / Azami; "Max" button: Tümü |
| expires / expired | süresi doluyor / süresi doldu | date label: Son geçerlilik |
| refund · order (purchase) / order (sequence) · quote | iade · sipariş / sıra · fiyat teklifi |  |
| gift card · merchant · barcode · card number | hediye kartı · satıcı · barkod · kart numarası | |

### Tax categories

| English | Turkish | Note |
|---|---|---|
| income · expense · transfer in / transfer out | Gelir · Gider · Gelen transfer / Giden transfer |  |
| internal | Dahili | the category word alone; never "Dahili transfer" |

### Wallet and keys

| English | Turkish | Note |
|---|---|---|
| wallet | cüzdan | |
| recovery phrase | kurtarma sözcük grubu | grubunuz, grubunu, grubundan. Its words: "sözcük" (not "kelime") |
| extra recovery word · BIP39 passphrase | ek kurtarma sözcüğü · BIP39 parolası | BIP39 passphrase: always with "BIP39" |
| passphrase (wallet file) | cüzdan parolası | "Yeni cüzdan parolası"; a backup file: yedek parolası |
| password (accounts, other services) | şifre | |
| PIN | PIN | PIN’i, PIN’e |
| biometrics / fingerprint / face · watch-only wallet | biyometri / parmak izi / yüz · yalnızca izleme cüzdanı | biometrics / fingerprint / face: Face ID, Touch ID unchanged |
| private key / public key · extended public key · viewing key | özel anahtar / açık anahtar · genişletilmiş açık anahtar · görüntüleme anahtarı |  |
| key (cryptography) / key (keyboard) | anahtar / tuş | |
| hardware wallet · backup | donanım cüzdanı · yedek | |
| encrypt / decrypt | şifrele / şifresini çöz | |
| auto-lock | otomatik kilit | |
| derivation path · message signature | türetme yolu · mesaj imzası | |

### Shielded

| English | Turkish | Note |
|---|---|---|
| Shielded (label alone) | Korumalı | balance tile, "From/To" value. Never "Shielded" |
| shielded balance | Korumalı bakiye | Move to Shielded: "Korumalı bakiyeye taşı"; from Shielded: "Korumalı bakiyeden"; in Shielded: "Korumalı bakiyede" |
| Platform → Shielded | Platform → Korumalı | |
| shielded payment / address | korumalı ödeme / korumalı adres | |
| Shield (verb) | Korumaya al | "{amount} korumaya al"; done: Korumaya alındı |
| Unshield (verb) | Korumadan çıkar | "{amount} korumadan çıkar"; done: Korumadan çıkarıldı |
| shielding / unshielding | korumaya alma / korumadan çıkarma | progress: Korumaya alınıyor… / Korumadan çıkarılıyor… |

Capital "Korumalı" for the balance's name; lower case when it only describes a payment or address.

### Platform

| English | Turkish | Note |
|---|---|---|
| Platform balance | Platform bakiyesi | |
| identity · credits | kimlik · kredi | credits: only where English says credits |
| identity balance | kimlik bakiyesi | never "kredi" |
| Top Up | Bakiye ekle | noun: bakiye ekleme |
| withdrawal | çekim | |
| username · contested username · display name | kullanıcı adı · çekişmeli kullanıcı adı · görünen ad | contested username: a contest: ad yarışı |
| profile / profile picture | profil / profil fotoğrafı | |
| contact / contact request · invitation | kişi / kişi isteği · davetiye | invitation: its link: davet bağlantısı |
| register / registration (username, masternode) | Kaydettir / kayıt | |
| token · document · contract | token · belge · sözleşme | |

### Sync and CoinJoin

| English | Turkish | Note |
|---|---|---|
| network · Mainnet / Testnet · up to date | ağ · Ana ağ / Test ağı · güncel |  |
| sync / syncing / synced | senkronizasyon / Senkronize ediliyor… / Senkronize edildi | |
| peer · node · header | eş · düğüm · başlık | |
| connection / offline | bağlantı / çevrimdışı | |
| mix / mixing · mixed coins | Karıştır / karıştırma · karıştırılmış coinler |  |
| rounds / denomination / session | tur / küpür / oturum | |

### Anadüğümler (masternodes)

| English | Turkish | Note |
|---|---|---|
| masternode | anadüğüm | the official apps' word: anadüğümü, anadüğüme, anadüğümde; plural anadüğümler. evonode stays "evonode" |
| evonode | evonode | evonode’u, ’a, ’lar |
| shared masternode · share (of a shared masternode) · collateral | ortak anadüğüm · pay · teminat |  |
| standby (dissolution, file) | yedek fesih, yedek dosyası | |
| dissolve / dissolution | Feshet / fesih | |
| owner / operator / voting key | sahip / operatör / oylama anahtarı | |
| payout address / payout | ödeme adresi / anadüğüm ödemesi | |
| operator reward · service address | operatör ödülü · hizmet adresi | |
| banned (PoSe) | yasaklı (PoSe) | not "kilitli" or "engelli" |
| proposal · budget · superblock | öneri · bütçe · süperblok | proposal: not "teklif" (that is a quote) |
| vote · yes / no / abstain · voting deadline | Oy ver · Evet / Hayır / Çekimser · oylama son tarihi | vote: noun: oy; process: oylama |
| Lock (username vote) | Adı kilitle | nobody gets the name |
| funding | fonlama | funding line: fonlama eşiği |
| collateral transaction · quorum | teminat işlemi · quorum | |

### Settings

| English | Turkish | Note |
|---|---|---|
| appearance · light / dark / system · language · currency · notifications · security · advanced | görünüm · açık / koyu / sistem · dil · para birimi · bildirimler · güvenlik · gelişmiş |  |
| developer options · experimental | geliştirici seçenekleri · deneysel | |
| discreet mode / hide balances | gizlilik modu / bakiyeleri gizle | |
| permission · location · camera | izin · konum · kamera | |
| update / restart | güncelleme (verb: Güncelle) / Yeniden başlat | refresh: Yenile |
| release notes | sürüm notları | |
| diagnostics / log | tanılama / günlük kaydı | "günlük" alone reads as "daily" |

## Traps

1. **Seed words.** Never "tohum", "seed", "anımsatıcı" or "kurtarma parolası". Only "kurtarma sözcük grubu" (not "kurtarma cümlesi" or "kurtarma ifadesi").
2. **Four secrets.** "kurtarma sözcük grubu", "cüzdan parolası", "şifre" and "PIN" are never swapped. The official apps use "parola" and "şifre" for each other.
3. **Failed or unknown.** Failed: "Ödeme gönderilmedi". Unknown: "Ödeme gönderilmiş olabilir. Tekrar ödemeyin." Never "başarısız" or "hata" for an unknown result.
4. **Abandon.** "İşlemden vazgeç", not "İşlemi iptal et" or "Geri al": the network may still confirm it.
5. **Cannot be undone:** "Bu geri alınamaz." Avoid "Bu işlem geri alınamaz" unless a transaction is meant, since "işlem" reads as one.
6. **Pending** is "beklemede", not "askıda". "Gönderildi" is not "onaylandı" or "ulaştı".
7. **Change** coins are "para üstü", never "değişiklik" or "bozuk para". "Change address" the field is "para üstü adresi"; the button is "Adresi değiştir".
8. **Internal.** Never "dahili transfer" (the official apps have it). Name both ends: "Platform bakiyesinden Dash cüzdanına".
9. **Fee** is "ücret". "Free" is "ücretsiz", not "bedava".
10. **Contacts** are people: "kişi isteği", not "iletişim isteği" (official apps).
11. **Verify / Confirm:** checking an identity or signature is "Doğrula"; agreeing to a payment is "Onayla".
12. **Machine phrasing:** not "başarıyla gönderildi", "bir şeyler yanlış gitti", "lütfen … yapınız". Say "Gönderildi", "Bir sorun oluştu", "Tekrar deneyin".
13. **Suffix traps:** "{name}’e gönder", "{amount}’lik", "{name} mi?", "DashPay Desktop’u" and "Dash’i" are all wrong. See Suffixes.
