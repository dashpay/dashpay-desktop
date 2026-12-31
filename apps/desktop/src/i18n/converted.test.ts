// Keeps every screen in the catalog (MP-14): no `.tsx` file may show text that bypasses the catalog: JSX text, or a literal in
// an attribute that is read or shown (`title`, `aria-label`, `placeholder`, …). Nor may it build a
// sentence from fragments: a copy button named from a noun, or a message given another message as a
// value, where a translator cannot control case, inflection or word order.

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { parseSync, Visitor } from "vite";
import { describe, expect, it } from "vitest";

/** Every `.tsx` under src/, the fixture backend's apart. */
export const CONVERTED = readdirSync(resolve(import.meta.dirname, ".."), { recursive: true, encoding: "utf8" })
  .filter((f) => f.endsWith(".tsx") && !f.startsWith("fixture/") && !f.startsWith("i18n/"))
  .sort();

/** Text that may stay literal: `file: [text, …]`. Keep it short and say why. */
const ALLOWED: Record<string, string[]> = {
  // URLs and the wallet file extension are data, including when used as a tooltip.
  "format/explorer.ts": ["https://insight.dash.org/insight/tx/", "https://insight.testnet.networks.dash.org/insight/tx/"],
  "format/walletName.ts": [".dash"],
  // The brand, the wordmark's name in every language (glossary).
  "components/basics.tsx": ["Dash"],
  // Units and currency codes, and the arrow between two of them.
  "dex/link.ts": ["DASH", "DASH →"],
  "screens/dex/DexPage.tsx": ["DASH", "DASH →", "— DASH"],
  "screens/giftCards/PurchasePane.tsx": ["USD"],
  // The Open URI field's placeholder: the dash: scheme, typed as is in every language.
  "screens/ShellDialogs.tsx": ["dash:"],
  // The URL fields' placeholder: the https:// scheme, typed as is in every language.
  "screens/dashpay/EditProfileSheet.tsx": ["https://"],
  "screens/masternodes/CreateProposalSheet.tsx": ["https://"],
};

/** Screens whose copy buttons still take their spoken name from a noun ("Copy {label}"): each language writes that
 * message so any noun fits it. A new copy button says its whole name with `action`. */
const COPY_BY_NOUN = ["screens/dashpay/TipAddresses.tsx", "screens/dashpay/TokensCard.tsx", "screens/giftCards/OrderPane.tsx", "screens/giftCards/RedeemCard.tsx", "screens/masternodes/KeysSheet.tsx"];

/** Messages that take another message as a value on purpose: `file: [the value's key, …]`. Say why. */
const ALLOWED_FRAGMENTS: Record<string, string[]> = {
  // A choice's note and its vote count, set side by side with "·": no sentence around them.
  "screens/masternodes/NameVoteSheet.tsx": ["masternodes.names.sheet.choiceNote.…"],
  // Two facts side by side, the same way: a wait and the tries left, a kind and its session, a type and who runs it.
  "components/PinPad.tsx": ["lock.pin.triesLeft"],
  "screens/masternodes/Shared.tsx": ["….kind.…"],
  "screens/masternodes/RegisterSheet.tsx": ["….review.runSelf | ….review.runHosted"],
  // A name set off by its place in the sentence (after a colon, in brackets or quotes, or before one).
  "screens/HomeShortcuts.tsx": ["home.shortcuts.backupTile"],
  "screens/pay/Pay.tsx": ["pay.contact.from.title"],
  "screens/dashpay/TipAddresses.tsx": ["dashpay.tips.…"],
  "screens/masternodes/SharedSetup.tsx": ["….label"],
  // A label and its value (`common.labelled`).
  "screens/masternodes/WithdrawAllSheet.tsx": ["….row.refused"],
  // A company's name.
  "screens/giftCards/AccountForms.tsx": ["giftCards.piggyName"],
  "screens/TxDetailSheet.tsx": ["activity.detail.priceSources.…"],
};

