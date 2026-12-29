#!/usr/bin/env node
// licenses.mjs — the third-party license notice every bundle ships and Settings ▸ About opens
// (docs/third-party-licenses.md).
//
//   node scripts/licenses.mjs                      write the notice's first part again: the Rust crates of the
//                                                  dw-app build, the npm packages of the renderer, the fonts and
//                                                  the Rust standard library (needs cargo and pnpm install)
//   node scripts/licenses.mjs --packages FILE      also write its second part again: what single release packages
//                                                  add (scripts/licenses-packages.py writes FILE)
//   node scripts/licenses.mjs --check              fail when the notice is out of date with the lockfiles or the
//                                                  release tools' pins; reads only files of the checkout, so
//                                                  `pnpm build` runs it in every release build
//   node scripts/licenses.mjs --check-cargo        --check, and cargo's own list of the crates in the build
//
// Outputs (apps/desktop/licenses): THIRD-PARTY-LICENSES.txt, the notice; index.json, what it was made from.
// A crate or package without a license file of its own needs one in licenses/upstream (added.json names it).

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const appDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(appDir, "../..");
const rustDir = join(repo, "rust");
const dir = join(appDir, "licenses");
const noticePath = join(dir, "THIRD-PARTY-LICENSES.txt");
const indexPath = join(dir, "index.json");

/** Every platform the app is built for: the notice is one file for all of them. */
const TARGETS = [
  "x86_64-unknown-linux-gnu",
  "x86_64-pc-windows-msvc",
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "aarch64-linux-android",
  "aarch64-apple-ios",
];
/** Build tools that add code of their own to the bundle: Vite's preload helper and Rolldown's runtime. */
const BUNDLED_TOOLS = ["vite", "rolldown"];

const RULE = "=".repeat(78);
const THIN = "-".repeat(78);
const PART_TWO = `${RULE}\nPART 2: ADDED BY SINGLE PACKAGES\n${RULE}\n`;

class Stale extends Error {}
const read = (path) => readFileSync(path, "utf8");
const byName = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const sorted = (list) => [...new Set(list)].sort(byName);

// ---------------------------------------------------------------- the lockfiles

/** "name version", or "name version source" for a git crate (its commit can change under one version). */
const crateId = (name, version, source) => [name, version, ...(source?.startsWith("git+") ? [source] : [])].join(" ");

/** Every crate of Cargo.lock that is not this workspace's own. */
function lockedCrates() {
  const ids = [];
  for (const block of read(join(rustDir, "Cargo.lock")).split("[[package]]").slice(1)) {
    const field = (name) => new RegExp(`^${name} = "([^"]*)"$`, "m").exec(block)?.[1];
    if (field("source")) ids.push(crateId(field("name"), field("version"), field("source")));
  }
  return sorted(ids);
}

/** Every package of pnpm-lock.yaml, as "name@version". */
function lockedNpm() {
  // The file's last document; the first locks pnpm itself.
  const section = /^packages:\n([\s\S]*?)^\S/m.exec(read(join(appDir, "pnpm-lock.yaml")).split(/^---$/m).at(-1))?.[1];
  if (!section) throw new Error("no packages in pnpm-lock.yaml");
  return sorted([...section.matchAll(/^ {2}'?([^\s'][^':]*)'?:$/gm)].map((m) => m[1]));
}

/** The release tools and sources whose files a package carries, at the versions the repository pins. */
function pins() {
  const pin = (path, pattern) => {
    const found = pattern.exec(read(join(repo, path)))?.[1];
    if (!found) throw new Error(`${path}: no match for ${pattern}`);
    return found;
  };
  return {
    rust: pin("rust/rust-toolchain.toml", /^channel = "([^"]+)"$/m),
    webkitgtk: pin("ci/github/webkitgtk.pin", /^WEBKITGTK_VERSION=(\S+)$/m),
    appimageRuntime: pin("ci/github/appimage-runtime.pin", /^APPIMAGE_RUNTIME_VERSION=(\S+)$/m),
    tauriCli: pin("apps/desktop/package.json", /^ {4}"@tauri-apps\/cli": "([^"]+)"/m),
    nsis: pin("ci/github/tauri-nsis-tools.sh", /^nsis_version=(\S+)$/m),
    nsisTauriUtils: pin("ci/github/tauri-nsis-tools.sh", /^utils_version=(\S+)$/m),
    flathubSharedModules: pin("ci/github/flatpak-bundle.sh", /^shared_modules=([0-9a-f]{40})$/m),
  };
}

