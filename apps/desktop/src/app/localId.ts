// Ids unique within this page load, without `crypto.randomUUID`, which some WebViews the app
// runs in lack. Each is at most 32 characters.

function loadPrefix(): string {
  const words = new Uint32Array(2);
  try {
    globalThis.crypto.getRandomValues(words);
  } catch {
    words[0] = Math.floor(Math.random() * 2 ** 32);
    words[1] = Date.now() >>> 0;
  }
  return Array.from(words, (w) => w.toString(16).padStart(8, "0")).join("");
}

const prefix = loadPrefix();
let next = 0;

export function localId(): string {
  next += 1;
  return `${prefix}-${next.toString(36)}`;
}