/** Attributes whose value a user reads or hears. Props of our components that carry copy too. */
const TEXT_ATTRIBUTES = new Set(["title", "aria-label", "aria-description", "aria-placeholder", "aria-roledescription", "placeholder", "alt", "label", "text", "why", "confirm", "message", "submitLabel"]);

/** Functions whose arguments a user reads: a toast's text. */
const TEXT_CALLS = new Set(["showToast", "showShellToast"]);

const src = resolve(import.meta.dirname, "..");
const LETTER = /\p{L}/u;

function files(path: string): string[] {
  const full = join(src, path);
  if (!statSync(full).isDirectory()) return [full];
  return readdirSync(full, { recursive: true, encoding: "utf8" })
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => join(full, f));
}

interface Node {
  type: string;
  start: number;
  [k: string]: unknown;
}

interface Module {
  file: string;
  source: string;
  values: Map<string, Node | null>;
  imports: Map<string, { from: string; name: string }>;
  exports: Map<string, string>;
  reexports: Map<string, { from: string; name: string }>;
  exportAll: string[];
}

interface Scope {
  parent?: Scope;
  bindings: Map<string, Node | null>;
}

function bindPattern(pattern: Node | null | undefined, bindings: Map<string, Node | null>) {
  if (!pattern) return;
  switch (pattern.type) {
    case "Identifier":
      bindings.set(pattern.name as string, null);
      break;
    case "RestElement":
      bindPattern(pattern.argument as Node, bindings);
      break;
    case "AssignmentPattern":
      bindPattern(pattern.left as Node, bindings);
      break;
    case "ObjectPattern":
      for (const prop of pattern.properties as Node[]) {
        bindPattern((prop.type === "RestElement" ? prop.argument : prop.value) as Node, bindings);
      }
      break;
    case "ArrayPattern":
      for (const el of pattern.elements as (Node | null)[]) bindPattern(el, bindings);
      break;
  }
}

function collectDeclarations(statements: Node[], bindings: Map<string, Node | null>) {
  for (const statement of statements) {
    const declaration = statement.type === "ExportNamedDeclaration" ? statement.declaration as Node | null : statement;
    if (declaration?.type === "VariableDeclaration") {
      for (const binding of declaration.declarations as Node[]) {
        const id = binding.id as Node;
        if (id.type === "Identifier") bindings.set(id.name as string, (binding.init as Node | null) ?? null);
        else bindPattern(id, bindings);
      }
    } else if (declaration?.type === "FunctionDeclaration" && declaration.id) {
      bindings.set((declaration.id as Node).name as string, declaration);
    } else if (declaration?.type === "ClassDeclaration" && declaration.id) {
      bindings.set((declaration.id as Node).name as string, null);
    }
  }
}

function childScope(parent: Scope | undefined, fill: (bindings: Map<string, Node | null>) => void): Scope {
  const bindings = new Map<string, Node | null>();
  fill(bindings);
  return { parent, bindings };
}

function blockScope(parent: Scope | undefined, statements: Node[]): Scope {
  return childScope(parent, (bindings) => collectDeclarations(statements, bindings));
}

function fnScope(parent: Scope | undefined, fn: Node): Scope {
  return childScope(parent, (bindings) => {
    if (fn.type === "FunctionExpression" && fn.id) bindings.set((fn.id as Node).name as string, fn);
    for (const param of fn.params as Node[]) bindPattern(param, bindings);
  });
}

function exportName(node: Node): string | undefined {
  return node.type === "Identifier" ? node.name as string : node.type === "Literal" && typeof node.value === "string" ? node.value : undefined;
}

