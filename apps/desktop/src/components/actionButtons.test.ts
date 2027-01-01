import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parseSync } from "vite";
import { describe, expect, it } from "vitest";

const SRC_ROOT = dirname(dirname(fileURLToPath(import.meta.url)));

// Link-styled chrome and external openers whose handler is more than the opener call.
// Each entry is one element (`file` + its `data-testid` source, or `@class:` when it has none).
const ALLOWED_LINK_ELEMENTS = new Set([
  "components/shell.tsx\0status-sync",
  "screens/LockScreen.tsx\0lock-forgot",
  "screens/masternodes/StatusItem.tsx\0status-governance",
  "components/history.tsx\0`table-${rowTestId(row)}`",
  "screens/tools/Peers.tsx\0@class:table-open mono",
  "screens/ProtocolAdvisoryBanner.tsx\0protocol-advisory-link",
  "screens/TxDetailSheet.tsx\0tx-detail-explorer",
]);

// plainBlue that is not itself the external-opener call: About's three project links
// and the one in its report,
// the transfer explorer (it clears an error, then opens), and the store-refusal report button.
const ALLOWED_PLAIN_BLUE = new Set([
  "screens/settings/About.tsx\0settings-link-issues",
  "screens/settings/About.tsx\0settings-link-sourceCode",
  "screens/settings/About.tsx\0settings-link-website",
  "screens/settings/About.tsx\0contact-support-issues",
  "components/TransferOutcome.tsx\0explorerTestId",
  "screens/StoreRefusal.tsx\0`${testId}-button-${b.key}`",
]);

// plainRed is the destructive style (iOS DashButton plainRed; UX-SPEC §3.2: the trigger is
// plainRed). Each control is named; the variant is not exempt as a class.
const ALLOWED_PLAIN_RED = new Set([
  "screens/explore/DirectorySettings.tsx\0explore-remove",
  "walletconnect/WalletConnectPage.tsx\0wc-reset-saved-sessions",
  "walletconnect/WalletConnectPage.tsx\0wc-reset-confirm",
  "walletconnect/WalletConnectPage.tsx\0wc-session-disconnect",
  "walletconnect/ProposalSheet.tsx\0wc-proposal-approve",
  "screens/tools/Repair.tsx\0repair-reset-chain",
  "screens/settings/Wallets.tsx\0`${testId}-remove`",
  "screens/settings/Wallets.tsx\0settings-remove-anyway",
  "screens/tools/AddressBook.tsx\0`address-book-delete-${e.address}`",
  "screens/settings/Security.tsx\0settings-wipe",
  "screens/settings/Backups.tsx\0settings-backup-keep-confirm",
  "screens/settings/General.tsx\0settings-reset",
  "screens/pay/Pay.tsx\0pay-clear-all",
  "screens/masternodes/SharedMaintenance.tsx\0sh-dissolve-now",
  "screens/masternodes/SharedMaintenance.tsx\0sh-standby-send-confirm",
  "screens/masternodes/SharedSetup.tsx\0`sh-setup-remove-${i}`",
  "screens/masternodes/tracking.tsx\0`mn-key-remove-${l.role}`",
  "screens/masternodes/tracking.tsx\0mn-remove-key-confirm",
  "screens/masternodes/tracking.tsx\0mn-untrack-submit",
  "screens/masternodes/Shared.tsx\0`sh-unreadable-discard-${s.code}`",
  "screens/masternodes/Shared.tsx\0`sh-unreadable-abandon-${s.code}`",
  "screens/masternodes/Shared.tsx\0sh-unreadable-confirm-discard",
  "screens/masternodes/Shared.tsx\0`${testId}-abandon`",
  "screens/masternodes/Shared.tsx\0sh-close-discard",
  "screens/masternodes/Shared.tsx\0sh-unlock-confirm",
  "screens/masternodes/Shared.tsx\0`sh-spend-back-${spendBack}`",
  "screens/masternodes/Shared.tsx\0sh-way-out-abandon",
  "screens/masternodes/Shared.tsx\0sh-abandon-button",
  "screens/masternodes/InProgress.tsx\0mn-op-discard-confirm",
  "screens/masternodes/RegisterSheet.tsx\0reg-discard-confirm",
  "screens/masternodes/ReleaseSheet.tsx\0mn-release-confirm",
  "screens/masternodes/Rewards.tsx\0mn-withdraw-release",
  "screens/giftCards/OrderPane.tsx\0gift-order-delete-confirm",
  "screens/giftCards/OrderPane.tsx\0gift-order-delete",
  "screens/dashpay/TokensCard.tsx\0token-remove",
  "screens/dashpay/TipAddresses.tsx\0tip-confirm",
  "screens/dashpay/EditProfileSheet.tsx\0edit-profile-remove",
  "screens/TxDetailSheet.tsx\0tx-abandon-confirm",
  "screens/TxDetailSheet.tsx\0tx-abandon",
  "screens/Receive.tsx\0`request-remove-${r.id}`",
  "screens/Receive.tsx\0`request-remove-${read.id}`",
  "screens/StoreRefusal.tsx\0`${testId}-button-${b.key}`",
  "screens/StoreRefusal.tsx\0restore-confirm-confirm",
]);

