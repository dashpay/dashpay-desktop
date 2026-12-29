// The web view floor's syntax test (webview-floor.js, #2309): the newest syntax the app's bundle
// uses, as a script of its own. An engine too old for it cannot parse this file, so the flag stays
// unset. A file, not `new Function`: the CSP allows no eval.
(function () {
  class Probe {
    a = 1;
    #b = 2;
    #c() {
      return this.#b;
    }
    d() {
      return this.#c();
    }
  }
  const o = {};
  o.x ??= 1;
  o.y ||= 2;
  o.z &&= 3;
  try {
    o.w = 0;
  } catch {
    o.w = 1;
  }
  window.__dwSyntax = new Probe().d() === 2 && (o?.x ?? 0) === 1;
})();
