/*
 * Lightweight i18n, no build step.
 *
 * The page modules write their UI strings in English (the source language).
 * A language pack (web/i18n/<locale>.js) maps those English strings to a
 * translation; anything missing falls back to the English original, never to
 * a key or a blank. Dynamic strings ("3 downloads") are handled by pack
 * `patterns`: [regexSource, template] pairs where $1, $2… are capture groups.
 *
 * Translation runs over the rendered DOM (text nodes + placeholder/title/
 * aria-label/alt attributes + document.title + confirm/alert/prompt), so new
 * pages are covered without wrapping every string in a t() call. Elements
 * whose text is user data can opt out with data-i18n-skip.
 *
 * Adding a language: add web/i18n/<locale>.js and register it in PACKS below.
 * The choice persists in localStorage ("kofra-lang"); first visit follows
 * navigator.language (zh* → Simplified Chinese, anything else → English).
 * Switching reloads the page so every string is consistent.
 */
import en from "/assets/i18n/en.js";
import zhCN from "/assets/i18n/zh-CN.js";

export const PACKS = {
  en: { label: "English", pack: en },
  "zh-CN": { label: "简体中文", pack: zhCN },
};

const stored = (() => { try { return localStorage.getItem("kofra-lang"); } catch { return null; } })();
export const locale = PACKS[stored] ? stored
  : /^zh\b|^zh[-_]/i.test(navigator.language || "") ? "zh-CN" : "en";
window.__kofraLocale = locale;
document.documentElement.lang = locale;

const pack = PACKS[locale].pack;
const messages = pack.messages || {};
const patterns = (pack.patterns || []).map(([src, tpl]) => [new RegExp(src), tpl]);

/** Translate one English source string; params fill {name} placeholders. */
export function t(source, params) {
  let out = translate(source);
  if (params) out = out.replace(/\{(\w+)\}/g, (m, k) => params[k] ?? m);
  return out;
}

function translate(raw) {
  if (typeof raw !== "string" || locale === "en") return raw;
  const core = raw.trim().replace(/\s+/g, " ");
  if (!core || !/[A-Za-z]{2}/.test(core)) return raw;
  const hit = lookup(core);
  if (hit !== null) return raw.replace(raw.trim(), hit);
  // "Windows · 12 MB" style composites: translate each side of the separator.
  if (core.includes(" · ")) {
    const parts = core.split(" · ").map((p) => lookup(p) ?? p);
    if (parts.some((p, i) => p !== core.split(" · ")[i])) return raw.replace(raw.trim(), parts.join(" · "));
  }
  return raw;
}

function lookup(core) {
  if (Object.hasOwn(messages, core)) return messages[core];
  for (const [re, tpl] of patterns) {
    const m = core.match(re);
    if (m) return tpl.replace(/\$(\d)/g, (_, i) => m[+i] ?? "");
  }
  return null;
}

/* ---------- language switcher ---------- */

export function setLocale(next) {
  if (!PACKS[next] || next === locale) return;
  try { localStorage.setItem("kofra-lang", next); } catch {}
  location.reload();
}

/** A <select> for the topbar / auth pages. Labels stay in their own language. */
export function languageSwitcherHTML(cls = "") {
  const options = Object.entries(PACKS)
    .map(([id, { label }]) => `<option value="${id}" ${id === locale ? "selected" : ""}>${label}</option>`)
    .join("");
  return `<select class="input select select-sm lang-switch ${cls}" data-lang-switch data-i18n-skip aria-label="Language">${options}</select>`;
}

document.addEventListener("change", (e) => {
  if (e.target.matches?.("[data-lang-switch]")) setLocale(e.target.value);
});

/* ---------- DOM translation ---------- */

const SKIP_TAGS = new Set(["SCRIPT", "STYLE", "CODE", "PRE", "TEXTAREA", "NOSCRIPT"]);
const ATTRS = ["placeholder", "title", "aria-label", "alt"];
const skipped = (node) => {
  for (let el = node.nodeType === 1 ? node : node.parentElement; el; el = el.parentElement) {
    if (SKIP_TAGS.has(el.tagName) || el.hasAttribute?.("data-i18n-skip")) return true;
  }
  return false;
};

function translateTree(root) {
  if (locale === "en" || !root) return;
  if (root.nodeType === 3) {
    if (!skipped(root)) {
      const next = translate(root.nodeValue);
      if (next !== root.nodeValue) root.nodeValue = next;
    }
    return;
  }
  if (root.nodeType !== 1 && root.nodeType !== 9 && root.nodeType !== 11) return;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const texts = [];
  while (walker.nextNode()) texts.push(walker.currentNode);
  for (const node of texts) {
    if (skipped(node)) continue;
    const next = translate(node.nodeValue);
    if (next !== node.nodeValue) node.nodeValue = next;
  }
  const els = root.nodeType === 1 ? [root, ...root.querySelectorAll("*")] : root.querySelectorAll("*");
  for (const el of els) {
    if (skipped(el)) continue;
    for (const attr of ATTRS) {
      const v = el.getAttribute?.(attr);
      if (v) {
        const next = translate(v);
        if (next !== v) el.setAttribute(attr, next);
      }
    }
  }
}

let started = false;
export function initI18n() {
  if (started) return;
  started = true;
  if (document.title) document.title = translate(document.title);
  // Auth/setup pages have no topbar; give them a corner switcher.
  if (!document.getElementById("topbar") && !document.querySelector("[data-lang-switch]")) {
    const host = document.createElement("div");
    host.className = "lang-corner";
    host.innerHTML = languageSwitcherHTML();
    document.body.append(host);
  }
  if (locale === "en") return;
  translateTree(document.body);
  let queued = false;
  const observer = new MutationObserver((mutations) => {
    if (queued) return;
    queued = true;
    queueMicrotask(() => {
      queued = false;
      for (const m of mutations) {
        if (m.type === "characterData") translateTree(m.target);
        else if (m.type === "attributes") translateTree(m.target);
        else for (const node of m.addedNodes) translateTree(node);
      }
      if (document.title) {
        const next = translate(document.title);
        if (next !== document.title) document.title = next;
      }
    });
  });
  observer.observe(document.body, {
    childList: true, subtree: true, characterData: true,
    attributes: true, attributeFilter: ATTRS,
  });
  // Pages set document.title after rendering; watch <head> so it translates too.
  new MutationObserver(() => {
    const next = translate(document.title);
    if (next !== document.title) document.title = next;
  }).observe(document.head, { childList: true, subtree: true, characterData: true });
  // Native dialogs bypass the DOM; translate their message directly.
  for (const name of ["confirm", "alert", "prompt"]) {
    const orig = window[name].bind(window);
    window[name] = (message, ...rest) => orig(translate(String(message ?? "")), ...rest);
  }
}

if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", initI18n);
else initI18n();