const OPENER_METHODS = new Set([
  "openProjectLink",
  "openReleasesPage",
  "openReleases",
  "openNotes",
  "openTxInExplorer",
  "dexOpenExplorer",
  "giftCardOpenTerms",
  "giftCardOpenLink",
]);

const TEXT_VARIANTS = new Set(["plainBlue", "plainRed", "plainWhite", "link"]);

interface JsxTag {
  name: string;
  line: number;
  attrs: Map<string, string>;
}

interface AllowHits {
  link: Set<string>;
  blue: Set<string>;
  red: Set<string>;
}

/** Collect CSS class names across all renderer stylesheets styled as bare transparent link text
 *  (transparent/none background without a visible border, combined with link-blue colour or
 *  underlined text). */
function findLinkClasses(stylesheets: string[]): Set<string> {
  const propsByClass = new Map<string, { transparentBg: boolean; linkBlue: boolean; underlined: boolean; hasBorder: boolean }>();
  for (const css of stylesheets) {
    const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
    for (const match of stripped.matchAll(/([^{}]+)\{([^{}]+)\}/g)) {
      const [, selectors, body] = match;
      let transparentBg = false;
      let linkBlue = false;
      let underlined = false;
      let hasBorder = false;
      for (const rawDecl of body.split(";")) {
        const colon = rawDecl.indexOf(":");
        if (colon === -1) continue;
        const prop = rawDecl.slice(0, colon).trim().toLowerCase();
        const val = rawDecl.slice(colon + 1).trim();
        if ((prop === "background" || prop === "background-color") && /^(?:transparent|none)\b/i.test(val)) {
          transparentBg = true;
        } else if (prop === "color" && /var\(--dw-role-text-link\)/.test(val)) {
          linkBlue = true;
        } else if ((prop === "text-decoration" || prop === "text-decoration-line") && /\bunderline\b/i.test(val)) {
          underlined = true;
        } else if (prop === "border" && !/^(?:0|0px|none)\b/i.test(val)) {
          hasBorder = true;
        }
      }
      if (!transparentBg && !linkBlue && !underlined && !hasBorder) continue;
      for (const sel of selectors.split(",")) {
        const trimmed = sel.trim();
        // Match standalone class rules (e.g. `.foo` or `button.foo`), skipping pseudo-states,
        // combinators, and modifier compounds like `.gift-preset-btn.is-selected`.
        const single = trimmed.match(/^(?:[a-z][a-z0-9-]*)?\.([a-zA-Z_-][a-zA-Z0-9_-]*)$/);
        if (!single) continue;
        const cls = single[1];
        const entry = propsByClass.get(cls) ?? { transparentBg: false, linkBlue: false, underlined: false, hasBorder: false };
        if (transparentBg) entry.transparentBg = true;
        if (linkBlue) entry.linkBlue = true;
        if (underlined) entry.underlined = true;
        if (hasBorder) entry.hasBorder = true;
        propsByClass.set(cls, entry);
      }
    }
  }
  const classes = new Set<string>(["link", "text-link"]);
  for (const [cls, props] of propsByClass) {
    if (props.transparentBg && !props.hasBorder && (props.linkBlue || props.underlined)) classes.add(cls);
  }
  return classes;
}