function parseModule(file: string, source: string) {
  const { program, errors } = parseSync(file, source, { lang: file.endsWith(".tsx") ? "tsx" : "ts" });
  if (errors.length) throw new Error(`${file}: ${errors[0].message}`);
  const body = program.body as unknown as Node[];
  const module: Module = {
    file,
    source,
    values: new Map(),
    imports: new Map(),
    exports: new Map(),
    reexports: new Map(),
    exportAll: [],
  };
  collectDeclarations(body, module.values);
  for (const statement of body) {
    if (statement.type === "ExportNamedDeclaration" && statement.exportKind !== "type") {
      const declaration = statement.declaration as Node | null;
      if (declaration?.type === "VariableDeclaration") {
        for (const binding of declaration.declarations as Node[]) {
          const id = binding.id as Node;
          if (id.type === "Identifier") module.exports.set(id.name as string, id.name as string);
        }
      } else if (declaration?.type === "FunctionDeclaration" && declaration.id) {
        const name = (declaration.id as Node).name as string;
        module.exports.set(name, name);
      } else if (statement.specifiers) {
        const from = (statement.source as Node | null)?.value as string | undefined;
        if (from && !from.startsWith(".")) continue;
        for (const specifier of statement.specifiers as Node[]) {
          if (specifier.type !== "ExportSpecifier" || specifier.exportKind === "type") continue;
          const local = exportName(specifier.local as Node);
          const exported = exportName(specifier.exported as Node);
          if (!local || !exported) continue;
          if (from) module.reexports.set(exported, { from, name: local });
          else module.exports.set(exported, local);
        }
      }
    } else if (statement.type === "ExportAllDeclaration" && statement.exportKind !== "type") {
      const from = (statement.source as Node).value as string;
      if (!from.startsWith(".")) continue;
      if (!statement.exported) module.exportAll.push(from);
    } else if (statement.type === "ExportDefaultDeclaration") {
      const declaration = statement.declaration as Node;
      if (declaration.type === "Identifier") {
        module.exports.set("default", declaration.name as string);
      } else if (declaration.type === "FunctionDeclaration" && declaration.id) {
        const name = (declaration.id as Node).name as string;
        module.values.set(name, declaration);
        module.exports.set("default", name);
      } else {
        module.values.set("default", declaration);
        module.exports.set("default", "default");
      }
    } else if (statement.type === "ImportDeclaration" && statement.importKind !== "type") {
      const from = (statement.source as Node).value as string;
      if (!from.startsWith(".")) continue;
      for (const specifier of statement.specifiers as Node[]) {
        if (specifier.type === "ImportSpecifier" && specifier.importKind !== "type") {
          const imported = exportName(specifier.imported as Node);
          if (imported) module.imports.set((specifier.local as Node).name as string, { from, name: imported });
        } else if (specifier.type === "ImportDefaultSpecifier") {
          module.imports.set((specifier.local as Node).name as string, { from, name: "default" });
        }
      }
    }
  }
  return { program, module };
}

function returnValues(statement: Node, scope: Scope): { node: Node; scope: Scope }[] {
  switch (statement.type) {
    case "ReturnStatement":
      return statement.argument ? [{ node: statement.argument as Node, scope }] : [];
    case "BlockStatement": {
      const inner = blockScope(scope, statement.body as Node[]);
      return (statement.body as Node[]).flatMap((s) => returnValues(s, inner));
    }
    case "IfStatement":
      return [statement.consequent, statement.alternate]
        .flatMap((branch) => branch ? returnValues(branch as Node, scope) : []);
    case "SwitchStatement": {
      const statements = (statement.cases as Node[]).flatMap((branch) => branch.consequent as Node[]);
      const inner = blockScope(scope, statements);
      return statements.flatMap((s) => returnValues(s, inner));
    }
    case "TryStatement": {
      const handler = statement.handler as Node | null;
      const catchScope = handler ? childScope(scope, (b) => bindPattern(handler.param as Node | null, b)) : scope;
      return [
        ...returnValues(statement.block as Node, scope),
        ...(handler?.body ? returnValues(handler.body as Node, catchScope) : []),
        ...(statement.finalizer ? returnValues(statement.finalizer as Node, scope) : []),
      ];
    }
    case "ForStatement":
    case "ForInStatement":
    case "ForOfStatement": {
      const init = (statement.init ?? statement.left) as Node | null | undefined;
      const inner = init?.type === "VariableDeclaration" ? blockScope(scope, [init]) : scope;
      return returnValues(statement.body as Node, inner);
    }
    case "WhileStatement":
    case "DoWhileStatement":
    case "LabeledStatement":
      return returnValues(statement.body as Node, scope);
    default:
      return [];
  }
}

