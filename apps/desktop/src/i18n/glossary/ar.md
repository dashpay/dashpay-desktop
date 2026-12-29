# Arabic (ar) glossary

This file decides over older strings in `locales/ar.json` and over the official apps.

## Style

- **Language:** Modern Standard Arabic, plain and understood everywhere. No dialect words.
- **Address:** the reader is "you" in the generic masculine singular, written so it reads as neutral: "رصيدك", "أدخل رمز PIN", "هل تريد المتابعة؟". No slashed or doubled forms (أدخل/ي), no plural of respect.
- **Gender:** never an adjective or participle about the user. Not "هل أنت متأكد؟", "أنت متصل", "عزيزي المستخدم"; ask "هل تريد…؟" or rephrase with a verbal noun.
- **Tone:** short, calm, like a good banking app. No "من فضلك" or "يرجى" unless it asks a real favour. No exclamation marks. No "قم بـ" ("غيّر", not "قم بتغيير"); no "بنجاح" on success messages ("تم الحفظ").
- **Buttons and menu items:** verbal noun (masdar), object after it: "إرسال", "نسخ العنوان", "إرسال {amount}". Never an imperative or "اضغط لـ".
- **Instructions in sentences:** imperative: "تحقق من النشاط.", "أدخل عبارة الاسترداد."
- **Progress:** "جارٍ الإرسال…", "جارٍ المزامنة…". **Done:** "تم الإرسال", "تم النسخ".
- **Titles:** short noun phrase, no final period. Arabic has no case of letters; names keep their own capitals.
- **Diacritics:** only where they prevent a misreading: shadda and tanween as usual (تعذّر، حاليًا), "عُقد" (nodes) with its damma.
- **Punctuation:** Arabic comma "،", semicolon "؛", question mark "؟". Period, colon and "!" as usual, no space before them, one after. Lists: "أ، ب، وج".
- **Quotes:** «…», inner “…”. Quote app-supplied names («{who}») and screen or button names inside a sentence («النشاط»).
- **Ellipsis:** the single character …, no space before it. **Percent:** "5%", no space. **Dash in a sentence:** spaced " — "; often "،" or a period reads better.
- **Numbers:** Western digits only (0123456789), never ٠١٢. Keep grouping and decimals as English: 1,000 DASH, 100,000,000 duffs, 0.5. Keep every number the English states as digits ("دقيقتان" must not replace a written "2" outside a plural message).
- **Bidi:** no bidi control characters in any text (no U+200E, U+200F, U+061C, U+2066–U+2069, U+202A–U+202E). The app isolates values itself. Fix odd order by rewording, not by marks.
- **Arrows:** "→" is not mirrored. Between Arabic words or {placeholders} write "←" ("الإعدادات ← المحافظ", "{from} ← {to}"). Keep the English arrow only between two fixed Latin words ("DASH → BTC"). "‹" and "›" mirror by themselves: copy them as English has them. Words like "left/right" in English: check the mirrored screen (usually swap).
- **Latin names** (Dash, DashPay, CoinJoin, InstantSend, Platform, WalletConnect, DASH, duffs): unchanged, never transliterated (not "داش"), no "ال", no "بـ / لـ / كـ" attached. Put an Arabic noun in front: "على شبكة Dash", "في تطبيق DashPay", "بعملة Dash", "خلط CoinJoin", "عبر InstantSend", "رسوم Platform". "و" may attach ("وDashPay").
- **{placeholders}:** values are unknown: attach no "ال" or "بـ / لـ / كـ", and let no verb or adjective take its gender or number from them. Use a carrier noun: "إلى {name}", "محفظة {name}", "سيصل مبلغ {amount}", "بعملة {currency}", "على العنوان {address}", "باستخدام {method}", or a colon: "الرسوم: {fee}". "و" may attach ("{rest} و{last}").

### Plurals