function lineOf(src: string, offset: number): number {
  let line = 1;
  for (let i = 0; i < offset && i < src.length; i++) {
    if (src.charCodeAt(i) === 10) line++;
  }
  return line;
}

type AstNode = {
  type?: string;
  start?: number;
  end?: number;
  name?: { type?: string; name?: string } | string;
  value?: AstNode | string | null;
  expression?: AstNode;
  argument?: AstNode | null;
  operator?: string;
  computed?: boolean;
  object?: AstNode;
  property?: AstNode;
  callee?: AstNode;
  body?: AstNode | AstNode[];
  init?: AstNode | null;
  declarations?: AstNode[];
  attributes?: AstNode[];
  [key: string]: unknown;
};

/** Parse TSX via Vite's Oxc parser and collect JSX opening elements with their attributes. */
function scanJsxTags(file: string, src: string): JsxTag[] {
  const parsed = parseSync(file, src, { lang: "tsx" });
  if (parsed.errors.length > 0) {
    throw new Error(`Failed to parse ${file}: ${parsed.errors[0].message}`);
  }
  const tags: JsxTag[] = [];
  const walk = (node: unknown) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const item of node) walk(item);
      return;
    }
    const n = node as AstNode;
    if (n.type === "JSXOpeningElement" && n.name && typeof n.name === "object" && n.name.type === "JSXIdentifier") {
      const tagName = n.name.name;
      if (typeof tagName === "string") {
        const attrs = new Map<string, string>();
        for (const attr of n.attributes ?? []) {
          if (attr.type !== "JSXAttribute" || !attr.name || typeof attr.name !== "object" || typeof attr.name.name !== "string") continue;
          const attrName = attr.name.name;
          if (!attr.value) {
            attrs.set(attrName, "true");
          } else if (typeof attr.value === "object" && attr.value.type === "Literal" && typeof attr.value.value === "string") {
            attrs.set(attrName, attr.value.value);
          } else if (typeof attr.value === "object" && attr.value.type === "JSXExpressionContainer" && attr.value.expression) {
            const expr = attr.value.expression;
            if (typeof expr.start === "number" && typeof expr.end === "number") {
              attrs.set(attrName, src.slice(expr.start, expr.end).trim());
            }
          }
        }
        tags.push({ name: tagName, line: lineOf(src, n.start ?? 0), attrs });
      }
    }
    for (const k in n) {
      if (k === "type" || k === "start" || k === "end" || k === "loc") continue;
      const v = n[k];
      if (v && typeof v === "object") walk(v);
    }
  };
  walk(parsed.program);
  return tags;
}

function parseExpression(src: string): AstNode | null {
  const parsed = parseSync("expr.tsx", `const __expr = (${src});\n`, { lang: "tsx" });
  if (parsed.errors.length > 0) return null;
  const program = parsed.program as unknown as AstNode;
  const stmt = (program.body as AstNode[] | undefined)?.[0];
  const init = stmt?.declarations?.[0]?.init;
  return init ?? null;
}

function memberName(callee: AstNode | undefined): string | null {
  if (!callee || callee.type !== "MemberExpression" || callee.computed) return null;
  const prop = callee.property;
  return prop?.type === "Identifier" && typeof prop.name === "string" ? prop.name : null;
}

/** The handler's action call: an arrow whose body is that call, optionally `void` and `.catch` / `.finally`. */
function actionCall(node: AstNode | null | undefined): AstNode | null {
  while (node && (node.type === "ParenthesizedExpression" || node.type === "ChainExpression")) node = node.expression;
  if (!node) return null;
  if (node.type === "ArrowFunctionExpression") {
    let body = node.body as AstNode | undefined;
    if (body?.type === "BlockStatement") {
      const stmts = (body.body as AstNode[] | undefined) ?? [];
      if (stmts.length !== 1) return null;
      const stmt = stmts[0];
      if (stmt?.type === "ExpressionStatement") body = stmt.expression;
      else if (stmt?.type === "ReturnStatement") body = stmt.argument ?? undefined;
      else return null;
    }
    return actionCall(body);
  }
  if (node.type === "UnaryExpression" && node.operator === "void") return actionCall(node.argument);
  if (node.type === "CallExpression") {
    const prop = memberName(node.callee);
    if (prop === "catch" || prop === "finally") return actionCall(node.callee?.object);
    return node;
  }
  return null;
}

