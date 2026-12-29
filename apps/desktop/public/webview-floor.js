/*
 * The web view floor (#2309). Runs before the app's bundle, in ES5 only, so it runs where the
 * bundle cannot: a phone's web view too old for the bundle gets one line (and on Android one
 * button) instead of a blank or half-working app. On a desktop, or on a web view that has what the
 * bundle needs, it does nothing.
 *
 * What the bundle needs (it is built for ES2022 and Safari 16, apps/desktop/vite.config.ts):
 * - its syntax: class fields, private fields and methods, logical assignment (`??=`, Chromium 85,
 *   the "Unexpected token '='" on WebView 83), optional chaining, optional catch binding. The CSP
 *   allows no eval, so webview-floor-syntax.js, loaded just before this, is written in that syntax
 *   and sets `__dwSyntax` only where it parses;
 * - `Array.prototype.toSorted` (Chromium 110, Safari 16): Home calls it, and WebView 109 shows
 *   "Something went wrong on this screen" there;
 * - CSS `color-mix()` (Chromium 111, Safari 16.2) in its colours.
 * Together: Chromium (Android System WebView) 111.
 *
 * A separate file, not an inline script: the CSP allows scripts and styles from 'self' only, so
 * the styles are set through the DOM, never as markup. The button opens the Play Store page through
 * dw-app's `open_project_link`, as the app refuses every navigation away from itself; the Play Store
 * app takes the link where it is installed. Light or dark follows prefers-color-scheme, which an
 * old Android web view answers light; the system bars' icons are set to match the page.
 * The app's catalogs are in the bundle, so scripts/i18n.mjs writes this page's few texts below.
 */
(function () {
  "use strict";
  var ua = navigator.userAgent || "";
  var android = /Android/.test(ua);
  var ios = /iPhone|iPad|iPod/.test(ua);
  if (!android && !ios) return;
  if (runs()) return;
  window.__dwOldWebView = true;
  // Written by scripts/i18n.mjs from src/i18n/catalog/native.ts.
  var TEXTS = {"en":{"android":"Update Android System WebView","ios":"Update iOS","update":"Update"},"es":{"android":"Actualizar Android System WebView","ios":"Actualiza iOS","update":"Actualizar"},"pt-BR":{"android":"Atualizar o Android System WebView","ios":"Atualize o iOS","update":"Atualizar"},"de":{"android":"Android System WebView aktualisieren","ios":"iOS aktualisieren","update":"Aktualisieren"},"fr":{"android":"Mettre à jour Android System WebView","ios":"Mettez iOS à jour","update":"Mettre à jour"},"it":{"android":"Aggiorna Android System WebView","ios":"Aggiorna iOS","update":"Aggiorna"},"pl":{"android":"Zaktualizuj Android System WebView","ios":"Zaktualizuj iOS","update":"Zaktualizuj"},"ru":{"android":"Обновите Android System WebView","ios":"Обновите iOS","update":"Обновить"},"uk":{"android":"Оновіть Android System WebView","ios":"Оновіть iOS","update":"Оновити"},"tr":{"android":"Android System WebView uygulamasını güncelleyin","ios":"iOS’u güncelleyin","update":"Güncelle"},"zh-Hans":{"android":"请更新 Android System WebView","ios":"请更新 iOS","update":"更新"},"ja":{"android":"Android System WebViewを更新","ios":"iOSを更新","update":"更新"},"ko":{"android":"Android System WebView 업데이트","ios":"iOS 업데이트","update":"업데이트"},"ar":{"android":"حدّث Android System WebView","ios":"حدّث iOS","update":"تحديث"}};
  if (document.body) show();
  else document.addEventListener("DOMContentLoaded", show);

  function runs() {
    if (window.__dwSyntax !== true) return false;
    if (typeof Array.prototype.toSorted !== "function") return false;
    var css = window.CSS;
    return !!(css && css.supports && css.supports("color", "color-mix(in srgb, red, blue)"));
  }

  // The first of the phone's languages there are texts in; English otherwise.
  function language() {
    var wanted = navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language || "en"];
    for (var i = 0; i < wanted.length; i++) {
      var tag = String(wanted[i]).toLowerCase();
      // No Traditional Chinese texts: not the Simplified ones.
      if (/^zh-(hant|tw|hk|mo)/.test(tag)) continue;
      for (var known in TEXTS) if (known.split("-")[0].toLowerCase() === tag.split("-")[0]) return known;
    }
    return "en";
  }

  function show() {
    var lang = language();
    var texts = TEXTS[lang];
    var dark = !!(window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
    var page = document.createElement("div");
    page.setAttribute("data-testid", "webview-floor");
    page.setAttribute("role", "alert");
    page.setAttribute("lang", lang);
    page.setAttribute("dir", lang === "ar" ? "rtl" : "ltr");
    set(page, {
      position: "fixed",
      top: "0",
      right: "0",
      bottom: "0",
      left: "0",
      zIndex: "2147483647",
      display: "flex",
      flexDirection: "column",
      alignItems: "center",
      justifyContent: "center",
      padding: "24px",
      boxSizing: "border-box",
      background: dark ? "#0D0D0F" : "#F7F7F7",
      color: dark ? "#F2F2F7" : "#191C1F",
      fontFamily: "Roboto, -apple-system, 'Segoe UI', sans-serif",
      textAlign: "center"
    });
    var line = document.createElement("p");
    line.appendChild(document.createTextNode(android ? texts.android : texts.ios));
    set(line, { margin: "0", fontSize: "22px", lineHeight: "1.3", fontWeight: "500", maxWidth: "100%", wordWrap: "break-word" });
    page.appendChild(line);
    if (android) {
      var button = document.createElement("button");
      button.type = "button";
      button.setAttribute("data-testid", "webview-floor-update");
      button.appendChild(document.createTextNode(texts.update));
      set(button, {
        marginTop: "24px",
        minHeight: "48px",
        padding: "12px 32px",
        border: "0",
        borderRadius: "24px",
        background: dark ? "#136AD3" : "#0665CD",
        color: "#FFFFFF",
        fontFamily: "inherit",
        fontSize: "17px",
        fontWeight: "600"
      });
      button.onclick = update;
      page.appendChild(button);
    }
    document.body.appendChild(page);
    // The system bars' icons to match the page: a web view this old may answer light to
    // prefers-color-scheme while the phone, and so its bars, are dark.
    call("device_set_status_bar", { style: dark ? "light" : "dark" });
    // Lift the launch cover after two frames, with a timer in case frames are paused.
    whenDrawn(function () {
      call("startup_mark", { mark: "ready" });
    });
  }

  function whenDrawn(then) {
    var sent = false;
    function ready() {
      if (sent) return;
      sent = true;
      then();
    }
    window.setTimeout(ready, 32);
    if (window.requestAnimationFrame) {
      window.requestAnimationFrame(function () {
        window.requestAnimationFrame(ready);
      });
    }
  }

  function update() {
    call("open_project_link", { link: "webViewUpdate" });
  }

  function call(command, args) {
    var tauri = window.__TAURI_INTERNALS__;
    if (!tauri || !tauri.invoke) return;
    var done = tauri.invoke(command, args);
    if (done && done.then) done.then(null, function () {});
  }

  function set(element, styles) {
    for (var name in styles) element.style[name] = styles[name];
  }
})();
