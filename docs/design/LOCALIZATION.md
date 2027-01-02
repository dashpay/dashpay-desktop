# Localization (MP-14)

The renderer's own screens are localized through one typed message catalog. English is the source, and
every shipped language says everything English says: CI fails otherwise. The translations are made in this
repository, by agents, each checked by a second one; there is no Transifex. This is how it works, how to add a string, how a screen is
converted, and what stays English.

## The pieces

- `apps/desktop/src/i18n/en.ts`: the English catalog, composed of one file per screen area under
  `apps/desktop/src/i18n/catalog/` (`catalog/pay.ts` holds the `pay.*` keys).
- `apps/desktop/src/i18n/index.tsx`: the languages this build ships (`LANGUAGES`), the language in use,
  `t`, `useT` and `<html lang dir>`.
- `apps/desktop/src/i18n/locales.ts`: the shipped languages: Spanish, Brazilian Portuguese, German,
  French, Italian, Polish, Russian, Ukrainian, Turkish, Simplified Chinese, Japanese, Korean and Arabic.
- `apps/desktop/src/i18n/locales/`: `<tag>.json`, a language's translations, one key a line;
  `sources.json`, a hash of the English text each key's translations belong to; `same.json`, the texts a
  language writes exactly as English does.
- `apps/desktop/scripts/i18n.mjs`: writes out what needs translating, checks and takes in translations
  ("Translations" below).
- `apps/desktop/src/i18n/core.ts`: placeholders, plurals, rich text and the pseudo-locales.
- `apps/desktop/src/i18n/glossary.md`: what the app's terms mean, and which stay fixed across languages;
  `glossary/<tag>.md`: each language's words for them, its form of address and its traps, taken from the
  official Dash apps' human translations.
- `apps/desktop/src/i18n/converted.test.ts`: the converted paths and the check that keeps them
  converted.

No runtime dependency: placeholders, plurals (`Intl.PluralRules`) and tags take under a hundred lines,
and the typed keys and parameters come from the catalog itself. A library would bring its own message
syntax and a loader.

## The language in use

Settings ▸ General ▸ Language offers System default, then each shipped language named in its own
language. The choice is saved with the other display settings (`UiSettings.language` in dw-app's
`settings.json`; `null` follows the system). The tag grammar dw-app accepts is deliberately narrower
than BCP 47: a 2–3 letter language, then subtags of 1–8 letters or digits, each single-character
subtag (an extension or private-use singleton) followed by a longer subtag, at most 35 bytes. So
`de-u-co-phonebk` and `en-x-wallet` are accepted, `en-u`, `en-x` and private-use-only tags
(`x-wallet`) are not. The grammar is a check of shape, not of the registry: it lets through tags such as
`con` and `nul`, which are reserved file names on Windows. No path is built from a tag today; one that
ever is gets a fixed prefix. A `language` of the wrong
type in a hand-edited file, of any shape or depth, reads as `null` and leaves
the other settings as saved; an IPC write with one is refused. System default takes the system's first
language that is **wholly translated** (`complete` in `locales.ts`, which `locales.test.ts` holds to be
true), by tag and then by language alone in a script that does not conflict (`pt-PT` takes `pt`, `zh-Hans-CN` takes
`zh-Hans`, `zh-Hant-TW` does not), and
English otherwise. Reset options goes back to System default. A saved tag is matched to its
language whatever its case (`EN` shows as English); a saved tag this build does not ship shows as its
own row ("pt-BR (not available, using System default)") until another choice replaces it.

Each language is a chunk of its own (300–900 KB), loaded when it is used: `installLanguage` reads the
language in use before the first render, and `savePrefs` reads a chosen one before the screen changes to it,
three seconds at most. Until its file is read, or if it cannot be, a language's texts are English's.

The language sets `<html lang>` and `dir`, and the locale numbers, dates and fiat are formatted with
(`Backend.locale`): the system's while the language follows the system or is the system's own language
(so `en-GB` keeps its date order; a system language in a conflicting script, `zh-TW` under a chosen
`zh-Hans`, does not count as its own), the chosen language's otherwise. Under System default, numbers
follow the system's formats even when the system's language has no catalog and the text falls back to
English.