/** True only when the handler's action is a call of one opener, not when the name appears somewhere in the text. */
function isExactExternalOpener(onClick: string): boolean {
  const call = actionCall(parseExpression(onClick));
  if (!call || call.type !== "CallExpression") return false;
  const callee = call.callee;
  const prop = memberName(callee);
  if (prop && OPENER_METHODS.has(prop)) return true;
  if (prop === "report" && callee?.object?.type === "Identifier" && callee.object.name === "actions") return true;
  return callee?.type === "Identifier" && typeof callee.name === "string" && OPENER_METHODS.has(callee.name);
}

function stringLiterals(node: unknown, out: Set<string>) {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) stringLiterals(item, out);
    return;
  }
  const n = node as AstNode;
  if ((n.type === "Literal" || n.type === "StringLiteral") && typeof n.value === "string" && TEXT_VARIANTS.has(n.value)) out.add(n.value);
  for (const k in n) {
    if (k === "type" || k === "start" || k === "end" || k === "loc") continue;
    const v = n[k];
    if (v && typeof v === "object") stringLiterals(v, out);
  }
}

function variantNames(raw: string): Set<string> {
  if (TEXT_VARIANTS.has(raw)) return new Set([raw]);
  const names = new Set<string>();
  const expr = parseExpression(raw);
  if (expr) stringLiterals(expr, names);
  return names;
}

function elementKey(file: string, attrs: Map<string, string>): string {
  if (attrs.has("data-testid")) return `${file}\0${attrs.get("data-testid")}`;
  if (attrs.has("className")) return `${file}\0@class:${attrs.get("className")}`;
  return `${file}\0@untagged`;
}

function hasClassToken(className: string, cls: string): boolean {
  return new RegExp(`(?<![a-zA-Z0-9_-])${cls}(?![a-zA-Z0-9_-])`).test(className);
}

function findOffenders(file: string, src: string, linkClasses: Set<string>, hits?: AllowHits): string[] {
  const offenders: string[] = [];
  for (const tag of scanJsxTags(file, src)) {
    const { name, line, attrs } = tag;
    const key = elementKey(file, attrs);
    const id = attrs.has("data-testid") ? ` (${attrs.get("data-testid")})` : "";
    if (name === "a") {
      const href = (attrs.get("href") ?? "").trim();
      const hasExternalHref = /^https?:\/\//i.test(href);
      const hasClick = attrs.has("onClick");
      if (!href || href === "#" || /^javascript:/i.test(href) || (hasClick && !hasExternalHref)) {
        offenders.push(`${file}:${line} <a> performs an action without an external href; use DashButton`);
      }
      continue;
    }

    const names = variantNames(attrs.get("variant") ?? "");
    if (names.has("link")) {
      offenders.push(`${file}:${line} <${name} variant="link">${id} uses link variant for an action; use DashButton`);
      continue;
    }

    // ActionOnPhone (components/adaptive.tsx) is the same DashButton in a window.
    if (name === "DashButton" || name === "ActionOnPhone") {
      const onClick = attrs.get("onClick") ?? "";
      const exactOpener = onClick !== "" && isExactExternalOpener(onClick);
      if (names.has("plainBlue") && !(exactOpener || ALLOWED_PLAIN_BLUE.has(key))) {
        offenders.push(`${file}:${line} <DashButton variant="plainBlue">${id} performs an in-app action; use filledBlue, tintedBlue, tintedGray, or tintedWhite`);
      } else if (names.has("plainBlue") && ALLOWED_PLAIN_BLUE.has(key)) {
        hits?.blue.add(key);
      }
      if (names.has("plainWhite")) {
        offenders.push(`${file}:${line} <DashButton variant="plainWhite">${id} is bare text for an in-app action; use tintedWhite on a hero, or another button surface`);
      }
      if (names.has("plainRed")) {
        if (!ALLOWED_PLAIN_RED.has(key)) {
          offenders.push(`${file}:${line} <DashButton variant="plainRed">${id} is not a named destructive control`);
        } else {
          hits?.red.add(key);
        }
      }
      continue;
    }

    const onClick = attrs.get("onClick") ?? "";
    if (!onClick || isExactExternalOpener(onClick)) continue;

    if (attrs.get("role") === "link") {
      offenders.push(`${file}:${line} <${name} role="link">${id} performs an in-app action; use DashButton`);
      continue;
    }

    const className = attrs.get("className") ?? "";
    for (const cls of linkClasses) {
      if (!hasClassToken(className, cls)) continue;
      if (ALLOWED_LINK_ELEMENTS.has(key)) hits?.link.add(key);
      else offenders.push(`${file}:${line} <${name} className="...${cls}...">${id} uses link styling for an in-app action; use DashButton`);
      break;
    }
  }
  return offenders;
}