function unwrap(node: Node): Node {
  return ["TSAsExpression", "TSSatisfiesExpression", "TSNonNullExpression", "ParenthesizedExpression"].includes(node.type)
    ? unwrap(node.expression as Node) : node;
}

/** Hard-coded strings used as screen copy, including values imported from .ts modules. */
export function hardCoded(file: string, source: string, load = (path: string) => existsSync(path) ? readFileSync(path, "utf8") : undefined): string[] {
  const { program, module } = parseModule(file, source);
  const modules = new Map<string, Module | undefined>();
  const moduleScopes = new Map<Module, Scope>();
  const rootScope = (mod: Module): Scope => {
    let scope = moduleScopes.get(mod);
    if (!scope) {
      scope = { bindings: mod.values };
      moduleScopes.set(mod, scope);
    }
    return scope;
  };
  const loadModule = (fromFile: string, specifier: string): Module | undefined => {
    const target = resolve(dirname(fromFile), specifier);
    const candidates = target.endsWith(".ts") ? [target] : [target.replace(/\.js$/, "") + ".ts", join(target, "index.ts")];
    for (const path of candidates) {
      if (!modules.has(path)) {
        const imported = load(path);
        modules.set(path, imported === undefined ? undefined : parseModule(path, imported).module);
      }
      const imported = modules.get(path);
      if (imported) return imported;
    }
  };
  const found: { origin: Module; at: number; text: string }[] = [];
  const visited = new Set<Node>();
  const add = (origin: Module, at: number, text: string) => {
    const trimmed = text.replace(/\s+/g, " ").trim();
    if (LETTER.test(trimmed)) found.push({ origin, at: at + text.search(/\S/), text: trimmed });
  };
  const resolveImport = (
    origin: Module,
    entry: { from: string; name: string },
    seen: Set<string>,
  ): { origin: Module; value: Node; scope: Scope } | undefined => {
    const target = loadModule(origin.file, entry.from);
    return target ? resolveExport(target, entry.name, seen) : undefined;
  };
  const resolveExport = (
    origin: Module,
    name: string,
    seen = new Set<string>(),
  ): { origin: Module; value: Node; scope: Scope } | undefined => {
    const key = `${origin.file}\0${name}`;
    if (seen.has(key)) return;
    seen.add(key);
    const localName = origin.exports.get(name);
    if (localName !== undefined) {
      if (origin.values.has(localName)) {
        const value = origin.values.get(localName);
        return value ? { origin, value: unwrap(value), scope: rootScope(origin) } : undefined;
      }
      const imported = origin.imports.get(localName);
      if (imported) return resolveImport(origin, imported, seen);
    }
    const reexport = origin.reexports.get(name);
    if (reexport) return resolveImport(origin, reexport, seen);
    if (name !== "default") {
      for (const from of origin.exportAll) {
        const target = loadModule(origin.file, from);
        const resolved = target ? resolveExport(target, name, seen) : undefined;
        if (resolved) return resolved;
      }
    }
  };
  const binding = (
    origin: Module,
    e: Node,
    scope: Scope,
  ): { origin: Module; value: Node; scope: Scope } | undefined => {
    if (e.type !== "Identifier") return;
    const name = e.name as string;
    for (let current: Scope | undefined = scope; current; current = current.parent) {
      if (current.bindings.has(name)) {
        const value = current.bindings.get(name);
        return value ? { origin, value: unwrap(value), scope: current } : undefined;
      }
    }
    const entry = origin.imports.get(name);
    return entry ? resolveImport(origin, entry, new Set()) : undefined;
  };
  const resolveExpr = (
    origin: Module,
    raw: Node,
    scope: Scope,
    seen = new Set<Node>(),
  ): { origin: Module; value: Node; scope: Scope } | undefined => {
    const e = unwrap(raw);
    if (seen.has(e)) return;
    seen.add(e);
    if (e.type === "Identifier") {
      const resolved = binding(origin, e, scope);
      if (!resolved) return;
      return resolved.value.type === "Identifier" || resolved.value.type === "MemberExpression"
        ? resolveExpr(resolved.origin, resolved.value, resolved.scope, seen)
        : resolved;
    }
    if (e.type === "MemberExpression") {
      const parent = resolveExpr(origin, e.object as Node, scope, seen);
      if (parent?.value.type !== "ObjectExpression") return;
      const lookup = e.property as Node;
      const name = lookup.type === "Literal" ? lookup.value : !e.computed ? lookup.name : undefined;
      if (name === undefined) return;
      for (const pair of parent.value.properties as Node[]) {
        if (pair.type !== "Property" || pair.kind !== "init") continue;
        const key = pair.key as Node;
        if (name === (key.name ?? key.value)) {
          return { origin: parent.origin, value: unwrap(pair.value as Node), scope: parent.scope };
        }
      }
    }
  };
  const functionReturns = (origin: Module, fn: Node, scope: Scope) => {
    if (!["FunctionDeclaration", "FunctionExpression", "ArrowFunctionExpression"].includes(fn.type)) return;
    const body = fn.body as Node;
    if (visited.has(body)) return;
    const innerScope = fnScope(scope, fn);
    if (body.type === "BlockStatement") {
      visited.add(body);
      for (const { node, scope: retScope } of returnValues(body, innerScope)) literals(origin, node, retScope);
    } else literals(origin, body, innerScope);
  };
  const literals = (origin: Module, raw: Node | null | undefined, scope: Scope) => {
    if (!raw) return;
    const e = unwrap(raw);
    if (visited.has(e)) return;
    visited.add(e);
    if (e.type === "Literal" && typeof e.value === "string") add(origin, e.start, e.value);
    else if (e.type === "TemplateLiteral") {
      for (const q of e.quasis as { start: number; value: { cooked: string } }[]) add(origin, q.start, q.value.cooked);
      for (const expression of e.expressions as Node[]) literals(origin, expression, scope);
    } else if (e.type === "ConditionalExpression") {
      literals(origin, e.consequent as Node, scope);
      literals(origin, e.alternate as Node, scope);
    } else if (e.type === "LogicalExpression" || (e.type === "BinaryExpression" && e.operator === "+")) {
      if (e.operator !== "&&") literals(origin, e.left as Node, scope);
      literals(origin, e.right as Node, scope);
    } else if (e.type === "Identifier") {
      const resolved = binding(origin, e, scope);
      if (resolved) literals(resolved.origin, resolved.value, resolved.scope);
    } else if (e.type === "CallExpression") {
      const resolved = resolveExpr(origin, e.callee as Node, scope);
      if (resolved) functionReturns(resolved.origin, resolved.value, resolved.scope);
    } else if (e.type === "MemberExpression") {
      const resolved = resolveExpr(origin, e.object as Node, scope);
      if (resolved?.value.type !== "ObjectExpression") return;
      const lookup = e.property as Node;
      const name = lookup.type === "Literal" ? lookup.value : !e.computed ? lookup.name : undefined;
      for (const pair of resolved.value.properties as Node[]) {
        if (pair.type !== "Property") continue;
        const key = pair.key as Node;
        if (name === undefined || name === (key.name ?? key.value)) {
          if (pair.kind === "get") functionReturns(resolved.origin, pair.value as Node, resolved.scope);
          else literals(resolved.origin, pair.value as Node, resolved.scope);
        }
      }
    }
  };
  const walk = (node: unknown, scope: Scope) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const item of node) walk(item, scope);
      return;
    }
    const n = node as Node;
    if (typeof n.type !== "string") return;
    let nextScope = scope;
    if (n.type === "BlockStatement") {
      nextScope = blockScope(scope, n.body as Node[]);
    } else if (n.type === "FunctionDeclaration" || n.type === "FunctionExpression" || n.type === "ArrowFunctionExpression") {
      nextScope = fnScope(scope, n);
    } else if (n.type === "CatchClause") {
      nextScope = childScope(scope, (b) => bindPattern(n.param as Node | null, b));
    } else if (n.type === "ForStatement" || n.type === "ForInStatement" || n.type === "ForOfStatement") {
      const init = (n.init ?? n.left) as Node | null | undefined;
      if (init?.type === "VariableDeclaration") nextScope = blockScope(scope, [init]);
    } else if (n.type === "SwitchStatement") {
      const statements = (n.cases as Node[]).flatMap((c) => c.consequent as Node[]);
      nextScope = blockScope(scope, statements);
    }
    if (n.type === "CallExpression") {
      const callee = n.callee as Node;
      if (callee.type === "Identifier" && TEXT_CALLS.has(callee.name as string)) {
        for (const a of n.arguments as Node[]) literals(module, a, nextScope);
      }
    } else if (n.type === "JSXText") {
      add(module, n.start, n.value as string);
    } else if (n.type === "JSXElement" || n.type === "JSXFragment") {
      for (const c of n.children as Node[]) {
        if (c.type === "JSXExpressionContainer") literals(module, c.expression as Node, nextScope);
      }
    } else if (n.type === "JSXAttribute") {
      const attrName = n.name as Node;
      const name = attrName.type === "JSXIdentifier"
        ? attrName.name as string
        : `${(attrName.namespace as Node).name}:${(attrName.name as Node).name}`;
      if (TEXT_ATTRIBUTES.has(name) && n.value) {
        const v = n.value as Node;
        if (v.type === "Literal") literals(module, v, nextScope);
        else if (v.type === "JSXExpressionContainer") literals(module, v.expression as Node, nextScope);
      }
    }
    for (const [key, value] of Object.entries(n)) {
      if (key === "type" || key === "start" || key === "end") continue;
      walk(value, nextScope);
    }
  };
  walk(program, rootScope(module));
  return found.sort((a, b) => a.origin.file.localeCompare(b.origin.file) || a.at - b.at).map(({ origin, at, text }) => {
    const line = origin.source.slice(0, at).split("\n").length;
    return origin === module ? `${line}: ${text}` : `${relative(src, origin.file)}:${line}: ${text}`;
  });
}