const sha256 = (text) => createHash("sha256").update(text).digest("hex");

function compare(what, recorded, now) {
  const [before, after] = [new Set(recorded), new Set(now)];
  const added = now.filter((id) => !before.has(id));
  const removed = recorded.filter((id) => !after.has(id));
  if (added.length + removed.length === 0) return [];
  return [`${what}: ${[...added.map((id) => `+ ${id}`), ...removed.map((id) => `- ${id}`)].join(", ")}`];
}

function check({ cargo }) {
  for (const path of [noticePath, indexPath]) if (!existsSync(path)) throw new Stale(`${relative(repo, path)} is missing`);
  const index = JSON.parse(read(indexPath));
  const problems = [
    ...compare("rust/Cargo.lock", sorted([...index.rust.shipped, ...index.rust.notShipped]), lockedCrates()),
    ...compare("pnpm-lock.yaml", sorted([...index.npm.shipped, ...index.npm.notShipped]), lockedNpm()),
  ];
  for (const [name, version] of Object.entries(pins()))
    if (index.pins[name] !== version) problems.push(`the notice covers ${name} ${index.pins[name]}, the repository pins ${version}`);
  if (sha256(read(noticePath)) !== index.notice) problems.push(`${relative(repo, noticePath)} is not the file the generator wrote`);
  if (cargo) problems.push(...compare("cargo's crates of dw-app", index.rust.shipped, builtCrates(cargoPackages())));
  if (problems.length > 0) throw new Stale(problems.join("\n  "));
  console.log(`licenses: up to date (${index.rust.shipped.length} crates, ${index.npm.shipped.length} npm packages)`);
}

// ---------------------------------------------------------------- license texts

const LICENSE_FILE = /^(?:un)?licen[cs]e|^copying|^copyright|^notice|^patents/i;
const NOT_TEXT = /\.(?:rs|c|h|cpp|js|mjs|cjs|ts|json|toml|ya?ml|html?|py|sh|css|png|svg|spdx|nsh)$/i;
const NOT_SHIPPED = new Set(["tests", "test", "examples", "benches", "benchmarks", "fuzz", "testdata", "test-data", "target", "node_modules", ".git"]);

/** Every license file under `root`, vendored code's included. */
function licenseFiles(root) {
  const found = [];
  const walk = (d) => {
    for (const entry of readdirSync(d, { withFileTypes: true }).sort((a, b) => byName(a.name, b.name))) {
      const path = join(d, entry.name);
      if (entry.isDirectory()) {
        if (!NOT_SHIPPED.has(entry.name)) walk(path);
      } else if (!NOT_TEXT.test(entry.name) && statSync(path).isFile() && (LICENSE_FILE.test(entry.name) || /^licen[cs]es$/i.test(basename(d)))) found.push(path);
    }
  };
  walk(root);
  return found;
}

function clean(text) {
  return text
    .replace(/^\uFEFF/, "")
    .replace(/\r\n?|\f/g, "\n")
    .replace(/\u00a0/g, " ")
    .replace(/[ \t]+$/gm, "")
    .replace(/^(?:[ \t]*\n)+/, "")
    .trimEnd();
}
function readText(path) {
  const bytes = readFileSync(path);
  const text = bytes.toString("utf8");
  return clean(text.includes("\uFFFD") ? bytes.toString("latin1") : text);
}