function walkFiles(dir: string, predicate: (name: string) => boolean): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walkFiles(full, predicate));
    else if (predicate(entry.name)) out.push(full);
  }
  return out;
}

function missing(allowed: Set<string>, seen: Set<string>): string[] {
  return [...allowed].filter((key) => !seen.has(key));
}

describe("action buttons must not use bare link styling", () => {
  const cssFiles = walkFiles(SRC_ROOT, (name) => name.endsWith(".css") && name !== "tokens.generated.css");
  const stylesheets = cssFiles.map((f) => readFileSync(f, "utf8"));
  const linkClasses = findLinkClasses(stylesheets);

  it("catches in-app action handlers on link-styled elements", () => {
    const bad = `
      export function Sample() {
        return (
          <>
            <label>The file's full path</label>
            <a onClick={() => doThing()}>Click me</a>
            <a href="#" onClick={() => doThing()}>Hash action</a>
            <DashButton variant="plainBlue" data-testid="bad-action" onClick={() => doThing()}>Do it</DashButton>
            <DashButton variant={ok ? "filledBlue" : "plainBlue"} onClick={() => doThing()}>Conditional</DashButton>
            <DashButton
              variant="plainBlue"
              // comment between props must not hide this tag
              data-testid="bad-commented"
              onClick={() => doThing()}
            >
              Commented
            </DashButton>
            <CustomButton variant="link" onClick={() => doThing()}>Link variant</CustomButton>
            <button type="button" className="text-link" onClick={() => doThing()}>Text link</button>
            <button type="button" className="link" onClick={() => doThing()}>Bare link</button>
            <button type="button" className="protocol-advisory-link" data-testid="bad-link" onClick={() => doThing()}>Details</button>
            <span role="link" onClick={() => doThing()}>Role link</span>
          </>
        );
      }
    `;
    const found = findOffenders("screens/Sample.tsx", bad, linkClasses);
    expect(found).toHaveLength(10);
  });

  it("detects transparent underlined button classes from any stylesheet", () => {
    const customLinkClasses = findLinkClasses([
      `.hero-note-link { background: transparent; border: 0; color: inherit; text-decoration: underline; }`,
    ]);
    const bad = `
      export function Sample() {
        return <button type="button" className="hero-note-link" onClick={() => openSheet()}>What can I do?</button>;
      }
    `;
    expect(findOffenders("screens/Sample.tsx", bad, customLinkClasses)).toHaveLength(1);
  });

  it("allows real buttons and an opener call that is the whole handler", () => {
    const good = `
      export function Sample() {
        return (
          <>
            <a href="https://www.dash.org">Dash</a>
            <DashButton variant="filledBlue" onClick={() => doThing()}>Primary</DashButton>
            <DashButton variant="tintedBlue" onClick={() => doThing()}>Secondary</DashButton>
            <DashButton variant="tintedGray" onClick={() => doThing()}>Cancel</DashButton>
            <DashButton variant="tintedWhite" onClick={() => doThing()}>On dark surface</DashButton>
            <DashButton variant="plainBlue" onClick={() => void backend.openProjectLink("issues")}>Report a problem</DashButton>
            <DashButton variant="plainBlue" onClick={() => void backend.giftCardOpenTerms()}>Terms</DashButton>
            <DashButton variant="plainBlue" onClick={() => void backend.dexOpenExplorer(url)}>Explorer</DashButton>
            <button type="button" className="protocol-advisory-link" onClick={() => void backend.openReleasesPage()}>Download update</button>
          </>
        );
      }
    `;
    expect(findOffenders("screens/Sample.tsx", good, linkClasses)).toEqual([]);
  });

  it("names exact elements and does not treat an opener name elsewhere in onClick as the action", () => {
    const buried = `
      export function Sample() {
        return (
          <>
            <DashButton variant="plainBlue" data-testid="buried" onClick={() => { doThing(); void backend.openProjectLink("issues"); }}>Buried</DashButton>
            <DashButton variant="plainBlue" data-testid="settings-link-evil" onClick={() => onOpen("evil")}>Evil</DashButton>
            <button type="button" className="status-button" data-testid="status-new" onClick={() => onUnlock()}>New</button>
            <DashButton variant="plainWhite" data-testid="lock-forgot" onClick={() => onForgot()}>Forgot</DashButton>
            <DashButton variant="plainRed" data-testid="settings-wipe" onClick={() => wipe()}>Wipe</DashButton>
          </>
        );
      }
    `;
    expect(findOffenders("screens/Sample.tsx", buried, linkClasses)).toHaveLength(5);

    const about = `export function Sample() {
      return <DashButton variant="plainBlue" data-testid="settings-link-issues" onClick={() => onOpen(link)}>Issues</DashButton>;
    }`;
    expect(findOffenders("screens/settings/About.tsx", about, linkClasses)).toEqual([]);
    const evilAbout = `export function Sample() {
      return <DashButton variant="plainBlue" data-testid="settings-link-anything" onClick={() => onOpen(link)}>Anything</DashButton>;
    }`;
    expect(findOffenders("screens/settings/About.tsx", evilAbout, linkClasses)).toHaveLength(1);

    const sync = `export function Sample() {
      return <button type="button" className="status-button" data-testid="status-sync" onClick={onSync}>Synced</button>;
    }`;
    expect(findOffenders("components/shell.tsx", sync, linkClasses)).toEqual([]);

    const red = `export function Sample() {
      return <DashButton variant="plainRed" data-testid="settings-wipe" onClick={() => setSheet("wipe")}>Wipe</DashButton>;
    }`;
    expect(findOffenders("screens/settings/Security.tsx", red, linkClasses)).toEqual([]);
    expect(findOffenders("screens/Other.tsx", red, linkClasses)).toHaveLength(1);
  });

  it("finds no bare link-styled action handlers in the renderer and keeps the allowlist fresh", () => {
    const hits: AllowHits = { link: new Set(), blue: new Set(), red: new Set() };
    const offenders: string[] = [];
    for (const full of walkFiles(SRC_ROOT, (name) => name.endsWith(".tsx") && !name.endsWith(".test.tsx"))) {
      const rel = relative(SRC_ROOT, full).replace(/\\/g, "/");
      const src = readFileSync(full, "utf8");
      offenders.push(...findOffenders(rel, src, linkClasses, hits));
    }
    expect(offenders).toEqual([]);
    expect(missing(ALLOWED_LINK_ELEMENTS, hits.link)).toEqual([]);
    expect(missing(ALLOWED_PLAIN_BLUE, hits.blue)).toEqual([]);
    expect(missing(ALLOWED_PLAIN_RED, hits.red)).toEqual([]);
  }, 30_000);

  it("retires the plainWhite button variant from button.tsx and app.css", () => {
    const buttonTsx = readFileSync(join(SRC_ROOT, "components/button.tsx"), "utf8");
    const appCss = readFileSync(join(SRC_ROOT, "styles/app.css"), "utf8");
    expect(buttonTsx).not.toContain("plainWhite");
    expect(appCss).not.toContain("dash-button-plainWhite");
  });
});