const MESSAGE_CALLS = new Set(["t", "tr", "tNow"]);

/** A call of `t` (or `tr`, `tNow`, `t.rich`) with a literal key, and that key. */
function messageKey(e: Node | null | undefined): string | null {
  if (e?.type !== "CallExpression") return null;
  const callee = e.callee as Node;
  const named = callee.type === "Identifier" ? MESSAGE_CALLS.has(callee.name as string) : callee.type === "MemberExpression" && (callee.object as Node).type === "Identifier" && MESSAGE_CALLS.has((callee.object as Node).name as string);
  const [key] = e.arguments as Node[];
  return named ? keyText(key) : null;
}

/** A message key as written: a literal, a template (`a.${k}` reads "a.…"), or either side of `?:`. */
function keyText(key: Node | undefined): string | null {
  if (key?.type === "Literal" && typeof key.value === "string") return key.value;
  if (key?.type === "TemplateLiteral") return (key.quasis as { value: { cooked: string } }[]).map((q) => q.value.cooked).join("…");
  if (key?.type !== "ConditionalExpression") return null;
  const [a, b] = [keyText(key.consequent as Node), keyText(key.alternate as Node)];
  return a !== null && b !== null ? `${a} | ${b}` : null;
}

/** The sentences a `.tsx` source builds from fragments, as `line: what`: a CopyValue named from a
 * noun (`label=`, read in "Copy {label}"), and a message given another message as a value. */