Six forms: `zero` (0), `one` (1), `two` (2), `few` (3–10, 103–110), `many` (11–99, 111), `other` (100–102, 1000, fractions).

| form | masculine (مستلم) | feminine (كلمة) |
|---|---|---|
| zero | لا مستلمين | لا كلمات |
| one | مستلم واحد | كلمة واحدة |
| two | مستلمان | كلمتان |
| few | {count} مستلمين | {count} كلمات |
| many | {count} مستلمًا | {count} كلمة |
| other | {count} مستلم | {count} كلمة |

- `two` takes case: "عملتان" as subject, "عملتين" as object or after a preposition. Match the sentence.
- `zero`, `one` and `two` may leave {count} out; the other three keep it. Write each form as a whole sentence so verbs and adjectives agree.

## Terms

In a row with several terms, "؛" separates them in the same order.

### Navigation and actions

| English | Arabic | Note |
|---|---|---|
| Home؛ Activity | الرئيسية؛ النشاط | |
| Send | إرسال | |
| Pay | دفع | a payment as a thing is "دفعة" |
| Receive؛ Scan | استلام؛ مسح | "مسح" is only for scanning; narrow: "مسح QR" |
| Transfer (money) | تحويل | |
| Transfer (a username or token to someone) | نقل | ownership moves: "نقل اسم المستخدم" |
| Move (between own balances) | نقل | "نقل الأموال" |
| Swap | مبادلة | progress: جارٍ المبادلة… |
| More؛ Settings | المزيد؛ الإعدادات | |
| Tools؛ Contacts | الأدوات؛ جهات الاتصال | |
| Move money؛ Spend & buy | نقل الأموال؛ الإنفاق والشراء | |
| Share (button) | مشاركة | masternode share: "حصة" |
| Copy؛ Copied؛ Paste | نسخ؛ تم النسخ؛ لصق | |
| Save؛ Cancel | حفظ؛ إلغاء | |
| Close؛ Back | إغلاق؛ رجوع | "Return" (send coins back): إعادة |
| Next؛ Continue؛ Done | التالي؛ متابعة؛ تم | |
| Edit؛ Change (verb) | تعديل؛ تغيير | not "تحرير" for Edit |
| Delete | حذف | data is destroyed |
| Remove | إزالة | taken off a list or this app |
| Discard (a draft, an unsent payment) | استبعاد | |
| Add | إضافة | |
| Try again؛ Retry | إعادة المحاولة | in a sentence: "أعد المحاولة." |
| View؛ Show؛ Hide؛ Details | عرض؛ إظهار؛ إخفاء؛ التفاصيل | Dismiss: إغلاق |
| Review؛ Confirm | مراجعة؛ تأكيد | |
| Accept؛ Ignore؛ Ignored | قبول؛ تجاهل؛ تم تجاهله | Approve: موافقة |
| Lock؛ Unlock؛ Locked | قفل؛ فتح القفل؛ مقفل | not "إلغاء القفل" |
| Sign؛ Sign in | توقيع؛ تسجيل الدخول | |
| Verify | التحقق | "Verify signature": التحقق من التوقيع |
| Import؛ Export | استيراد؛ تصدير | |
| Restore؛ Back up | استعادة؛ نسخ احتياطي | |
| Reset؛ Rescan | إعادة تعيين؛ إعادة الفحص | |
| Abandon (a transaction) | التخلي؛ متروكة | button: "التخلي عن المعاملة"; chip: متروكة. Never "إلغاء" |
| Disconnect | قطع الاتصال | |
| Hold؛ Release (coins)؛ held | حجز؛ فك الحجز؛ محجوزة | press and hold: "اضغط مطولًا" |
| Lock coins (coin control) | قفل العملات | the user's own lock, not "محجوزة" |
| Lock a username (vote)؛ lock terms | قفل الاسم؛ تثبيت الشروط | |

### Money