/** Each distinct text once (spacing aside), with what it covers. */
class Texts {
  #byKey = new Map();
  add(text, user) {
    const key = text.replace(/\s+/g, " ").trim();
    if (!key) return;
    const entry = this.#byKey.get(key) ?? { text, users: new Set() };
    entry.users.add(user);
    this.#byKey.set(key, entry);
  }
  render() {
    const entries = [...this.#byKey.values()].map((e) => ({ text: e.text, users: sorted(e.users) }));
    entries.sort((a, b) => byName(a.users[0].toLowerCase(), b.users[0].toLowerCase()) || byName(a.text, b.text));
    return entries.map(({ text, users }) => `${RULE}\n${wrap(`License of: ${users.join(", ")}`)}\n${THIN}\n\n${text}\n`).join("\n");
  }
}

function wrap(text, indent = "  ") {
  const lines = [];
  let line = "";
  for (const word of text.split(" ")) {
    if (line && `${line} ${word}`.length > 78) {
      lines.push(line);
      line = indent + word;
    } else line = line ? `${line} ${word}` : word;
  }
  return [...lines, line].join("\n");
}

const heading = (text) => `${RULE}\n${text}\n${RULE}\n`;

/** Texts kept in licenses/upstream for what ships none of its own, or not all: added.json, by package name. */
const added = JSON.parse(read(join(dir, "upstream/added.json")));
function addedTexts(kind, name) {
  return sorted(
    Object.entries(added[kind])
      .filter(([pattern]) => (pattern.endsWith("*") ? name.startsWith(pattern.slice(0, -1)) : name === pattern))
      .flatMap(([, folders]) => folders),
  ).flatMap((folder) => {
    const at = join(dir, "upstream", folder);
    return readdirSync(at).sort(byName).map((file) => join(at, file));
  });
}

// ---------------------------------------------------------------- Rust

const cargo = (args) => execFileSync("cargo", args, { cwd: rustDir, encoding: "utf8", maxBuffer: 1 << 30, stdio: ["ignore", "pipe", "inherit"] });
const cargoPackages = () => JSON.parse(cargo(["metadata", "--locked", "--format-version", "1"])).packages;
const isVendored = (p) => p.source === null && p.manifest_path.replaceAll("\\", "/").includes("/rust/vendor/");

/** The third-party crates `cargo build -p dw-app` compiles, on any platform; tests' own are not among them.
 * `cargo tree --target X` takes build dependencies for the machine it runs on, so its list differs between a Mac and
 * CI. These two do not: the tree of all platforms (the features in use), and the graphs of our own (the platforms).
 * The graphs are walked as one: a build for a phone runs its build dependencies on a computer. */
function builtPackages(packages) {
  const inTree = new Set();
  for (const line of cargo(["tree", "--locked", "-p", "dw-app", "-e", "normal,build", "--target", "all", "--prefix", "none", "-f", "{p}"]).split("\n")) {
    const [name, version] = line.split(" ");
    if (name) inTree.add(`${name} ${version.slice(1)}`);
  }
  const needs = new Map();
  for (const target of TARGETS)
    for (const { id, deps } of JSON.parse(cargo(["metadata", "--locked", "--format-version", "1", "--filter-platform", target])).resolve.nodes)
      needs.set(id, [...(needs.get(id) ?? []), ...deps.filter((d) => d.dep_kinds.some((k) => k.kind !== "dev")).map((d) => d.pkg)]);
  const reached = new Set();
  const todo = [packages.find((p) => p.name === "dw-app" && p.source === null).id];
  while (todo.length > 0) {
    const id = todo.pop();
    if (reached.has(id)) continue;
    reached.add(id);
    todo.push(...needs.get(id));
  }
  return packages.filter((p) => reached.has(p.id) && inTree.has(`${p.name} ${p.version}`) && (p.source || isVendored(p)));
}
const builtCrates = (packages) => sorted(builtPackages(packages).filter((p) => p.source).map((p) => crateId(p.name, p.version, p.source)));

/** A git crate's license is often its repository's: the nearest one above the crate, inside the checkout. */
function repositoryLicense(crateDir) {
  const [, checkout] = /^(.*[\\/]checkouts[\\/][^\\/]+[\\/][^\\/]+)/.exec(crateDir) ?? [];
  for (let d = crateDir; checkout && d.length >= checkout.length; d = dirname(d)) {
    const files = readdirSync(d).filter((f) => LICENSE_FILE.test(f) && !NOT_TEXT.test(f)).sort(byName).map((f) => join(d, f));
    if (files.length > 0) return files;
  }
  return [];
}

function rustPart() {
  const packages = cargoPackages();
  const built = builtPackages(packages);
  const texts = new Texts();
  const missing = [];
  const rows = [];
  for (const p of built.sort((a, b) => byName(a.name, b.name) || byName(a.version, b.version))) {
    const at = dirname(p.manifest_path);
    let files = licenseFiles(at);
    if (files.length === 0) files = repositoryLicense(at);
    files.push(...addedTexts("rust", p.name));
    if (files.length === 0) missing.push(`${p.name} ${p.version} (${p.license}, ${p.repository})`);
    for (const f of files) texts.add(readText(f), `${p.name} ${p.version}`);
    const git = p.source?.startsWith("git+") ? p.source.slice(4).replace(/\?[^#]*/, "") : null;
    const from = isVendored(p) ? "rust/vendor in this app's source code, changed" : git ?? `https://crates.io/crates/${p.name}/${p.version}`;
    rows.push(`${p.name} ${p.version}\n    ${p.license ?? "license in its repository"}; ${from}`);
  }
  if (missing.length > 0) throw new Error(`no license text; add it to licenses/upstream and added.json:\n  ${missing.join("\n  ")}`);
  const shipped = builtCrates(packages);
  const has = new Set(shipped);
  return { rows, texts, shipped, notShipped: lockedCrates().filter((id) => !has.has(id)) };
}

/** The standard library's own notices: the toolchain ships them as a page (share/doc/rust). */
function rustLibraryPart(version) {
  const root = execFileSync("rustc", ["--print", "sysroot"], { cwd: rustDir, encoding: "utf8" }).trim();
  const page = read(join(root, "share/doc/rust/COPYRIGHT-library.html"));
  const words = (html) =>
    html
      .replace(/<[^>]*>/g, "")
      .replace(/&#(\d+);/g, (_, code) => String.fromCodePoint(Number(code)))
      .replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">")
      .replace(/&quot;/g, '"')
      .replace(/&amp;/g, "&");
  const split = page.indexOf('<h2 id="out-of-tree-dependencies">');
  if (split < 0) throw new Error("COPYRIGHT-library.html: unknown layout");
  const inTree = page.slice(page.indexOf('<h2 id="longer-version">'), split);
  const texts = new Texts();
  const name = `Rust standard library ${version}`;
  texts.add(clean(words(inTree).split("\n").map((l) => l.trim()).join("\n").replace(/\n{3,}/g, "\n\n")), name);
  for (const file of ["MIT", "Apache-2.0", "BSD-2-Clause", "Unicode-3.0", "NCSA", "LLVM-exception"]) texts.add(readText(join(root, "share/doc/rust/licenses", `${file}.txt`)), name);
  const rows = [`${name}\n    MIT OR Apache-2.0; https://github.com/rust-lang/rust/tree/${version}/library`];
  for (const section of page.slice(split).split("<h3>").slice(1)) {
    const [, crate, crateVersion] = /^\S+ (.+?)-(\d+\.\d+\.\d\S*)<\/h3>/u.exec(section) ?? [];
    if (!crate) throw new Error(`COPYRIGHT-library.html: unknown crate heading ${section.slice(0, 60)}`);
    const license = words(/<b>License:<\/b>([^\n]*)<\/p>/.exec(section)?.[1] ?? "").trim();
    rows.push(`${crate} ${crateVersion}\n    ${license}; https://crates.io/crates/${crate}/${crateVersion}`);
    for (const [, notice] of section.matchAll(/<pre>([\s\S]*?)<\/pre>/g)) texts.add(clean(words(notice)), `${crate} ${crateVersion}`);
  }
  return { rows, texts };
}

// ---------------------------------------------------------------- npm

function npmPackages() {
  const [tree] = JSON.parse(execFileSync("pnpm", ["list", "--prod", "--depth", "Infinity", "--json"], { cwd: appDir, encoding: "utf8", maxBuffer: 1 << 28 }));
  const packages = new Map();
  const add = (at) => {
    const manifest = JSON.parse(read(join(at, "package.json")));
    packages.set(`${manifest.name}@${manifest.version}`, { at, name: manifest.name, version: manifest.version, license: manifest.license });
  };
  const walk = (dependencies) => {
    for (const d of Object.values(dependencies ?? {})) {
      add(d.path);
      walk(d.dependencies);
    }
  };
  walk(tree.dependencies);
  const tool = (name, from) => realpathSync(join(from, "node_modules", name));
  const vite = tool("vite", appDir);
  add(vite);
  add(realpathSync(join(vite, "..", "rolldown")));
  for (const name of BUNDLED_TOOLS) if (![...packages.values()].some((p) => p.name === name)) throw new Error(`${name} is not installed`);
  return [...packages].sort(([a], [b]) => byName(a, b));
}

function npmPart() {
  const texts = new Texts();
  const rows = [];
  const missing = [];
  const shipped = [];
  for (const [id, p] of npmPackages()) {
    shipped.push(id);
    const files = [...licenseFiles(p.at), ...addedTexts("npm", p.name)];
    if (files.length === 0) missing.push(`${id} (${p.license})`);
    for (const f of files) texts.add(readText(f), `${p.name} ${p.version}`);
    rows.push(`${p.name} ${p.version}\n    ${p.license}; https://www.npmjs.com/package/${p.name}/v/${p.version}`);
  }
  if (missing.length > 0) throw new Error(`no license text; add it to licenses/upstream and added.json:\n  ${missing.join("\n  ")}`);
  const locked = lockedNpm();
  const unknown = shipped.filter((id) => !locked.includes(id));
  if (unknown.length > 0) throw new Error(`installed but not in pnpm-lock.yaml: ${unknown.join(", ")}`);
  return { rows, texts, shipped, notShipped: locked.filter((id) => !shipped.includes(id)) };
}

// ---------------------------------------------------------------- the notice

const listing = (title, about, { rows, texts }) => `${heading(title)}\n${about.map((p) => `${wrap(p, "")}\n`).join("\n")}\n${rows.join("\n")}\n\n${texts.render()}\n`;

function partOne(index) {
  const rust = rustPart();
  const npm = npmPart();
  const library = rustLibraryPart(index.pins.rust);
  const other = { rows: ["Inter typeface\n    OFL-1.1; https://github.com/rsms/inter, through the npm package @fontsource/inter", "Dash Wallet for iOS and DashUIKit (icons and ported code)\n    MIT; https://github.com/dashpay/dashwallet-ios and https://github.com/dashpay/DashUIKit", "Dash Core (ported code)\n    MIT; https://github.com/dashpay/dash"], texts: new Texts() };
  other.texts.add(readText(join(realpathSync(join(appDir, "node_modules/@fontsource/inter")), "LICENSE")), "Inter typeface");
  other.texts.add(readText(join(repo, "Resources/Icons/NOTICE")), "Dash Wallet for iOS and DashUIKit");
  other.texts.add(readText(join(repo, "regtest/functional/test_framework/COPYING")), "Dash Core");
  index.rust = { shipped: rust.shipped, notShipped: rust.notShipped };
  index.npm = { shipped: npm.shipped, notShipped: npm.notShipped };
  return [
    "DashPay Desktop: third-party licenses\n",
    `${wrap("DashPay Desktop is released under the MIT License. It is built with the open-source software listed here, each under its own license. This notice travels with every copy of the app, on every platform; part 1 covers the app itself, part 2 what a single package (the Linux AppImage, .deb and Flatpak, and the Windows installer) adds to it.", "")}\n`,
    `${wrap("Where a component offers a choice of licenses, every text it ships is given. A text that covers more than one component is given once, with their names.", "")}\n`,
    `${heading("PART 1: THE APP")}`,
    listing("1. Typeface, icons and ported code", ["The typeface and the icons the app draws with, and the projects whose code its own is ported from."], other),
    listing("2. npm packages", ["The JavaScript packages the app's interface is built from, and the build tools that add code to it."], npm),
    listing("3. Rust crates", ["The crates compiled into the app on any platform, and those that build them. The source code of a crate is at the address beside it."], rust),
    listing("4. Rust standard library", ["Compiled into the app by the Rust toolchain. The crates are those its own notice lists."], library),
  ].join("\n");
}

function partTwo(path, index) {
  const { files, sections } = JSON.parse(read(path));
  index.bundledFiles = files;
  return PART_TWO + "\n" + sections
    .map(({ title, about, rows, texts }) => {
      const all = new Texts();
      for (const { text, users } of texts) for (const user of users) all.add(clean(text), user);
      return listing(title, about, { rows, texts: all });
    })
    .join("\n");
}

function generate(packagesPath) {
  const before = existsSync(indexPath) ? JSON.parse(read(indexPath)) : {};
  const index = { notice: "", pins: pins(), rust: null, npm: null, bundledFiles: before.bundledFiles };
  let packages;
  if (packagesPath) packages = partTwo(packagesPath, index);
  else {
    const old = existsSync(noticePath) ? read(noticePath) : "";
    const at = old.indexOf(PART_TWO);
    if (at < 0) throw new Error("the notice has no part 2 to keep: pass --packages (docs/third-party-licenses.md)");
    for (const [name, version] of Object.entries(index.pins))
      if (name !== "rust" && before.pins[name] !== version) throw new Error(`${name} is now ${version}, part 2 covers ${before.pins[name]}: pass --packages (docs/third-party-licenses.md)`);
    packages = old.slice(at);
  }
  const parts = `${partOne(index).trimEnd()}\n\n${packages.trimEnd()}\n`;
  const titles = [...parts.matchAll(new RegExp(`^${RULE}\\n(PART \\d.*|\\d+\\. .*)\\n${RULE}$`, "gm"))].map((m) => (m[1].startsWith("PART") ? m[1] : `  ${m[1]}`));
  const notice = parts.replace(`${RULE}\n`, () => `${titles.join("\n")}\n\n${RULE}\n`);
  index.notice = sha256(notice);
  writeFileSync(noticePath, notice);
  writeFileSync(indexPath, `${JSON.stringify(index, null, 1)}\n`);
  console.log(`licenses: wrote ${relative(repo, noticePath)} (${index.rust.shipped.length} crates, ${index.npm.shipped.length} npm packages, ${notice.length} characters)`);
}

const args = process.argv.slice(2);
try {
  if (args.length === 0) generate(null);
  else if (args.length === 2 && args[0] === "--packages") generate(resolve(args[1]));
  else if (args.length === 1 && (args[0] === "--check" || args[0] === "--check-cargo")) check({ cargo: args[0] === "--check-cargo" });
  else {
    console.error("usage: licenses.mjs [--packages FILE | --check | --check-cargo]");
    process.exit(2);
  }
} catch (e) {
  console.error(`licenses: ${e.message}`);
  if (e instanceof Stale) console.error("licenses: the third-party notice is out of date: run `pnpm licenses` in apps/desktop and commit apps/desktop/licenses (docs/third-party-licenses.md)");
  process.exit(1);
}
