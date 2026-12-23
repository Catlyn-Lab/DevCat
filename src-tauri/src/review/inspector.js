(function (CONFIG) {
  "use strict";
  // Page-review inspector. One expression: Rust appends `(<config json>)` and injects it.
  // With CONFIG.test the pure `lib` is returned and nothing else happens.

  var MARK = "devcat-review-marked";

  function cssEscape(s) {
    if (typeof CSS !== "undefined" && CSS && typeof CSS.escape === "function") return CSS.escape(s);
    s = String(s);
    var out = "";
    for (var i = 0; i < s.length; i++) {
      var ch = s.charAt(i), c = s.charCodeAt(i);
      if (c === 0) out += "\uFFFD";
      else if (c < 0x20 || c === 0x7f) out += "\\" + c.toString(16) + " ";
      else if ((i === 0 && c >= 48 && c <= 57) || (i === 1 && c >= 48 && c <= 57 && s.charAt(0) === "-"))
        out += "\\3" + ch + " ";
      else if (i === 0 && ch === "-" && s.length === 1) out += "\\-";
      else if (c >= 0x80 || ch === "-" || ch === "_" || /[0-9A-Za-z]/.test(ch)) out += ch;
      else out += "\\" + ch;
    }
    return out;
  }

  function isJunkClass(name) {
    return (
      name === MARK ||
      /^(css|sc|jsx|svelte|emotion)-/.test(name) ||
      /^[a-z]{0,3}[A-Za-z0-9_-]*\d[A-Za-z0-9]{4,}$/.test(name)
    );
  }

  function isJunkId(id) {
    return (
      /^:.*:$/.test(id) || /^«.*»$/.test(id) ||
      /^(radix|headlessui)-/.test(id) ||
      /\d{5,}/.test(id) ||
      /(?=[a-f]*\d)[0-9a-f]{8,}/i.test(id)
    );
  }

  function classesOf(e) {
    var out = [];
    for (var i = 0; i < e.classList.length && out.length < 2; i++) {
      if (!isJunkClass(e.classList[i])) out.push(e.classList[i]);
    }
    return out;
  }

  // One step of the selector: #id, else up to two meaningful classes, else the tag; :nth-of-type
  // only when a sibling would match it too.
  function part(e) {
    var id = e.getAttribute("id"); // not e.id: <input name="id"> shadows it
    var cls = classesOf(e);
    var useId = id && !isJunkId(id);
    var s = useId ? "#" + cssEscape(id) : cls.length ? "." + cls.map(cssEscape).join(".") : e.localName;
    var sibs = e.parentElement ? Array.prototype.slice.call(e.parentElement.children) : [];
    var twins = sibs.filter(function (x) {
      if (x === e) return false;
      if (useId) return x.getAttribute("id") === id;
      if (!cls.length) return x.localName === e.localName;
      for (var i = 0; i < cls.length; i++) if (!hasClass(x, cls[i])) return false;
      return true;
    });
    if (twins.length) {
      var same = sibs.filter(function (x) { return x.localName === e.localName; });
      s += ":nth-of-type(" + (same.indexOf(e) + 1) + ")";
    }
    return s;
  }
  function hasClass(x, c) {
    for (var i = 0; i < x.classList.length; i++) if (x.classList[i] === c) return true;
    return false;
  }

  // Shortest selector unique within root: walk up only while it still matches more than one element.
  function selectorFor(el, root) {
    var parts = [];
    for (var e = el; e && e !== root; e = e.parentElement) {
      parts.unshift(part(e));
      if (root.querySelectorAll(parts.join(" ")).length <= 1) break;
    }
    // Cap at 300 by dropping leading parts, never by cutting inside one (an escape could break).
    while (parts.length > 1 && parts.join(" ").length > 300) parts.shift();
    var s = parts.join(" ");
    return s.length > 300 ? el.localName : s;
  }

  function visibleText(el) {
    var t = String(el.innerText || "").trim().split(/\r?\n/)[0].trim();
    if (!t) {
      var names = ["alt", "aria-label", "placeholder", "title"];
      for (var i = 0; i < names.length && !t; i++) t = String(el.getAttribute(names[i]) || "").trim();
    }
    var cps = Array.from(t); // by code point: never split a surrogate pair
    return cps.length > 40 ? cps.slice(0, 39).join("") + "…" : t;
  }

  // Absolute paths become relative to the project root, guessed as the parent of the last `/src/`.
  function rel(p) {
    p = String(p).replace(/\\/g, "/");
    var i = p.lastIndexOf("/src/");
    if (i >= 0) return p.slice(i + 1);
    return p;
  }
  function withLine(file, line) {
    return line ? rel(file) + ":" + line : rel(file);
  }

  function sourceOf(el) {
    try {
      var meta = el.__svelte_meta;
      if (meta && meta.loc && meta.loc.file) return withLine(meta.loc.file, meta.loc.line);

      for (var k in el) {
        if (k.indexOf("__reactFiber$") === 0) {
          var f = el[k];
          for (var n = 0; f && n < 5; n++, f = f._debugOwner) {
            var d = f._debugSource;
            if (d && d.fileName) return withLine(d.fileName, d.lineNumber);
          }
          break;
        }
      }

      var vue = el.__vueParentComponent;
      if (vue && vue.type && vue.type.__file) return rel(vue.type.__file);

      var a = el.getAttribute("data-source");
      if (a) return rel(a);
      var path = el.getAttribute("data-inspector-relative-path");
      if (path) return withLine(path, el.getAttribute("data-inspector-line"));
      a = el.getAttribute("data-locatorjs");
      if (a) return rel(a);
    } catch (_) {}
    return null;
  }

  // The page is on the review's site: its origin, or the same site after an http → https or
  // `www.` redirect (same port, same host otherwise). channel.rs `same_site` is the same rule.
  function sameSite(reviewOrigin, origin) {
    if (typeof reviewOrigin !== "string" || typeof origin !== "string") return false;
    if (reviewOrigin === origin) return true;
    var re = /^(https?):\/\/([^/:\[\]]+)(?::(\d+))?$/;
    var a = re.exec(reviewOrigin), b = re.exec(origin);
    if (!a || !b) return false;
    var schemeOk = a[1] === b[1] || (a[1] === "http" && b[1] === "https");
    var www = function (x, y) { return x.indexOf("www.") === 0 && x.slice(4) === y && y.indexOf(".") !== -1; };
    return schemeOk && (a[3] || "") === (b[3] || "") && (a[2] === b[2] || www(a[2], b[2]) || www(b[2], a[2]));
  }

  // What an agent reads (`review_read`): the visible page as short lines, each control with a
  // selector `review_act` accepts. Pure: only the DOM it's given.
  function squash(t, max) {
    var cps = Array.from(String(t == null ? "" : t).replace(/\s+/g, " ").trim());
    return cps.length > max ? cps.slice(0, max - 1).join("") + "…" : cps.join("");
  }
  // Fields whose value never leaves the page, only whether there is one.
  function isSecretField(e) {
    var a = function (n) { return String(e.getAttribute(n) || ""); };
    return a("type").toLowerCase() === "password" || /password|one-time-code|^cc-/i.test(a("autocomplete")) ||
      /pass|pwd|secret|token|otp|cvv|cvc|card|csrf|xsrf|(api|access|auth).?key|\bpin\b/i.test(a("name") + " " + a("id"));
  }
  function labelOf(e) {
    var t = "";
    try { if (e.labels && e.labels.length) t = e.labels[0].innerText; } catch (_) {}
    var names = ["aria-label", "placeholder", "title", "name"];
    for (var i = 0; i < names.length && !String(t || "").trim(); i++) t = e.getAttribute(names[i]);
    return squash(t, 80);
  }
  // `selectorFor`, or the whole path of tags when another element matches that first.
  function agentSelector(e, root) {
    var s = selectorFor(e, root), found = null;
    try { found = root.querySelector(s); } catch (_) {}
    if (found === e) return s;
    var parts = [];
    for (var n = e; n && n !== root; n = n.parentElement) {
      var i = 1;
      for (var p = n.previousElementSibling; p; p = p.previousElementSibling) if (p.localName === n.localName) i++;
      parts.unshift(cssEscape(n.localName) + ":nth-of-type(" + i + ")");
    }
    return parts.join(" > ");
  }
  var SKIPPED = { script: 1, style: 1, noscript: 1, template: 1, svg: 1, canvas: 1, video: 1, audio: 1, object: 1 };
  var CONTROL_ROLE = /^(button|link|tab|menuitem|menuitemcheckbox|menuitemradio|checkbox|switch|radio|option|combobox|textbox|searchbox|slider|treeitem)$/;
  function controlLine(e, root) {
    var tag = e.localName, role = String(e.getAttribute("role") || "").toLowerCase();
    var off = e.disabled === true || e.getAttribute("aria-disabled") === "true" ? " (disabled)" : "";
    var at = function () { return "  `" + agentSelector(e, root) + "`"; };
    if (tag === "input" || tag === "textarea" || tag === "select") {
      var type = tag === "input" ? String(e.type || "text").toLowerCase() : tag;
      if (type === "hidden") return null;
      if (type === "submit" || type === "button" || type === "reset" || type === "image") {
        return "[button] " + JSON.stringify(squash(e.value || labelOf(e) || type, 80)) + off + at();
      }
      var v;
      if (type === "checkbox" || type === "radio") v = e.checked ? "checked" : "not checked";
      // (null: empty; undefined: not told. No colon then: redact.rs hides what follows `"password":`)
      else if (isSecretField(e)) v = e.value ? undefined : null;
      else if (tag === "select") v = JSON.stringify(squash(e.selectedOptions && e.selectedOptions[0] ? e.selectedOptions[0].innerText : e.value, 80));
      else v = e.value ? JSON.stringify(squash(e.value, 80)) : null;
      var opts = "";
      if (tag === "select" && e.options) {
        var names = [];
        for (var i = 0; i < e.options.length && i < 12; i++) names.push(squash(e.options[i].innerText, 40));
        opts = " options: " + names.join(" | ") + (e.options.length > 12 ? " | …" : "");
      }
      return "[field " + type + "] " + JSON.stringify(labelOf(e)) + (v === null ? " (empty)" : v === undefined ? " (filled in, its value stays hidden)" : ": " + v) + opts + off + at();
    }
    if (tag === "a" && e.hasAttribute("href")) {
      return "[link] " + JSON.stringify(squash(e.innerText || labelOf(e), 80)) + " → " + squash(e.getAttribute("href"), 200) + at();
    }
    if (tag === "button" || tag === "summary" || CONTROL_ROLE.test(role) || e.isContentEditable === true && (!e.parentElement || e.parentElement.isContentEditable !== true)) {
      var state = "", names2 = ["aria-expanded", "aria-selected", "aria-checked", "aria-pressed"];
      for (var j = 0; j < names2.length; j++) if (e.getAttribute(names2[j]) === "true") state += " (" + names2[j].slice(5) + ")";
      return "[" + (role || (tag === "button" || tag === "summary" ? "button" : "editable")) + "] " + JSON.stringify(squash(e.innerText || labelOf(e), 80)) + state + off + at();
    }
    return null;
  }
  // `o`: { style: getComputedStyle, skip: our own host, maxChars, maxNodes }.
  function outline(root, o) {
    var lines = [], chars = 0, seen = 0, cut = false;
    function add(depthText) {
      if (chars + depthText.length + 1 > o.maxChars) { cut = true; return; }
      chars += depthText.length + 1;
      lines.push(depthText);
    }
    function walk(e, told) {
      if (cut || e === o.skip || SKIPPED[e.localName]) return;
      if (++seen > o.maxNodes) { cut = true; return; }
      var cs = o.style(e) || {};
      if (cs.display === "none") return;
      var shown = cs.visibility !== "hidden" && cs.visibility !== "collapse";
      if (shown) {
        var tag = e.localName;
        var line = controlLine(e, root);
        if (line) {
          add(line);
          if (tag === "select" || tag === "textarea") return;
          told = true;
        } else if (tag === "iframe") {
          add("[iframe] " + squash(e.getAttribute("src"), 200) + " (not read)");
          return;
        } else if (!told && /^h[1-6]$/.test(tag)) {
          var ht = squash(e.innerText, 200);
          if (ht) add("######".slice(0, +tag.charAt(1)) + " " + ht + "  `" + agentSelector(e, root) + "`");
          told = true;
        } else if (!told && tag === "img") {
          var alt = squash(e.getAttribute("alt"), 80);
          if (alt) add("[image] " + JSON.stringify(alt));
        } else if (!told) {
          var own = false;
          for (var c = e.firstChild; c && !own; c = c.nextSibling) own = c.nodeType === 3 && /\S/.test(c.nodeValue || "");
          if (own) {
            var t = squash(e.innerText, 300);
            if (t) add(t);
            told = true;
          }
        }
      }
      for (var k = e.firstElementChild; k && !cut; k = k.nextElementSibling) walk(k, told);
    }
    walk(root.body || root, false);
    return { lines: lines, cut: cut };
  }

  var lib = {
    sameSite: sameSite,
    isJunkClass: isJunkClass,
    isJunkId: isJunkId,
    selectorFor: selectorFor,
    visibleText: visibleText,
    cssEscape: cssEscape,
    sourceOf: sourceOf,
    outline: outline,
    isSecretField: isSecretField,
    agentSelector: agentSelector,
  };
  if (CONFIG && CONFIG.test === true) return lib;

  // ---------------------------------------------------------------------------------------------
  // The overlay. The page is untrusted: everything here lives in one closed shadow root, nothing
  // is read from the page except the DOM it shows, and the secret never leaves this closure.
  var W = window, D = document;
  var loc = W.location;
  var prefix = typeof CONFIG.pagePrefix === "string" ? CONFIG.pagePrefix : "";
  // a file review is on the file server's exact origin; a web review follows https / www. redirects
  if (!loc || !(prefix ? loc.origin === CONFIG.origin : sameSite(CONFIG.origin, loc.origin))) return undefined;
  if (prefix && String(loc.pathname).indexOf(prefix) !== 0) return undefined;
  var internals = W.__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== "function") return undefined;
  var rawInvoke = internals.invoke.bind(internals); // before the page's scripts can swap it
  // Natives we rely on, taken now so the page can't swap them later.
  var createEl = D.createElement.bind(D);
  var queryOne = D.querySelector.bind(D);
  var getCS = W.getComputedStyle.bind(W);
  var raf = W.requestAnimationFrame.bind(W);
  var setT = W.setTimeout.bind(W), clearT = W.clearTimeout.bind(W);
  var MO = W.MutationObserver, SheetCtor = W.CSSStyleSheet;
  var attachFn = W.Element && W.Element.prototype && W.Element.prototype.attachShadow;
  var reappended = 0, sheetOk = false;
  var review = CONFIG.review, secret = CONFIG.secret;
  var notes = cleanNotes(CONFIG.notes);
  CONFIG = null;

  // A new window (a target=_blank link, Ctrl / Shift / middle click on a link, window.open) opens a
  // new review tab. The webview reports it to DevCat too, but WebView2 doesn't always, so on the
  // review's own site the inspector reports it itself and the page gets no native window (DevCat
  // checks the address and opens at most one tab a second either way).
  var URLCtor = W.URL, nativeOpen = W.open;
  function webAddress(raw) {
    try {
      var u = new URLCtor(String(raw), String(W.location.href));
      return u.protocol === "http:" || u.protocol === "https:" ? String(u.href) : null;
    } catch (_) { return null; }
  }
  function openTab(url) {
    try {
      Promise.resolve(rawInvoke("plugin:devcat-review|msg", { review: review, secret: secret, msg: { kind: "newWindow", url: url } }))
        .catch(function () {});
    } catch (_) {}
  }
  // window.open(url) / window.open(url, "_blank"): a named target or no address (opened empty,
  // then filled) goes the native way.
  if (typeof nativeOpen === "function") {
    W.open = function (url, target) {
      var t = target == null ? "" : String(target).trim().toLowerCase();
      var to = url == null || url === "" ? null : webAddress(url);
      if (to && (t === "" || t === "_blank")) { openTab(to); return null; }
      return nativeOpen.apply(W, arguments);
    };
  }
  function linkOf(el) {
    for (var n = el; n; n = n.parentNode || (n.nodeType === 11 ? n.host : null)) {
      if (n.nodeType === 1 && (n.localName === "a" || n.localName === "area") && n.hasAttribute("href")) return n;
    }
    return null;
  }
  // after the page's own handlers (bubbling to window), so its click handlers run first and a
  // link the page handles itself (preventDefault) is left alone. A plugin script registered before
  // this one would run first too: the opener plugin's link-click script did, taking every new-tab
  // click, so it stays off (`lib.rs`).
  function onLinkClick(e) {
    if (inspect && !acting || e.defaultPrevented) return;
    var a = linkOf(e.target);
    if (!a || a.hasAttribute("download")) return;
    var t = String(a.getAttribute("target") || "").trim().toLowerCase();
    var newTab = e.type === "auxclick"
      ? e.button === 1
      : e.button === 0 && (t === "_blank" || e.ctrlKey || e.metaKey || e.shiftKey);
    if (!newTab) return;
    var to = webAddress(a.href);
    if (!to) return;
    e.preventDefault();
    openTab(to);
  }

  var inspect = false, hovered = null, host = null, shadow = null;
  var hoverBox, hoverLabel, pinLayer, hlBox, selBox, box, area, errLine, saveBtn;
  var boxTarget = null, entries = [], missingNow = [], shownPage = null;
  var queued = false, helloTimer = 0, domTimer = 0, highlighted = null;
  var reported = null; // the `missing` list DevCat last heard, as text
  var acting = false; // an agent's own click or key is on its way: Inspect leaves it alone
  var agentMark = null; // the element an agent points at (`review_act` highlight)

  function pageName() {
    var p = String(W.location.pathname);
    if (prefix && p.indexOf(prefix) === 0) p = p.slice(prefix.length);
    return p.slice(0, 500);
  }

  function cleanNotes(list) {
    var out = [];
    if (!Array.isArray(list)) return out;
    for (var i = 0; i < list.length && out.length < 5000; i++) {
      var x = list[i];
      if (x && typeof x.n === "number" && typeof x.page === "string" && typeof x.selector === "string") {
        out.push({ n: x.n, page: x.page, selector: x.selector, comment: String(x.comment == null ? "" : x.comment) });
      }
    }
    return out;
  }

  function send(msg) {
    try {
      return Promise.resolve(rawInvoke("plugin:devcat-review|msg", { review: review, secret: secret, msg: msg })).then(function (r) {
        if (r && Array.isArray(r.notes)) { notes = cleanNotes(r.notes); renderPins(); recheck(); }
        return r;
      });
    } catch (e) {
      return Promise.reject(e);
    }
  }

  function find(sel) {
    try { return queryOne(sel); } catch (_) { return null; }
  }

  var CSS =
    ":host{all:initial}" +
    "*{box-sizing:border-box;font:12px/1.4 system-ui,-apple-system,'Segoe UI',sans-serif}" +
    ".hv{position:fixed;left:0;top:0;pointer-events:none;border:2px solid #2563eb;background:rgba(37,99,235,.12);border-radius:2px;display:none}" +
    ".hl{position:fixed;left:0;top:0;pointer-events:none;border:2px solid #f59e0b;background:rgba(245,158,11,.14);border-radius:2px;display:none}" +
    ".sel{position:fixed;left:0;top:0;pointer-events:none;border:2px solid #10b981;background:rgba(16,185,129,.16);border-radius:2px;box-shadow:0 0 0 2px rgba(16,185,129,.35);display:none}" +
    ".lb{position:fixed;left:0;top:0;pointer-events:none;background:#111827;color:#fff;padding:2px 6px;border-radius:3px;white-space:nowrap;display:none;max-width:90vw;overflow:hidden;text-overflow:ellipsis}" +
    ".pin{position:fixed;left:0;top:0;width:20px;height:20px;border-radius:50%;background:#2563eb;color:#fff;font-weight:700;font-size:11px;line-height:20px;text-align:center;pointer-events:auto;box-shadow:0 1px 4px rgba(0,0,0,.4)}" +
    ".pin.on{background:#f59e0b}" +
    ".box{position:fixed;left:0;top:0;width:300px;background:#fff;color:#111827;border:1px solid #d1d5db;border-radius:8px;padding:8px;pointer-events:auto;box-shadow:0 6px 24px rgba(0,0,0,.3);display:none}" +
    ".box textarea{display:block;width:100%;height:72px;resize:none;border:1px solid #d1d5db;border-radius:4px;padding:4px 6px;color:#111827;background:#fff}" +
    ".row{display:flex;align-items:center;gap:6px;margin-top:6px}" +
    ".row span{flex:1;color:#6b7280;font-size:11px}" +
    ".row .err{color:#b91c1c}" +
    ".row button{border:1px solid #d1d5db;background:#f9fafb;color:#111827;border-radius:4px;padding:3px 10px;cursor:pointer}" +
    ".row button.go{background:#2563eb;border-color:#2563eb;color:#fff}";

  // Without constructable stylesheets (or when a strict CSP blocks <style>) the critical properties go
  // through CSSOM (el.style), which a CSP allows.
  var FONT = "font:12px/1.4 system-ui,-apple-system,sans-serif;box-sizing:border-box;";
  var INLINE = {
    hv: "position:fixed;left:0;top:0;pointer-events:none;border:2px solid #2563eb;background:rgba(37,99,235,.12);display:none;" + FONT,
    hl: "position:fixed;left:0;top:0;pointer-events:none;border:2px solid #f59e0b;background:rgba(245,158,11,.14);display:none;" + FONT,
    sel: "position:fixed;left:0;top:0;pointer-events:none;border:2px solid #10b981;background:rgba(16,185,129,.16);display:none;" + FONT,
    lb: "position:fixed;left:0;top:0;pointer-events:none;background:#111827;color:#fff;padding:2px 6px;white-space:nowrap;display:none;" + FONT,
    pin: "position:fixed;left:0;top:0;width:20px;height:20px;border-radius:50%;background:#2563eb;color:#fff;font-weight:700;font-size:11px;line-height:20px;text-align:center;pointer-events:auto;" + FONT,
    box: "position:fixed;left:0;top:0;width:300px;background:#fff;color:#111827;border:1px solid #d1d5db;padding:8px;pointer-events:auto;display:none;" + FONT,
    row: "display:flex;align-items:center;margin-top:6px;" + FONT,
  };
  function h(tag, cls, parent, text) {
    var n = createEl(tag);
    if (cls) n.className = cls;
    if (!sheetOk && cls && INLINE[cls]) n.style.cssText = INLINE[cls];
    if (text != null) n.textContent = text;
    if (parent) parent.appendChild(n);
    return n;
  }

  function rectOf(e) {
    try { return e.getBoundingClientRect(); } catch (_) { return { left: 0, top: 0, width: 0, height: 0 }; }
  }
  function frame(boxEl, r) {
    boxEl.style.transform = "translate(" + r.left + "px," + r.top + "px)";
    boxEl.style.width = Math.max(0, r.width) + "px";
    boxEl.style.height = Math.max(0, r.height) + "px";
    boxEl.style.display = "block";
  }

  function describe(e) {
    var r = rectOf(e), cs = getCS(e);
    var cls = classesOf(e);
    return e.localName + (cls.length ? "." + cls.join(".") : "") + " " + Math.round(r.width) + " × " + Math.round(r.height) +
      " · " + (cs.fontSize || "") + " " + (cs.color || "");
  }

  function drawHover() {
    if (!inspect || !hovered || !hovered.isConnected) { hoverBox.style.display = "none"; hoverLabel.style.display = "none"; return; }
    var r = rectOf(hovered);
    // The element a note is being written on has its own (green) frame: don't cover it in blue.
    if (hovered === boxTarget) hoverBox.style.display = "none"; else frame(hoverBox, r);
    hoverLabel.textContent = describe(hovered);
    hoverLabel.style.display = "block";
    var top = r.top >= 24 ? r.top - 22 : Math.min(r.top + r.height + 4, W.innerHeight - 24);
    hoverLabel.style.transform = "translate(" + Math.max(4, Math.min(r.left, W.innerWidth - 120)) + "px," + Math.max(2, top) + "px)";
  }

  function setHover(e) {
    if (e && (e === host || e.nodeType !== 1)) return;
    hovered = e;
    drawHover();
  }

  function styleString(e) {
    var r = rectOf(e), cs = getCS(e);
    return Math.round(r.width) + "×" + Math.round(r.height) + ", " + cs.fontSize + "/" + cs.fontWeight + ", color " + cs.color +
      ", bg " + cs.backgroundColor + ", pad " + cs.padding;
  }

  // Comment box ---------------------------------------------------------------------------------
  function placeBox() {
    if (!boxTarget || box.style.display === "none") { selBox.style.display = "none"; return; }
    var r = rectOf(boxTarget), bw = 300, bh = box.offsetHeight || 150;
    var x = Math.max(8, Math.min(r.left, W.innerWidth - bw - 8));
    var y = r.top + r.height + 8;
    if (y + bh > W.innerHeight) y = Math.max(8, r.top - bh - 8);
    box.style.transform = "translate(" + x + "px," + y + "px)";
    if (boxTarget.isConnected) frame(selBox, r); else selBox.style.display = "none";
  }
  function openBox(e) {
    boxTarget = e;
    errLine.textContent = "⌘/Ctrl+Enter saves · Esc cancels";
    errLine.className = "";
    saveBtn.disabled = false;
    box.style.display = "block";
    placeBox();
    drawHover();
    area.focus();
  }
  function closeBox() {
    boxTarget = null;
    area.value = "";
    box.style.display = "none";
    selBox.style.display = "none";
    drawHover();
  }
  function saveBox() {
    var text = String(area.value || "").trim();
    var e = boxTarget;
    if (!text || !e) return;
    saveBtn.disabled = true;
    var msg = {
      kind: "add",
      page: pageName(),
      width: Math.round(W.innerWidth),
      selector: e === D.documentElement ? "html" : selectorFor(e, D.documentElement),
      text: visibleText(e),
      source: sourceOf(e),
      style: styleString(e),
      comment: text,
    };
    send(msg).then(closeBox, function () {
      saveBtn.disabled = false;
      errLine.textContent = "Couldn't save. Try again.";
      errLine.className = "err";
    });
  }

  // Pins ----------------------------------------------------------------------------------------
  function renderPins() {
    if (!pinLayer) return;
    while (pinLayer.firstChild) pinLayer.removeChild(pinLayer.firstChild);
    entries = []; missingNow = []; 
    shownPage = pageName();
    for (var i = 0; i < notes.length; i++) {
      var note = notes[i];
      if (note.page !== shownPage) continue;
      var e = find(note.selector);
      if (!e) { missingNow.push(note.n); continue; }
      var pin = h("div", "pin", pinLayer, String(note.n));
      pin.setAttribute("title", note.comment.slice(0, 200));
      entries.push({ n: note.n, sel: note.selector, el: e, pin: pin });
    }
    place();
  }

  function entryFor(n) {
    for (var i = 0; i < entries.length; i++) if (entries[i].n === n) return entries[i];
    return null;
  }

  function place() {
    if (pageName() !== shownPage) { renderPins(); return; }
    for (var i = 0; i < entries.length; i++) {
      var en = entries[i];
      if (!en.el.isConnected) en.el = find(en.sel) || en.el;
      var r = rectOf(en.el);
      en.pin.style.display = en.el.isConnected && (r.width || r.height) ? "block" : "none";
      en.pin.style.transform = "translate(" + Math.max(2, r.left - 10) + "px," + Math.max(2, r.top - 10) + "px)";
      en.pin.className = en.n === highlighted ? "pin on" : "pin";
      if (!sheetOk) en.pin.style.background = en.n === highlighted ? "#f59e0b" : "#2563eb";
    }
    var he = highlighted == null ? (agentMark ? { el: agentMark } : null) : entryFor(highlighted);
    if (he && he.el.isConnected) frame(hlBox, rectOf(he.el)); else hlBox.style.display = "none";
    drawHover();
    placeBox();
  }

  function schedule() {
    if (queued) return;
    queued = true;
    raf(function () { queued = false; place(); });
  }

  function hello() {
    renderPins();
    reported = missingNow.join(",");
    send({ kind: "hello", page: pageName(), width: Math.round(W.innerWidth), height: Math.round(W.innerHeight), missing: missingNow.slice() })
      .catch(function () {});
  }

  // The notes changed under the pins (a reply, or DevCat's list): tell DevCat when that changed
  // which ones are missing. After a reload the first hello only knew the notes the page opened with.
  function recheck() {
    if (reported !== null && missingNow.join(",") !== reported) hello();
  }

  // The page changed its DOM or its URL (an SPA rendering late, pushState): pins and the missing
  // list follow, at most once per 250 ms. A timer, not a loop: nothing runs while the page is still.
  function domChanged() {
    if (domTimer) return;
    domTimer = setT(function () { domTimer = 0; renderPins(); recheck(); }, 250);
  }
  // Mutation records that are only our host moving (or anything under it) aren't the page's.
  function pageMutated(recs) {
    for (var i = 0; i < recs.length; i++) {
      var r = recs[i];
      if (r.target === host) continue;
      var nodes = Array.prototype.slice.call(r.addedNodes || []).concat(Array.prototype.slice.call(r.removedNodes || []));
      if (!nodes.length) return true;
      for (var j = 0; j < nodes.length; j++) if (nodes[j] !== host) return true;
    }
    return false;
  }
  function wrapHistory() {
    var hist = W.history;
    if (!hist) return;
    ["pushState", "replaceState"].forEach(function (name) {
      var orig = hist[name];
      if (typeof orig !== "function") return;
      try {
        hist[name] = function () {
          var out = orig.apply(this, arguments);
          domChanged();
          return out;
        };
      } catch (_) {}
    });
  }

  // Inspect mode --------------------------------------------------------------------------------
  // Non-passive, so it only exists while inspecting: otherwise touch scrolling would wait on us.
  var touching = false;
  function setTouch(on) {
    if (on === touching || !W) return;
    touching = on;
    if (on) W.addEventListener("touchstart", swallow, { capture: true, passive: false });
    else W.removeEventListener("touchstart", swallow, { capture: true });
  }
  function setInspect(on) {
    inspect = !!on;
    setTouch(inspect);
    if (!inspect) { hovered = null; closeBox(); }
    drawHover();
  }

  function typing(t) {
    if (!t || t.nodeType !== 1) return false;
    var n = t.localName;
    return n === "input" || n === "textarea" || n === "select" || t.isContentEditable === true;
  }

  function onMove(e) {
    if (!inspect || acting || e.target === host) return;
    setHover(e.target);
  }
  function onOut(e) {
    if (inspect && e.relatedTarget == null && e.target !== host) { hovered = null; drawHover(); }
  }
  function swallow(e) {
    if (!inspect || acting || e.target === host) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.stopImmediatePropagation) e.stopImmediatePropagation();
  }
  function onClick(e) {
    if (!inspect || acting || e.target === host) return;
    swallow(e);
    if (boxTarget && String(area.value || "").trim()) return; // keep the draft on its element
    var t = hovered && hovered.isConnected ? hovered : e.target;
    if (t && t.nodeType === 1) { setHover(t); openBox(t); }
  }
  function onBoxKey(e) {
    if (e.target !== host) return;
    if (e.stopImmediatePropagation) e.stopImmediatePropagation();
    if (e.type !== "keydown") return;
    if (e.key === "Escape") { e.preventDefault(); closeBox(); }
    else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); saveBox(); }
  }
  function onKey(e) {
    if (acting || e.target === host || e.metaKey || e.ctrlKey || e.altKey) return;
    if (typing(e.target)) return;
    if (e.key === "i" || e.key === "I") { e.preventDefault(); setInspect(!inspect); }
    else if (e.key === "Escape" && inspect) { e.preventDefault(); setInspect(false); }
    else if (e.key === "ArrowUp" && inspect && hovered) {
      var p = hovered.parentElement;
      if (p) { e.preventDefault(); setHover(p); }
    }
  }

  // Agent -----------------------------------------------------------------------------------------
  // `review_read` and `review_act` (review/agent.rs): DevCat asks with a request id and the page
  // answers with a `result` message. Everything answered is data from an untrusted page to DevCat.
  var MAX_ANSWER = 40000;
  function answer(req, ok, value) {
    try {
      Promise.resolve(rawInvoke("plugin:devcat-review|msg", { review: review, secret: secret, msg: { kind: "result", req: req, ok: ok, value: value } }))
        .catch(function () {});
    } catch (_) {}
  }
  function why(e) { return String((e && e.name ? e.name + ": " : "") + (e && e.message || e)).slice(0, 1000); }
  function fail(m) { var e = new Error(m); e.name = ""; throw e; }
  function need(sel) {
    if (typeof sel !== "string" || !sel.trim()) fail("Give the element's `selector` (review_read lists them).");
    var e = null;
    try { e = queryOne(sel); } catch (_) { fail("Not a CSS selector: " + sel.slice(0, 200)); }
    if (!e || e === host) fail("No element on the page matches " + sel.slice(0, 200) + ". Read the page again: it may have changed.");
    return e;
  }
  function where() {
    var root = D.documentElement;
    return { url: String(W.location.href), title: squash(D.title, 200), width: Math.round(W.innerWidth), height: Math.round(W.innerHeight),
      scrollY: Math.round(W.scrollY || 0), pageHeight: Math.round(root ? root.scrollHeight || 0 : 0) };
  }
  function intoView(e) { try { e.scrollIntoView({ block: "center", inline: "nearest" }); } catch (_) {} }
  function fire(e, Ctor, type, init) {
    init = init || {};
    init.bubbles = true; init.cancelable = true; init.composed = true; init.view = W;
    var C = typeof W[Ctor] === "function" ? W[Ctor] : W.Event;
    return e.dispatchEvent(new C(type, init));
  }
  var STYLES = ["display", "position", "box-sizing", "margin", "padding", "color", "background-color", "background-image", "font-family", "font-size", "font-weight",
    "line-height", "letter-spacing", "text-align", "border", "border-radius", "box-shadow", "opacity", "visibility", "overflow", "z-index", "flex", "flex-direction",
    "align-items", "justify-content", "gap", "grid-template-columns", "transform", "cursor", "pointer-events"];
  var ops = {
    where: function () { return { page: where() }; },
    snapshot: function (a) {
      var o = outline(D.documentElement, { style: getCS, skip: host, maxChars: Math.max(500, Math.min(+a.maxChars || 16000, 20000)), maxNodes: 8000 });
      var out = { page: where(), lines: o.lines, cut: o.cut };
      if (a.styles) {
        var e = need(a.styles), cs = getCS(e), r = rectOf(e), st = {};
        for (var i = 0; i < STYLES.length; i++) st[STYLES[i]] = squash(cs.getPropertyValue(STYLES[i]), 300);
        out.styles = { selector: a.styles, x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height), computed: st };
      }
      return out;
    },
    click: function (a) {
      var e = need(a.selector);
      if (e.disabled === true) fail("That control is disabled.");
      intoView(e);
      var r = rectOf(e), x = r.left + r.width / 2, y = r.top + r.height / 2, over = null;
      if (!r.width && !r.height) fail("That element isn't shown on the page.");
      try { over = D.elementFromPoint(x, y); } catch (_) {}
      var covered = over && over !== host && over !== e && !e.contains(over) && !over.contains(e) ? agentSelector(over, D.documentElement) : null;
      var at = { clientX: x, clientY: y, button: 0, detail: 1 };
      acting = true;
      try {
        fire(e, "PointerEvent", "pointerdown", at);
        fire(e, "MouseEvent", "mousedown", at);
        try { if (typeof e.focus === "function") e.focus({ preventScroll: true }); } catch (_) {}
        fire(e, "PointerEvent", "pointerup", at);
        fire(e, "MouseEvent", "mouseup", at);
        if (typeof e.click === "function") e.click(); else fire(e, "MouseEvent", "click", at);
      } finally { acting = false; }
      return { covered: covered };
    },
    type: function (a) {
      var e = need(a.selector), tag = e.localName, text = String(a.text == null ? "" : a.text);
      if (e.disabled === true || e.readOnly === true) fail("That field can't be changed (disabled or read-only).");
      var kind = tag === "input" ? String(e.type || "text").toLowerCase() : tag;
      if (kind === "file") fail("Files can't be chosen for a page: the user does that.");
      if (kind === "checkbox" || kind === "radio") fail("Click a checkbox or radio button instead of typing into it.");
      intoView(e);
      acting = true;
      try {
        try { e.focus({ preventScroll: true }); } catch (_) {}
        if (tag === "select") {
          var hit = null;
          for (var i = 0; i < e.options.length; i++) {
            if (e.options[i].value === text || squash(e.options[i].innerText, 1000) === squash(text, 1000)) { hit = e.options[i]; break; }
          }
          if (!hit) fail("The list has no option " + JSON.stringify(text.slice(0, 80)) + ".");
          e.value = hit.value;
        } else if (tag === "input" || tag === "textarea") {
          // the prototype's setter: React and others watch the element's own `value`
          var proto = tag === "input" ? W.HTMLInputElement : W.HTMLTextAreaElement;
          var d = proto && Object.getOwnPropertyDescriptor(proto.prototype, "value");
          if (d && d.set) d.set.call(e, text); else e.value = text;
        } else if (e.isContentEditable === true) {
          e.textContent = text;
        } else fail("That element isn't a field to type into.");
        fire(e, "InputEvent", "input", { data: text, inputType: "insertText" });
        fire(e, "Event", "change");
        if (a.submit === true) {
          var enter = { key: "Enter", code: "Enter", keyCode: 13, which: 13 };
          var go = fire(e, "KeyboardEvent", "keydown", enter);
          fire(e, "KeyboardEvent", "keyup", enter);
          if (go && tag === "input" && e.form) { if (e.form.requestSubmit) e.form.requestSubmit(); else e.form.submit(); }
        }
      } finally { acting = false; }
      return {};
    },
    scroll: function (a) {
      if (a.selector) intoView(need(a.selector));
      else if (typeof a.y === "number" && isFinite(a.y)) W.scrollTo(0, a.y);
      else fail("Give a `selector` or `y` (pixels from the top).");
      return {};
    },
    highlight: function (a) {
      if (typeof a.n === "number") {
        var en = entryFor(a.n);
        if (!en) fail("Note " + a.n + " has no element on this page.");
        highlighted = a.n; agentMark = null;
        intoView(en.el);
      } else {
        agentMark = need(a.selector); highlighted = null;
        intoView(agentMark);
      }
      place();
      return {};
    },
  };
  function agentCall(call) {
    if (!call || typeof call.req !== "string") return;
    var op = Object.prototype.hasOwnProperty.call(ops, call.op) ? ops[call.op] : null;
    var out;
    try { if (!op) fail("Unknown request"); out = op(call.arg || {}); } catch (e) { answer(call.req, false, why(e)); return; }
    Promise.resolve(out).then(function (v) { answer(call.req, true, v); }, function (e) { answer(call.req, false, why(e)); });
  }
  // The value of an agent's JavaScript as JSON; what JSON can't hold as text.
  function jsonable(v) {
    if (v === undefined) return { value: null, note: "undefined" };
    if (v && v.nodeType === 1) return { value: agentSelector(v, D.documentElement), note: "an element, as its selector" };
    var text;
    try { text = JSON.stringify(v); } catch (_) {}
    if (typeof text !== "string") return { value: squash(String(v), 2000), note: "as text" };
    if (text.length > MAX_ANSWER) return { value: text.slice(0, MAX_ANSWER), note: "cut, as text" };
    return { value: JSON.parse(text) };
  }
  // DevCat runs an agent's JavaScript natively (a page's CSP doesn't stop it), as an expression and
  // then as statements: whichever parses first is run, the other finds its request taken.
  // The form that doesn't parse isn't the page's error: `false` comes before the forms, `null` after
  // them, and a SyntaxError between them reaches neither the page's handlers nor its log.
  var ranReq = null, trying = false;
  function agentRun(req, fn) {
    if (typeof req !== "string") return;
    trying = fn === false || trying && fn !== null;
    if (fn === false || ranReq === req) return;
    ranReq = req;
    if (typeof fn !== "function") { answer(req, false, "SyntaxError: the JavaScript can't be parsed"); return; }
    Promise.resolve().then(fn).then(jsonable).then(function (v) { answer(req, true, v); }, function (e) { answer(req, false, why(e)); });
  }

  // Console and network ---------------------------------------------------------------------------
  // What `review_console`, `review_network` and the tab's Console · Network drawer show: console
  // calls, uncaught errors, fetch / XMLHttpRequest and the resources the page loads, sent to DevCat
  // in batches (telemetry.rs keeps the last ones). Nothing here may change what the page sees: the
  // originals are called with the page's own arguments, and every hook's own work is in a try.
  var CLOCK = W.Date || Date, perf = W.performance, nativeFetch = W.fetch;
  var MAX_ENTRIES = 200, MAX_WEIGHT = 400000, MAX_BODY = 32768;
  var docId = newDoc(), pending = { console: [], network: [] }, weight = 0, lost = 0, teleTimer = 0, sending = null;
  var inflight = 0, lastNet = now(), brokenUrls = {}, resources = [];
  function newDoc() { return Math.random().toString(36).slice(2) + CLOCK.now().toString(36); }
  function now() { return CLOCK.now(); }
  function cutTo(s, max) { s = String(s); return s.length > max ? s.slice(0, max) + "…" : s; }
  function push(kind, e, size) {
    if (pending[kind].length >= MAX_ENTRIES || weight + size > MAX_WEIGHT) { lost++; return; }
    weight += size;
    pending[kind].push(e);
    later();
  }
  function later() { if (!teleTimer) teleTimer = setT(flush, 250); }
  function flush() {
    if (teleTimer) { clearT(teleTimer); teleTimer = 0; }
    takeResources();
    if (!pending.console.length && !pending.network.length && !lost) return sending || Promise.resolve();
    var msg = { kind: "telemetry", doc: docId, console: pending.console, network: pending.network, lost: lost };
    pending = { console: [], network: [] }; weight = 0; lost = 0;
    var before = sending;
    try {
      sending = Promise.resolve(rawInvoke("plugin:devcat-review|msg", { review: review, secret: secret, msg: msg })).then(function () {}, function () {});
    } catch (_) { return Promise.resolve(); }
    return before ? Promise.all([before, sending]) : sending;
  }

  // "file.js:12:3" of the first frame with a web address: ours have none (an injected script).
  function framesOf(stack, max) {
    var out = [], lines = String(stack || "").split("\n");
    for (var i = 0; i < lines.length && out.length < max; i++) {
      var m = /((?:https?|blob):[^\s()]+:\d+(?::\d+)?)\)?\s*$/.exec(lines[i]);
      if (!m) continue;
      var name = /^\s*at (?:async )?([^\s(]+) \(/.exec(lines[i]) || /^([^@\s]+)@/.exec(lines[i]);
      out.push({ at: cutTo(m[1], 500), name: name ? cutTo(name[1], 100) : "" });
    }
    return out;
  }
  // A value as the console shows it, short; getters aren't run.
  function preview(v, depth) {
    if (typeof v === "string") return depth ? JSON.stringify(cutTo(v, 200)) : cutTo(v, 4000);
    if (v === null || typeof v !== "object" && typeof v !== "function") return typeof v === "bigint" ? v + "n" : String(v);
    if (typeof v === "function") return "ƒ " + (v.name || "");
    if (isError(v)) return errorText(v, depth);
    if (v.nodeType === 1) return "<" + v.localName + classesOf(v).map(function (c) { return "." + c; }).join("") + ">";
    if (v.nodeType) return v.nodeName;
    if (depth > 2) return Array.isArray(v) ? "[…]" : "{…}";
    var arr = Array.isArray(v), keys = arr ? null : Object.keys(v), n = arr ? v.length : keys.length, out = [], room = 1500;
    for (var i = 0; i < n && i < 30 && room > 0; i++) {
      var k = arr ? i : keys[i], d = Object.getOwnPropertyDescriptor(v, k);
      var s = !d ? "" : "value" in d ? preview(d.value, depth + 1) : "(…)";
      room -= s.length;
      out.push(arr ? s : k + ": " + s);
    }
    if (i < n) out.push("… " + (n - i) + " more");
    var ctor = "";
    try { ctor = !arr && v.constructor && v.constructor !== Object && v.constructor.name ? v.constructor.name + " " : ""; } catch (_) {}
    return ctor + (arr ? "[" : "{") + out.join(", ") + (arr ? "]" : "}");
  }
  function isError(v) { return Object.prototype.toString.call(v) === "[object Error]" || v instanceof Error || (W.Error && v instanceof W.Error); }
  function errorText(e, depth) {
    var s = cutTo((e.name || "Error") + (e.message ? ": " + e.message : ""), 2000);
    if (depth) return s;
    return s + framesOf(e.stack, 5).map(function (f) { return "\n    at " + (f.name ? f.name + " " : "") + f.at; }).join("");
  }
  function sayArgs(args) {
    var list = Array.prototype.slice.call(args), out = [];
    if (typeof list[0] === "string" && list.length > 1 && /%[sdifoOc]/.test(list[0])) {
      var rest = list.slice(1);
      out.push(cutTo(list[0], 4000).replace(/%([sdifoOc%])/g, function (m, t) {
        if (t === "%") return "%";
        if (!rest.length) return m;
        var v = rest.shift();
        return t === "c" ? "" : preview(v, 0);
      }));
      list = rest;
    }
    for (var i = 0; i < list.length && i < 20; i++) out.push(preview(list[i], 0));
    return cutTo(out.join(" "), 4000);
  }
  function say(level, text, at) {
    if (/^IPC custom protocol failed|^\[TAURI\]/.test(text)) return; // DevCat's own channel, not the page
    push("console", { level: level, text: text, at: at || null, time: now() }, text.length + 200);
  }
  function hookConsole(c) {
    if (!c) return;
    [["log", "log"], ["info", "info"], ["warn", "warn"], ["error", "error"], ["debug", "debug"], ["trace", "log"], ["dir", "log"], ["table", "log"], ["assert", "error"]].forEach(function (p) {
      var orig = c[p[0]];
      if (typeof orig !== "function") return;
      try {
        c[p[0]] = function () {
          try {
            if (p[0] !== "assert" || !arguments[0]) {
              if (pending.console.length >= MAX_ENTRIES) lost++;
              else {
                var f = framesOf(new Error().stack, 1)[0];
                say(p[1], p[0] === "assert" ? "Assertion failed: " + sayArgs(Array.prototype.slice.call(arguments, 1)) : sayArgs(arguments), f && f.at);
              }
            }
          } catch (_) {}
          return orig.apply(this, arguments);
        };
      } catch (_) {}
    });
  }

  function absolute(u) { try { return new URLCtor(String(u), D.baseURI || loc.href).href; } catch (_) { return String(u); } }
  // The web's own requests: not DevCat's channel, and not data the page made itself.
  function onWeb(u) { return /^https?:/i.test(u) && !/^https?:\/\/(ipc|tauri|asset)\.localhost(?=[:/]|$)/i.test(u); }
  var SENSITIVE = /^(set-)?cookie2?$|authorization|token|secret|api-?key|csrf|xsrf|session|^x-auth|(access|auth)-?key/i;
  function headerList(h) {
    var out = [];
    try {
      if (!h) return out;
      new W.Headers(h).forEach(function (v, k) { if (out.length < 60) out.push([cutTo(k, 100), SENSITIVE.test(k) ? "<hidden>" : cutTo(v, 1000)]); });
    } catch (_) {}
    return out;
  }
  function ownSite(u) {
    try { var o = new URLCtor(u).origin; return o === loc.origin || sameSite(loc.origin, o); } catch (_) { return false; }
  }
  function readable(type) { return /json|text\/|xml|javascript|graphql|urlencoded/i.test(type || "") && !/event-stream/i.test(type || ""); }
  function pushRequest(e) {
    e.url = cutTo(e.url, 2000);
    lastNet = now();
    push("network", e, JSON.stringify(e).length);
  }
  // The first 32 KB of a response as text, read from a copy; the page's own is untouched.
  function readBody(r) {
    var reader = r.clone().body.getReader(), dec = new W.TextDecoder(), text = "";
    return new Promise(function (ok) {
      var t = setT(function () { end(true); }, 3000);
      function end(cut) {
        clearT(t);
        if (cut) try { reader.cancel().catch(function () {}); } catch (_) {}
        ok({ text: text.slice(0, MAX_BODY), cut: cut || text.length > MAX_BODY });
      }
      (function next() {
        reader.read().then(function (p) {
          if (p.done) return end(false);
          text += dec.decode(p.value, { stream: true });
          if (text.length > MAX_BODY) end(true); else next();
        }).catch(function () { end(true); });
      })();
    });
  }
  function hookFetch() {
    if (typeof nativeFetch !== "function") return;
    W.fetch = function (input, init) {
      var q = null;
      try {
        var isReq = W.Request && input instanceof W.Request;
        var url = isReq ? input.url : absolute(input);
        if (onWeb(url)) q = { type: "fetch", url: url, method: cutTo((init && init.method || isReq && input.method || "GET"), 20).toUpperCase(), time: now(), requestHeaders: headerList(init && init.headers || isReq && input.headers) };
      } catch (_) {}
      if (!q) return nativeFetch.apply(W, arguments);
      inflight++;
      var out;
      try { out = nativeFetch.apply(W, arguments); } catch (e) { inflight--; throw e; }
      // (a derived promise: a failure the page doesn't handle stays an unhandled rejection)
      return out.then(function (r) {
        inflight--; lastNet = now();
        try { fetched(q, r); } catch (_) {}
        return r;
      }, function (e) {
        inflight--;
        try {
          q.ms = now() - q.time;
          q.error = e && e.name === "AbortError" ? "canceled" : cutTo(e && e.message || "failed", 300);
          pushRequest(q);
        } catch (_) {}
        throw e;
      });
    };
  }
  function fetched(q, r) {
    q.ms = now() - q.time;
    q.status = r.status;
    q.responseHeaders = headerList(r.headers);
    q.mime = r.headers.get("content-type") || "";
    var len = parseInt(r.headers.get("content-length"), 10);
    if (len >= 0) q.size = len;
    if (r.type === "opaque" || !r.body || !readable(q.mime) || !ownSite(r.url || q.url)) return pushRequest(q);
    readBody(r).then(function (b) {
      q.body = b.text; q.bodyCut = b.cut;
      if (q.size == null && !b.cut) q.size = b.text.length;
      pushRequest(q);
    });
  }
  function hookXhr() {
    var P = W.XMLHttpRequest && W.XMLHttpRequest.prototype;
    if (!P || typeof W.WeakMap !== "function") return;
    var known = new W.WeakMap(), nOpen = P.open, nHeader = P.setRequestHeader, nSend = P.send, listen = W.EventTarget && W.EventTarget.prototype.addEventListener || P.addEventListener;
    P.open = function (m, u) {
      try { var url = absolute(u); known.set(this, onWeb(url) ? { type: "xhr", method: cutTo(m, 20).toUpperCase(), url: url, requestHeaders: [] } : null); } catch (_) {}
      return nOpen.apply(this, arguments);
    };
    P.setRequestHeader = function (k, v) {
      try { var q = known.get(this); if (q && q.requestHeaders.length < 60) q.requestHeaders.push([cutTo(k, 100), SENSITIVE.test(k) ? "<hidden>" : cutTo(v, 1000)]); } catch (_) {}
      return nHeader.apply(this, arguments);
    };
    P.send = function () {
      var x = this, q = null;
      try { q = known.get(this); } catch (_) {}
      if (q) {
        q.time = now(); inflight++;
        [["error", "Network error"], ["timeout", "Timed out"], ["abort", "canceled"]].forEach(function (p) { listen.call(x, p[0], function () { q.error = p[1]; }, { once: true }); });
        listen.call(x, "loadend", function () {
          inflight--;
          try {
            q.ms = now() - q.time;
            q.status = x.status || 0;
            q.mime = x.getResponseHeader("content-type") || "";
            q.responseHeaders = String(x.getAllResponseHeaders() || "").split(/\r?\n/).filter(Boolean).slice(0, 60).map(function (l) {
              var i = l.indexOf(":"), k = l.slice(0, i);
              return [cutTo(k, 100), SENSITIVE.test(k) ? "<hidden>" : cutTo(l.slice(i + 1).trim(), 1000)];
            });
            if (!q.error && readable(q.mime) && ownSite(x.responseURL || q.url)) {
              var t = x.responseType, body = t === "" || t === "text" ? x.responseText : t === "json" ? JSON.stringify(x.response) : null;
              if (typeof body === "string") { q.size = body.length; q.body = body.slice(0, MAX_BODY); q.bodyCut = body.length > MAX_BODY; }
            }
            pushRequest(q);
          } catch (_) {}
        }, { once: true });
      }
      try { return nSend.apply(this, arguments); } catch (e) { if (q) inflight--; throw e; }
    };
  }
  // Scripts, styles, images…: timing entries, and the error event of the ones that didn't load.
  function takeResources() {
    var list = resources; resources = [];
    list.forEach(function (e) {
      var broken = brokenUrls[e.name] === true;
      if (broken) brokenUrls[e.name] = "sent";
      else if (brokenUrls[e.name]) return;
      var status = e.responseStatus || 0;
      pushRequest({ type: e.initiatorType === "navigation" ? "document" : e.initiatorType || "other", method: "GET", url: e.name, status: status, ms: Math.round(e.duration),
        size: e.encodedBodySize || e.transferSize || null, time: Math.round((perf.timeOrigin || now()) + e.startTime), error: broken && status < 400 ? "Didn't load" : null });
    });
    for (var u in brokenUrls) if (brokenUrls[u] === true) {
      brokenUrls[u] = "sent";
      pushRequest({ type: "resource", method: "GET", url: u, status: 0, ms: null, time: now(), error: "Didn't load" });
    }
  }
  function hookResources() {
    if (typeof W.PerformanceObserver !== "function") return;
    try {
      new W.PerformanceObserver(function (l) {
        l.getEntries().forEach(function (e) {
          if (!onWeb(e.name) || e.initiatorType === "fetch" || e.initiatorType === "xmlhttprequest" || resources.length >= MAX_ENTRIES) return;
          resources.push(e); lastNet = now(); later();
        });
      }).observe({ type: "resource", buffered: true });
    } catch (_) {}
    W.addEventListener("load", function () {
      // after the handlers: the navigation entry has its duration then
      setT(function () { try { var n = perf.getEntriesByType("navigation")[0]; if (n) { resources.unshift(n); later(); } } catch (_) {} }, 0);
    });
  }
  function watch() {
    hookConsole(W.console);
    hookFetch();
    hookXhr();
    hookResources();
    W.addEventListener("error", function (e) {
      try {
        if (trying && /SyntaxError/.test(e.message || e.error && e.error.name || "")) {
          e.stopImmediatePropagation();
          e.preventDefault();
          return;
        }
        var t = e.target;
        if (t && t !== W && t.nodeType === 1) {
          var url = absolute(t.currentSrc || t.src || t.href || "");
          if (onWeb(url) && !brokenUrls[url] && Object.keys(brokenUrls).length < 500) { brokenUrls[url] = true; later(); }
          return;
        }
        var text = isError(e.error) ? errorText(e.error, 0) : cutTo(e.message || "Error", 2000);
        say("error", "Uncaught " + text.replace(/^Uncaught /, ""), e.filename ? e.filename + ":" + (e.lineno || 0) + (e.colno ? ":" + e.colno : "") : null);
      } catch (_) {}
    }, true);
    W.addEventListener("unhandledrejection", function (e) {
      try {
        var f = isError(e.reason) ? framesOf(e.reason.stack, 1)[0] : null;
        say("error", "Uncaught (in promise) " + preview(e.reason, 0), f && f.at);
      } catch (_) {}
    });
    D.addEventListener("securitypolicyviolation", function (e) {
      try {
        if (/^(ipc|tauri)\b/.test(e.blockedURI || "") || !onWeb(e.blockedURI || "") && !/^(inline|eval|data|blob)/.test(e.blockedURI || "")) return;
        say("error", "Blocked by the page's Content Security Policy (" + e.violatedDirective + "): " + cutTo(e.blockedURI, 500), e.sourceFile ? e.sourceFile + ":" + e.lineNumber : null);
      } catch (_) {}
    });
    W.addEventListener("pagehide", function () { flush(); });
    // shown again from the back-forward cache: a new section, like a load
    W.addEventListener("pageshow", function (e) { if (e.persisted) docId = newDoc(); });
  }

  // Requests of the reading tools -----------------------------------------------------------------
  ops.flush = function () { return flush().then(function () { return { doc: docId }; }); };
  ops.waiting = function (a) {
    var found = false;
    if (a.selector) {
      try { found = !!queryOne(a.selector); } catch (_) { fail("Not a CSS selector: " + String(a.selector).slice(0, 200)); }
    }
    return { found: found, idle: inflight === 0 && D.readyState === "complete" && now() - lastNet >= 500 };
  };
  function pause(ms) { return new Promise(function (ok) { setT(ok, ms); }); }
  function jump(y) { try { W.scrollTo({ left: W.scrollX, top: y, behavior: "instant" }); } catch (_) { W.scrollTo(W.scrollX, y); } }
  function sizes() { return { width: W.innerWidth, height: W.innerHeight, y: Math.round(W.scrollY || 0), pageHeight: D.documentElement.scrollHeight }; }
  ops.rect = function (a) {
    var e = need(a.selector);
    try { e.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" }); } catch (_) {}
    return pause(150).then(function () {
      var r = rectOf(e), s = sizes();
      var x = Math.max(0, r.left), y = Math.max(0, r.top), right = Math.min(s.width, r.left + r.width), bottom = Math.min(s.height, r.top + r.height);
      if (right - x < 1 || bottom - y < 1) fail("That element isn't shown on the page.");
      s.rect = { x: x, y: y, width: right - x, height: bottom - y };
      s.cut = r.width - (right - x) > 1 || r.height - (bottom - y) > 1;
      return s;
    });
  };
  // A whole page, screen by screen: what sticks to the screen is in the first one only.
  var tiled = null;
  ops.tile = function (a) {
    if (!tiled) {
      tiled = { y: W.scrollY || 0, hidden: [] };
    }
    jump(+a.y || 0);
    if (+a.y > 0 && !tiled.hidden.length) {
      var all = D.querySelectorAll("body *");
      for (var i = 0; i < all.length && i < 8000; i++) {
        var p = getCS(all[i]).position;
        if ((p === "fixed" || p === "sticky") && all[i] !== host) { tiled.hidden.push([all[i], all[i].style.getPropertyValue("visibility"), all[i].style.getPropertyPriority("visibility")]); }
      }
      tiled.hidden.forEach(function (h) { h[0].style.setProperty("visibility", "hidden", "important"); });
    }
    return pause(150).then(sizes);
  };
  ops.untile = function () {
    if (!tiled) return {};
    var t = tiled; tiled = null;
    t.hidden.forEach(function (h) { if (h[1]) h[0].style.setProperty("visibility", h[1], h[2]); else h[0].style.removeProperty("visibility"); });
    jump(t.y);
    return {};
  };

  // Install -------------------------------------------------------------------------------------
  function install() {
    var root = D.documentElement;
    host = createEl("devcat-review-host");
    host.style.cssText = "all: initial; position: fixed; inset: 0; pointer-events: none; z-index: 2147483647";
    try {
      shadow = attachFn ? attachFn.call(host, { mode: "closed" }) : host.attachShadow({ mode: "closed" });
    } catch (_) { return; } // can't make a private root: stay inert
    if (!shadow) return;
    try {
      var sheet = new SheetCtor();
      sheet.replaceSync(CSS);
      shadow.adoptedStyleSheets = [sheet];
      sheetOk = true;
    } catch (_) { sheetOk = false; }
    hoverBox = h("div", "hv", shadow);
    hlBox = h("div", "hl", shadow);
    hoverLabel = h("div", "lb", shadow);
    pinLayer = h("div", null, shadow);
    selBox = h("div", "sel", shadow); // after the pins, so the selected element's frame is on top
    box = h("div", "box", shadow);
    area = h("textarea", null, box);
    area.setAttribute("maxlength", "2000");
    area.setAttribute("placeholder", "Comment");
    var row = h("div", "row", box);
    errLine = h("span", null, row, "");
    var cancel = h("button", null, row, "Cancel");
    saveBtn = h("button", "go", row, "Save");
    if (!sheetOk) {
      area.style.cssText = "display:block;width:100%;height:72px;resize:none;border:1px solid #d1d5db;padding:4px 6px;color:#111827;background:#fff;" + FONT;
      errLine.style.cssText = "flex:1;color:#6b7280;font-size:11px;";
      cancel.style.cssText = saveBtn.style.cssText = "border:1px solid #d1d5db;background:#f9fafb;color:#111827;padding:3px 10px;margin-left:6px;" + FONT;
      saveBtn.style.background = "#2563eb"; saveBtn.style.color = "#fff";
    }
    cancel.addEventListener("click", closeBox);
    saveBtn.addEventListener("click", saveBox);
    // Keys typed in our box are handled here, in a window capture listener registered at init so it runs
    // before page listeners added later; stopImmediatePropagation keeps those from seeing them. (Typing
    // still works: the default action is untouched.) The page can still observe its own events in
    // general, and read its own DOM: accepted.
    W.addEventListener("keydown", onBoxKey, true);
    W.addEventListener("keyup", onBoxKey, true);
    W.addEventListener("keypress", onBoxKey, true);
    root.appendChild(host);

    new MO(function () {
      if (host.parentNode !== root && reappended < 20) { reappended++; root.appendChild(host); }
    }).observe(root, { childList: true });
    new MO(function (recs) { if (!domTimer && pageMutated(recs || [])) domChanged(); }).observe(root, { childList: true, subtree: true });
    wrapHistory();

    var cap = { capture: true };
    W.addEventListener("mousemove", onMove, { capture: true, passive: true });
    W.addEventListener("mouseout", onOut, { capture: true, passive: true });
    ["click", "mousedown", "mouseup", "pointerdown", "pointerup", "auxclick", "contextmenu", "dblclick"].forEach(function (t) {
      W.addEventListener(t, t === "click" ? onClick : swallow, cap);
    });
    W.addEventListener("click", onLinkClick, false);
    W.addEventListener("auxclick", onLinkClick, false);
    if (inspect) setTouch(true);
    W.addEventListener("keydown", onKey, cap);
    W.addEventListener("scroll", schedule, { capture: true, passive: true });
    W.addEventListener("resize", function () {
      schedule();
      if (helloTimer) clearT(helloTimer);
      helloTimer = setT(function () { helloTimer = 0; hello(); }, 500);
    }, { passive: true });
    W.addEventListener("popstate", schedule);
    W.addEventListener("hashchange", schedule);

    var api = Object.freeze({
      setInspect: function (on) { setInspect(on); },
      setNotes: function (list) { notes = cleanNotes(list); renderPins(); recheck(); },
      agent: function (call) { agentCall(call); },
      run: function (req, fn) { agentRun(req, fn); },
      highlight: function (n) { highlighted = typeof n === "number" ? n : null; agentMark = null; place(); },
      scrollTo: function (n) {
        var en = typeof n === "number" ? entryFor(n) : null;
        if (!en) return;
        try { en.el.scrollIntoView({ block: "center", inline: "nearest" }); } catch (_) {}
        highlighted = n; agentMark = null;
        place();
      },
    });
    try {
      Object.defineProperty(W, "__devcatReview", { value: api, configurable: false, writable: false, enumerable: false });
    } catch (_) {} // the page got there first: run without the global

    if (D.readyState === "complete") hello();
    else W.addEventListener("load", hello);
  }

  try { watch(); } catch (_) {}
  if (D.documentElement) install();
  else D.addEventListener("DOMContentLoaded", install);
  return undefined;
})