export function fragments(file: string, source: string): string[] {
  const { program, errors } = parseSync(file, source, { lang: "tsx" });
  if (errors.length) throw new Error(`${file}: ${errors[0].message}`);
  const found: { at: number; text: string }[] = [];
  new Visitor({
    JSXOpeningElement: (n) => {
      const name = n.name as unknown as Node;
      if (name.type !== "JSXIdentifier" || name.name !== "CopyValue") return;
      for (const a of n.attributes as unknown as Node[])
        if (a.type === "JSXAttribute" && (a.name as Node).name === "label") found.push({ at: a.start, text: "CopyValue label=" });
    },
    CallExpression: (n) => {
      const outer = messageKey(n as unknown as Node);
      const values = (n.arguments as unknown as Node[])[1];
      if (outer === null || values?.type !== "ObjectExpression") return;
      for (const p of values.properties as Node[]) {
        const inner = p.type === "Property" ? messageKey(p.value as Node) : null;
        if (inner !== null) found.push({ at: p.start, text: `${outer} takes ${inner}` });
      }
    },
  }).visit(program);
  const line = (at: number) => source.slice(0, at).split("\n").length;
  return found.sort((a, b) => a.at - b.at).map((f) => `${line(f.at)}: ${f.text}`);
}

describe("converted screens", () => {
  for (const path of CONVERTED)
    for (const file of files(path)) {
      const name = relative(src, file);
      it(`${name} has no hard-coded user-visible text`, () => {
        const found = hardCoded(file, readFileSync(file, "utf8")).filter((f) => {
          const [location, text] = f.split(/: (.*)/s);
          const origin = location.includes(":") ? location.slice(0, location.lastIndexOf(":")) : name;
          return !ALLOWED[origin]?.includes(text);
        });
        expect(found).toEqual([]);
      });
      it(`${name} builds no sentence from fragments`, () => {
        const allowed = ALLOWED_FRAGMENTS[name] ?? [];
        expect(fragments(file, readFileSync(file, "utf8")).filter((f) => !allowed.some((key) => f.endsWith(` takes ${key}`)) && !(COPY_BY_NOUN.includes(name) && f.endsWith("CopyValue label=")))).toEqual([]);
      });
    }

  it("catches JSX text, text attributes and literal children, and leaves code alone", () => {
    const found = hardCoded(
      "probe.tsx",
      [
        "export const A = ({ on }: { on: boolean }) => (",
        '  <div title="Hello" aria-label={on ? "Shown" : "Hidden"} className="no-copy" data-testid="x-y">',
        "    Some text {on && \"Yes\"} {`Count ${1}`} {t('ok')} {'…'}",
        '    <input placeholder="Type here" />',
        '    <Card why={"Because"} id="raw-id" />',
        '    <p title={"Copy " + name}>{name ?? "Nobody"}{"Left" || name}</p>',
        '    <i title={`${label ?? "Unnamed wallet"}`} />',
        "  </div>",
        ");",
      'showToast("Copied"); showShellToast("Saved"); other("not-copy");',
      ].join("\n"),
    );
    expect(found).toEqual(["2: Hello", "2: Shown", "2: Hidden", "3: Some text", "3: Yes", "3: Count", "4: Type here", "5: Because", "6: Copy", "6: Nobody", "6: Left", "7: Unnamed wallet", "10: Copied", "10: Saved"]);
  });

  it("finds copy imported from a helper, constant and code mapping", () => {
    const model = [
      'export const label = "A fixed label";',
      'export function describe() { if (known) return "A fixed outcome"; return t("unknown"); }',
      'export const reasons = { known: "A fixed reason", unknown: () => t("unknown") } as const;',
      'export const greeting = t("greeting");',
      'export const testId = "probe";',
    ].join("\n");
    const screen = [
      'import { label as heading, describe, reasons, greeting, testId } from "./model";',
      'export const A = () => <div title={heading} id={testId}>{describe()}{reasons[code]}{greeting}</div>;',
    ].join("\n");
    const found = hardCoded(join(src, "probe.tsx"), screen, (file) => file === join(src, "model.ts") ? model : undefined);
    expect(found).toEqual([
      "model.ts:1: A fixed label",
      "model.ts:2: A fixed outcome",
      "model.ts:3: A fixed reason",
    ]);
  });

  it("resolves function-local constants, local aliases, re-exports, and shadowed imports", () => {
    const leaf = [
      'export const shared = "From leaf";',
      'export const shadowed = "Unused import";',
      'export const aliased = "Through local alias";',
      'export function helper() { const local = "Function local copy"; return local; }',
    ].join("\n");
    const barrel = [
      'export { shared as forwarded } from "./leaf";',
      'export * from "./leaf";',
    ].join("\n");
    const screen = [
      'import { forwarded, aliased, helper } from "./barrel";',
      'import { shadowed } from "./leaf";',
      'const topAlias = aliased;',
      'export const A = ({ shadowed }: { shadowed: string }) => {',
      '  const localAlias = topAlias;',
      '  return <div title={localAlias}>{forwarded}{helper()}{shadowed}</div>;',
      '};',
    ].join("\n");
    const fixtures: Record<string, string> = {
      [join(src, "leaf.ts")]: leaf,
      [join(src, "barrel.ts")]: barrel,
    };
    const found = hardCoded(join(src, "probe.tsx"), screen, (file) => fixtures[file]);
    expect(found).toEqual([
      "leaf.ts:1: From leaf",
      "leaf.ts:3: Through local alias",
      "leaf.ts:4: Function local copy",
    ]);
  });

  it("finds copy returned by imported getters and nested object getters", () => {
    const copy = [
      'export const CoinJoinText = {',
      '  get subtitle() { return "Fixed getter subtitle"; },',
      '  get localized() { return t("coinjoin.subtitle"); },',
      '  nested: { get note() { const text = "Nested getter note"; return text; } },',
      '  helper: () => "Method copy",',
      '};',
    ].join("\n");
    const screen = [
      'import { CoinJoinText } from "./copy";',
      'export const A = () => (',
      '  <p title={CoinJoinText.nested.note}>',
      '    {CoinJoinText.subtitle}{CoinJoinText.localized}{CoinJoinText.helper()}',
      '  </p>',
      ');',
    ].join("\n");
    const found = hardCoded(join(src, "probe.tsx"), screen, (file) => file === join(src, "copy.ts") ? copy : undefined);
    expect(found).toEqual([
      "copy.ts:2: Fixed getter subtitle",
      "copy.ts:4: Nested getter note",
      "copy.ts:5: Method copy",
    ]);
  });

  it("catches a copy button named from a noun and a message given another message", () => {
    const found = fragments(
      "probe.tsx",
      [
        "export const A = () => (",
        '  <div title={t("a.sentence", { theme: t("a.noun") })}>',
        '    <CopyValue value={v} label={t("a.address")} />',
        '    <CopyValue value={v} action={t("a.copyAddress")} />',
        '    {t.rich("a.rich", { who: tr("a.name"), count: 2, link: <b>{t("a.link")}</b> })}',
        '    {t("a.line", { note: t(`a.note.${kind}`) })}',
        '    {t("a.hint", { theme: t(dark ? "a.dark" : "a.light") })}',
        "  </div>",
        ");",
      ].join("\n"),
    );
    expect(found).toEqual(["2: a.sentence takes a.noun", "3: CopyValue label=", "5: a.rich takes a.name", "6: a.line takes a.note.…", "7: a.hint takes a.dark | a.light"]);
  });
});
