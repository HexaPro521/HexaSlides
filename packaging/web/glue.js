// The browser's side of src/web.rs.

export function download(name, bytes) {
  const url = URL.createObjectURL(new Blob([bytes.slice()], { type: "application/octet-stream" }));
  const a = Object.assign(document.createElement("a"), { href: url, download: name });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}

export function pick(accept) {
  return new Promise((ok, no) => {
    const i = Object.assign(document.createElement("input"), { type: "file", accept });
    i.style.display = "none";
    document.body.append(i);
    i.oncancel = () => { i.remove(); ok(null); };
    i.onchange = () => {
      const f = i.files[0];
      i.remove();
      if (!f) return ok(null);
      f.arrayBuffer().then((b) => ok([f.name, new Uint8Array(b)]), no);
    };
    i.click();
  });
}

export const clipboard = () => navigator.clipboard.readText();

// ---------- unsaved work ----------

let db;
const open = () => (db ??= new Promise((ok, no) => {
  const r = indexedDB.open("hexaslides", 1);
  r.onupgradeneeded = () => r.result.createObjectStore("work");
  r.onsuccess = () => ok(r.result);
  r.onerror = () => no(r.error);
}));
const work = async (mode, f) => {
  const d = await open();
  return new Promise((ok, no) => {
    const t = d.transaction("work", mode);
    const q = f(t.objectStore("work"));
    t.oncomplete = () => ok(q.result);
    t.onerror = t.onabort = () => no(t.error);
  });
};
const warn = (e) => console.warn("HexaSlides could not keep a copy of unsaved work:", e);

export function keep(key, bytes) {
  const copy = bytes.slice();
  work("readwrite", (s) => s.put(copy, key)).catch(warn);
}
export function forget(key) {
  work("readwrite", (s) => s.delete(key)).catch(warn);
}
export function hold(key) {
  navigator.locks?.request(key, () => new Promise(() => {})).catch(warn);
}
export async function left() {
  const keys = await work("readonly", (s) => s.getAllKeys());
  const held = new Set(((await navigator.locks?.query())?.held ?? []).map((l) => l.name));
  const out = [];
  for (const k of keys) if (!held.has(k)) out.push([k, await work("readonly", (s) => s.get(k))]);
  return out;
}

let dirty = false;
export function unsaved(yes) { dirty = yes; }
addEventListener("beforeunload", (e) => { if (dirty) e.preventDefault(); });

export function load_text(key) {
  try { return localStorage.getItem("hexaslides-" + key) ?? undefined; } catch { return undefined; }
}
export function save_text(key, text) {
  try { localStorage.setItem("hexaslides-" + key, text); } catch { /* Private windows may refuse. */ }
}

// ---------- window ----------

export function fullscreen(on) {
  if (on) document.documentElement.requestFullscreen?.().catch(() => {});
  else if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
}
export const is_fullscreen = () => !!document.fullscreenElement;
export const less_motion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
export const is_mac = () => /Mac|iPhone|iPad/.test(navigator.platform);
export function title(text) { document.title = text; }

// Keep the browser from acting on keys that HexaSlides uses.
const ours = new Set("abdefghijlmopqruyz01.,[]=+- ");
addEventListener("keydown", (e) => {
  const k = e.key.toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  // Reloading and the developer tools stay available with Shift.
  const spare = e.shiftKey && "rijc".includes(k);
  if ((ctrl && ours.has(k) && !spare) || k === "f5" || k === "f1") e.preventDefault();
}, { capture: true });

export function ready(error) {
  const l = document.getElementById("loading");
  if (!error) return l.remove();
  l.querySelector("p").textContent = "HexaSlides could not start: " + error;
}