| English | Arabic | Note |
|---|---|---|
| balance؛ amount | رصيد (أرصدة)؛ مبلغ (مبالغ) | |
| fee | الرسوم | always "رسوم", not "رسم"; never "تكلفة" or "سعر". Verb agrees: "الرسوم هي…", "تغيّرت الرسوم" |
| network fee؛ Platform fee | رسوم الشبكة؛ رسوم Platform | |
| fee rate | معدل الرسوم | |
| transaction؛ transaction ID | معاملة (معاملات)؛ معرّف المعاملة | |
| payment؛ payment request؛ payment link | دفعة (دفعات)؛ طلب دفع؛ رابط دفع | screen of past payments: المدفوعات |
| recipient؛ address؛ address book | المستلِم؛ عنوان (عناوين)؛ دفتر العناوين | |
| note (user's own)؛ note (a hint) | ملاحظة؛ تنبيه | |
| memo (swap)؛ memo (payment request) | المذكرة؛ رسالة | |
| label | تسمية | |
| change (coins back)؛ change address | الباقي؛ عنوان الباقي | |
| coin / UTXO؛ coin control | عملة (عملات) / UTXO؛ التحكم في العملات | currency is also "العملة"; say "العملة المحلية" for that |
| confirmation؛ confirmed | تأكيد (تأكيدات)؛ مؤكدة | |
| pending؛ unconfirmed | قيد الانتظار؛ غير مؤكدة | |
| locked by InstantSend | مؤمَّنة عبر InstantSend | chip: مؤمَّنة. Never "مقفلة" or "محجوزة" |
| block؛ block height | كتلة (كتل)؛ ارتفاع الكتلة | never "بلوك" |
| spendable؛ available | قابل للإنفاق؛ متاح | |
| on hold | محجوز | |
| exchange rate؛ limit | سعر الصرف؛ الحد | |
| minimum؛ maximum | الحد الأدنى؛ الحد الأقصى | narrow: الأدنى؛ الأقصى |
| expires؛ expired | تنتهي الصلاحية؛ انتهت الصلاحية | |
| refund؛ refunded | ردّ المبلغ؛ تم رد المبلغ | |
| order (gift card)؛ order (swap)؛ order (sorting) | طلب الشراء؛ أمر المبادلة؛ الترتيب | |
| quote | عرض السعر | |
| gift card؛ merchant | بطاقة هدية (بطاقات هدايا)؛ تاجر (تجار) | |
| barcode؛ card number | الرمز الشريطي؛ رقم البطاقة | |
| income؛ expense (tax) | دخل؛ مصروف | |
| transfer in؛ transfer out (tax) | تحويل وارد؛ تحويل صادر | |
| internal (tax) | داخلي | alone; never "تحويل داخلي" |

### Wallet and keys

| English | Arabic | Note |
|---|---|---|
| wallet | محفظة (محافظ) | |
| recovery phrase | عبارة الاسترداد | the 12 or 24 words; never "البذرة" or "كلمات النسخ" |
| extra recovery word | كلمة استرداد إضافية | phone wording of the next row |
| BIP39 passphrase | عبارة مرور BIP39 | never without "BIP39" |
| passphrase | عبارة المرور | unlocks the wallet file |
| password | كلمة المرور | |
| PIN | رمز PIN | not "الرقم السري" or "كلمة السر" |
| biometrics؛ fingerprint؛ face | المصادقة البيومترية؛ بصمة الإصبع؛ التعرف على الوجه | "Face ID", "Touch ID" stay Latin |
| private key؛ public key | المفتاح الخاص؛ المفتاح العام | keyboard key: "مفتاح" with the key's name, e.g. مفتاح Enter |
| extended public key | المفتاح العام الموسّع | |
| viewing key | مفتاح العرض | |
| watch-only wallet | محفظة للمراقبة فقط | chip: للمراقبة فقط |
| hardware wallet | محفظة الأجهزة | |
| backup | نسخة احتياطية | |
| encrypt؛ decrypt | تشفير؛ فك التشفير | |
| auto-lock | القفل التلقائي | |
| derivation path؛ message signature | مسار الاشتقاق؛ توقيع الرسالة | |

### Shielded

| English | Arabic | Note |
|---|---|---|
| Shielded (tile, chip, From/To by itself) | المحمي | masculine, agrees with "الرصيد" |
| Shielded balance؛ your Shielded balance | الرصيد المحمي؛ رصيدك المحمي | |
| Move to Shielded؛ to Shielded | النقل إلى الرصيد المحمي؛ إلى الرصيد المحمي | narrow: إلى المحمي |
| from Shielded؛ in Shielded | من الرصيد المحمي؛ في الرصيد المحمي | narrow: من المحمي |
| Shielded payment؛ address | دفعة محمية؛ عنوان محمي | |
| Shield (button)؛ shielding | نقل إلى المحمي؛ النقل إلى المحمي | with amount: "نقل {amount} إلى المحمي"; progress: جارٍ النقل إلى المحمي… |
| Unshield (button)؛ unshielding | إخراج من المحمي؛ الإخراج من المحمي | with amount: "إخراج {amount} من المحمي"; progress: جارٍ الإخراج من المحمي… |

### Platform

| English | Arabic | Note |
|---|---|---|
| Platform؛ Platform balance | Platform؛ رصيد Platform | |
| identity؛ identity balance | هوية؛ رصيد الهوية | |
| DashPay balance | رصيد DashPay | |
| credits | وحدات Credits | not "أرصدة" |
| Top Up | شحن | "شحن الرصيد" |
| Withdraw؛ withdrawal | سحب؛ عملية السحب | |
| username؛ contested username | اسم المستخدم؛ اسم مستخدم متنازع عليه | contest: منافسة |
| display name | الاسم المعروض | |
| profile؛ profile picture | الملف الشخصي؛ صورة الملف الشخصي | |
| contact؛ contact request | جهة اتصال؛ طلب جهة اتصال | |
| invitation؛ register | دعوة؛ تسجيل | |
| token؛ document؛ contract | توكن (توكنات)؛ مستند؛ عقد البيانات | "عقد" alone reads as "nodes" |

### Sync and CoinJoin

| English | Arabic | Note |
|---|---|---|
| network؛ Mainnet؛ Testnet | الشبكة؛ الشبكة الرئيسية؛ شبكة الاختبار | |
| sync؛ syncing؛ synced | مزامنة؛ جارٍ المزامنة…؛ تمت المزامنة | |
| up to date | محدّث | |
| peer؛ node؛ header | قرين (أقران)؛ عقدة (عُقد)؛ ترويسة (ترويسات) | |
| connection؛ offline | اتصال؛ غير متصل | about the app or network, not the user |
| mix؛ mixing؛ mixed coins | خلط؛ الخلط؛ العملات المخلوطة | |
| rounds؛ denomination؛ session | الجولات؛ الفئة؛ الجلسة | |

### Masternodes and governance

| English | Arabic | Note |
|---|---|---|
| masternode (plural) | ماسترنود (عُقد الماسترنود) | masculine; counted: عقدة ماسترنود واحدة، {count} عقد ماسترنود. Never "العقدة الرئيسية" |
| evonode | عقدة Evonode (عُقد Evonode) | feminine |
| shared masternode؛ share | ماسترنود مشترك؛ حصة (حصص) | |
| standby؛ standby file | احتياطي؛ ملف الاحتياطي | the pre-signed dissolution: معاملة الحل الاحتياطية |
| dissolve؛ dissolution | حلّ | "حلّ الماسترنود المشترك" |
| collateral؛ collateral transaction | الضمان؛ معاملة الضمان | |
| owner key؛ operator key؛ voting key | مفتاح المالك؛ مفتاح المشغّل؛ مفتاح التصويت | |
| payout؛ payout address | الصرف؛ عنوان الصرف | not "عنوان الدفع" (a payment address) |
| operator reward؛ service address | مكافأة المشغّل؛ عنوان الخدمة | |
| registration؛ banned (PoSe) | التسجيل؛ محظور (PoSe) | |
| proposal؛ budget؛ superblock | مقترح (مقترحات)؛ الميزانية؛ الكتلة الفائقة | |
| vote؛ yes / no / abstain | تصويت (أصوات)؛ نعم / لا / امتناع | |
| voting deadline؛ funding؛ quorum | الموعد النهائي للتصويت؛ التمويل؛ النصاب | |

### Settings

| English | Arabic | Note |
|---|---|---|
| appearance؛ light؛ dark | المظهر؛ فاتح؛ داكن | |
| language؛ currency؛ notifications | اللغة؛ العملة؛ الإشعارات | |
| security؛ advanced؛ developer options | الأمان؛ متقدم؛ خيارات المطوّرين | |
| experimental | تجريبي | |
| discreet mode؛ hide balances | وضع إخفاء الأرصدة؛ إخفاء الأرصدة | |
| permission؛ location؛ camera | إذن؛ الموقع؛ الكاميرا | |
| update؛ restart؛ release notes | تحديث؛ إعادة التشغيل؛ ملاحظات الإصدار | |
| diagnostics؛ log | التشخيص؛ السجل (السجلات) | |

## Traps

1. **InstantSend lock:** "مقفلة" reads as frozen money. Write "مؤمَّنة عبر InstantSend".
2. **Unknown is not failed:** "ربما أُرسلت الدفعة. تحقق من النشاط قبل أن تدفع مرة أخرى." Never "فشلت" or "لم تُرسل" unless nothing left the wallet. "may still go through" is "قد تكتمل رغم ذلك", never "ستصل".
3. **Pending:** "قيد الانتظار", not "قيد المعالجة" or "في الطريق" (which promises arrival).
4. **Secrets:** عبارة الاسترداد، عبارة المرور، عبارة مرور BIP39، كلمة المرور، رمز PIN are five things. Never "كلمة السر" for any of them.
5. **"محمي" is Shielded:** "protected by a passphrase or PIN" is "مؤمَّن بـ" + the noun, so it is not read as Shielded.
6. **Irreversible:** "لا يمكن التراجع عن هذا." Not "لا يمكن إلغاؤه", which suggests only the button is missing.
7. **Delete:** never "مسح" for wiping or erasing (it also means scan): "حذف".
8. **Restore, recover, refund:** restoring a wallet is "استعادة"; the words are "عبارة الاسترداد"; getting funds back is "استرداد"; a merchant or fee refund is "ردّ المبلغ".
9. **Fee:** "الرسوم", never "تكلفة" or "سعر" ("سعر" is a market or listing price only). Never "التحويل الداخلي" (the old apps say "النقل الداخلي"): name the move (نقل، شحن، سحب، إخراج من المحمي).
10. **Machine-made official strings:** not "إستقبال" (استلام), "جاري" (جارٍ), "منقي" (تصفية), "كرت هدية" (بطاقة هدية), "الانترنت" (الإنترنت), "غير معروف" for "not for sale", "دعم" for Uphold (keep Uphold).
11. **"فشل" everywhere:** for an action that did not work write "تعذّر…": "تعذّر حفظ الملف."
12. **"رمز" alone:** it can be a PIN, QR code, error code or token. Say which: "رمز PIN", "رمز QR", "رمز الخطأ".
13. **Calques:** not "حدث شيء خاطئ" (حدث خطأ)، "تأكد من أنك" when "تحقق من" will do، "الخاص بك" where the suffix says it ("رصيدك", not "الرصيد الخاص بك"; keep it only after a Latin name: "محفظة Dash الخاصة بك").