The first local currency (prices turned on with no currency saved) comes from the system's region
(`Backend.regionLocale`), never from the UI language; a saved currency always wins. On macOS
and iOS the region is the one set in the system (`device_info`'s `region`): WebKit names the page only
locales it ships, `en-GB` for English in Germany. Elsewhere, and where the system names no country, it is
the one the webview reports (its first language with a region, else its default locale), which can differ
from the system's own setting. The distance unit follows the same region, and so does the country whose gift
cards Stores lists (the US where no seller sells there), until one is chosen in its filters. Currency
names, prices and dates use the display locale.

## Adding a string

Put the English text in the screen area's file under `i18n/catalog/`, with a comment on where it shows when
the key does not say it (translators read it), translate it ("Translations" below), and read it in the
component with `useT`:

```tsx
const t = useT();
<h2>{t("settings.general.display")}</h2>
<p>{t("network.confirmTitle", { network: networkName(to) })}</p>
```

- **Placeholders** are named: `"Switch to {network}?"`. `t` requires exactly the placeholders the
  English text has; numbers are formatted for the locale. A number placeholder uses `Intl.NumberFormat`'s default
  precision, so it is for counts only: an amount goes through the amount formatter (`format/amount.ts`)
  and is passed as the formatted string. Never build a sentence from pieces
  (`"Switch to " + name`): word order differs between languages.
- **Plurals** are an object chosen by a numeric `count` (a string `count` fails `tsc`) through
  `Intl.PluralRules`:
  `peers: { one: "{count} peer", other: "{count} peers" }`, read as `t("shell.status.peers", { count })`.
  English needs `one` and `other`; a translation gives the forms its language has (`few`, `many`, …).
  A key a translation lacks falls back to the English message, whose form is chosen by English's
  rules (a Russian window shows "21 peers", not "21 peer"); the number keeps the language's format.
- **Rich text**: a sentence with a link or bold part is one message with tags,
  `"Read the <link>guide</link> first."`, read with
  `t.rich("…", { link: (text) => <a href={…}>{text}</a> })`. Placeholders of `t.rich` may be elements.
  A tag's renderer and a placeholder's value are read from the values' own properties only; a tag
  without one keeps its text unwrapped.
- A text module that is read outside a component (`NetworkText`, `LockText`) reads `t` in a getter or a
  function, so it is read in the language of the render that reads it. A table becomes
  `messageTable(prefix, keys)`.
- In a right-to-left language each placeholder value that is text or a number is a bidi isolate (U+2068 …
  U+2069); in a left-to-right language only a text value with right-to-left letters or a bidi control is
  (an Arabic or Hebrew username), so English text is unchanged. A value's own isolate controls are
  paired, and each of its paragraphs is isolated on its own, so nothing in it reaches the text after it. An element given to `t.rich` is wrapped in
  `<bdi>` in every language. A message a right-to-left catalog lacks falls back to English and is drawn
  left to right as a whole (U+2066 … U+2069). The isolate characters stay in `aria-label` and `title`
  values; screen readers ignore them, and a test comparing an exact accessible name under `ar-XB` includes
  them. Text that is only data outside a message (a wallet name, `@username`) goes in `<bdi>`. An amount
  (`AmountText`, and the Activity table's amount cell) is a left-to-right isolate, so a debit reads
  "-1.25" in a right-to-left window.

## Translations

### In your pull request

`pnpm test` fails until a new or changed English string is translated into all 13 languages. From `apps/desktop`,
once the English is final and `main` is merged in:

1. `node scripts/i18n.mjs export` writes what is missing to `.i18n/all/01.json`: each text with its comment in the
   catalog, its plural forms, and what a changed one said before. (Only a typo fixed? First
   `node scripts/i18n.mjs keep <key>`.)
2. **Translate:** one Claude Sonnet 5.6 subagent: "In <the repository>/apps/desktop, translate .i18n/all/01.json. It
   says how." It also imports its answer (`node scripts/i18n.mjs import .i18n/all/01.done.json`), which writes the good
   ones and says what is wrong with the rest.
3. **Read again:** another Sonnet 5.6 subagent, which did not translate them: "In <the repository>/apps/desktop, read
   the translations of the keys in .i18n/all/01.json in src/i18n/locales/ against the English and src/i18n/glossary/.
   Fix what is wrong, not what you would say otherwise: write {"<language>": {"<key>": "…"}} to .i18n/fix.json and
   import that file." Always for money, fees, keys, backups, deletion and unknown outcomes; for a label or two, your own
   look is enough.
4. Where the text sits on a button, a tab, a row or a payment screen, run the fit check for its state in the longest
   languages: `DW_LANGS=de,ru,ar` with `languages-fit.spec.ts` (Playwright, in its image).
5. `npx vitest run src/i18n`, then commit `src/i18n/locales/` with the string. The pull request says who translated and
   who read.

A reviewer checks that:

- the English comment says where the text shows, and what `{placeholders}` hold;
- both steps were done by different agents, and money texts keep their warning and their uncertainty ("may have been
  sent" is never "was sent"): read two or three languages you can;
- buttons, screens and settings are called what the app calls them (`glossary/<language>.md`, the locale file);
- a longer language still fits: the state is in `e2e/sweepStates.ts` or `e2e/mobile/routeCases.ts`, and the fit check
  was run. A payment's review or result: `review-locales` too.

### How it works

- `export` drops translations whose English changed (they no longer belong to it) and writes each missing
  text with its comment, its device wordings, its plural forms and, for a changed text, the old translation.
  Up to 100 texts go into files for all languages at once, 25 a file; more, into files per language.
- An answer carries its batch's id: `import` takes it only for the English it was written for, and `export` stops
  while an answer waits to be imported.
- `import` refuses a translation that loses or invents a `{placeholder}`, a tag, a number, a web address, a
  line break or a name (Dash, DashPay, CoinJoin …), lacks one of the language's plural forms, or is still
  English. It also writes the phones' native texts (`catalog/native.ts`): iOS's permission sentences
  (`InfoPlist.strings`) and the page of a too-old web view.
- A text a language really writes as English does ("Status" in German) is answered `{"same": true}` and listed
  in `same.json`; a sentence never is (five words, or four that end with a mark).
- `node scripts/i18n.mjs keep <key>` records an English edit that changes no meaning (a typo): its translations
  stay. Run it before any `export`, which drops them. `node scripts/i18n.mjs check` says what is missing or wrong.
- After a merge or rebase, run `export` again. Both sides' lines of a locale file can be kept: `export` drops a
  key that is there twice.
- Texts about fees, amounts, the recovery phrase, the PIN, backups, deletion or a payment's unknown outcome get
  a second reader who did not translate them.
- On the payment review and its result, no language may take more lines than English (the owner's rule):
  `e2e/mobile/review-locales.spec.ts` and `e2e/review-locales-window.spec.ts` hold every language to it. Shorten the
  wording there ("Comisión" for "Network fee"), never the warning.

`src/i18n/locales.test.ts` (in the required renderer check, `pnpm test`) fails when a shipped language lacks a
key, has one English does not, belongs to an older English text or breaks any rule above, and prints the command
to run. A new language starts with `complete: false` in `locales.ts` and its name in `UNFINISHED` in
`locales.test.ts`: it is held to the rules for what it has, stays a choice in Settings, and is chosen by the
system only once it is `complete`. A finished one never goes back.

Not done yet, of the languages the official apps translate: Traditional Chinese, Dutch, Greek, Indonesian,
Slovak and Persian (each about half to three quarters translated there), and the smaller ones.

## A new screen

Every `.tsx` under `src/` takes its text from the catalog; `converted.test.ts` fails otherwise.

1. Put every user-visible string into the area's `i18n/catalog/<area>.ts`: JSX text, `title`, `aria-label`,
   `placeholder`, `alt`, and the copy props of our components (`label`, `text`, `why`, `confirm`, …), plus the
   text modules the screen renders. A literal that must stay goes in `ALLOWED` in `converted.test.ts` with a
   reason. A module reads its texts in a function or a getter, never while it loads (`atImport.test.ts`).
2. Check it under the pseudo-locales in the fixture build: `?lang=en-XA` brackets, accents and
   lengthens every catalog string by 40%, so text that bypasses the catalog stays plain ASCII and a
   cut-off string loses its closing bracket; `?lang=ar-XB` turns the window right to left. Use logical CSS
   (`margin-inline-start`, `text-align: start`, `inset-inline-end`), never left and right.
3. Call `checkArea` from `e2e/pseudo.ts` for each state the screen shows (`e2e/i18n-<area>.spec.ts`): no
   untranslated text visible under either pseudo-locale, no sideways overflow at 1280×820 and at the 920×600
   minimum, axe clean, light and dark.
4. Add its state to `e2e/sweepStates.ts` (the window) and `e2e/mobile/shotStates.ts` or `routeCases.ts` (the
   phone). `languages-fit.spec.ts` opens each of those in every language, on Chromium and WebKit, and fails on
   text that is cut, runs out of its button or box, breaks inside a word or lies over other text where English
   does not. `DW_LANGS=de,ru` picks languages; `DW_LANG_SHOTS=<dir>` keeps the pictures. Give a longer
   language room (wrap, grow, `min-content`), or a shorter wording that says the same; never cut it.

Documented English changes (copy fixes made on purpose, not by a conversion):

- The abandon confirmation in a transaction's details (`screens/TxDetailSheet.tsx`) now reads
  "Abandon this transaction? Its coins come back to the balance. If it reaches the network anyway, it
  still counts, so sending the same payment again could pay twice." An abandoned payment can still
  reach the network, so sending it again could pay twice; the old text did not say so.
- For an incoming payment, the same confirmation reads "Abandon this transaction? DashPay Desktop stops
  counting it. If it's locked or confirmed anyway, it counts again." Like dash-qt, the engine abandons
  any unconfirmed transaction, incoming too. A recipient spent nothing and sent nothing, so the
  outgoing text's coins and double payment don't apply to them. An abandoned payment that peers relay
  again is still ignored; it counts again only once it gets an InstantSend lock (shown as "InstantSend")
  or a confirmation.
- On Pay ▸ To a contact, with a contact picked and no amount, the hint beside Review reads "Enter an
  amount first." (`pay.incompleteContact`). The contact form has no address field, so the shared "Enter
  an address and an amount first." asked for something the user could not enter. To an address keeps
  that text while both are missing. With an address and no amount it asks for the amount too, and with an
  amount and nobody to pay it reads "Choose a recipient first." (`pay.incompleteRecipient`).

- A maturing reward's confirmations in a transaction's details read "1 confirmation · Available in 99 more
  blocks" (was "1 confirmation, available in 99 more blocks"), its counts are formatted for the locale, and a
  swap's address refusals name an address's beginnings as a list ("bc1…, 1…, 3…"), so no language has to build a
  sentence from pieces.
- Two texts named a screen or button by a name it does not have: "abandon it in Activity" (was History) and
  "Remove unconfirmed transactions" (was Remove Unconfirmed).

### What the checks catch

- `converted.test.ts` reads each `.tsx` file and fails on JSX text, on a string literal in a
  text attribute or copy prop, on a template literal, on both literal branches of `?:`, on a literal
  on either side of `??`, `||`, `&&` or a `+` concatenation, and on a literal handed to `showToast`.
  It does not see text built elsewhere and passed in: a helper's return value (`title={helper()}`), an
  imported constant, or an error-code mapping in a `.ts` module.
- `e2e/pseudo.ts` (`checkArea`, used by `e2e/i18n.spec.ts` and each area's spec) fails on a root that
  is not on the page, and walks the visible text nodes under the toolbar, sidebar, status bar and the page
  or lock screen, and fails on plain Latin text that carries neither pseudo-locale's mark. A node with a
  mark anywhere passes whole, so English interpolated into a translated sentence is not caught, and a
  clipped string still has its closing bracket in the DOM. Accessible names, placeholders, unselected
  options and states the spec does not open (the
  unlock sheet, error and copy states) are not checked.
- The overflow check runs at 1280×820 and 920×600 and fails on sideways scrolling and on an element
  that sticks out of the toolbar, sidebar, status bar, page or lock column, or a pane an
  area's spec adds (a sheet, a dialog).
- axe runs at 1280×820 only, for Settings ▸ General and the lock screen under both pseudo-locales,
  light and dark, and fails on serious and critical violations of the WCAG 2.0/2.1 A and AA and
  best-practice rules.
- Settings' tabs follow the tablist's direction: in a right-to-left window ArrowRight moves to the
  tab drawn on the right, the previous one.

## Not translated

- Text from the network or a company: a node's reject reason, peer and governance text, a proposal's name and URL, a gift
  card company's own reason (quoted beside the app's sentence). An `AppError`'s `message` is shown only for an internal error, in Details beside its code: `api/errorText.ts`
  has the app's words for every code and for the sentences the engine writes, and `errorWords.test.ts` finds new ones.
- Log text, `debug.log`, and the console under Tools.
- A sentence about what an app asks to sign that the app doesn't know: it stays as the engine wrote it. The others are
  known by their English (`dashpay/signText.ts`, `catalog/signing.ts`).
- Data: names, usernames, addresses, transaction ids, paths, currency codes, units, and each language's
  own name in the picker.
- macOS's camera sentence (the desktop's `Info.plist`). The menus, the tray, the file dialogs and the dialogs of a launch
  that cannot go on are translated (`catalog/native.ts`, `shell/texts.rs`), from the second launch on where they come first.

The release notes say the translations are machine-made and that corrections are welcome as pull requests.
