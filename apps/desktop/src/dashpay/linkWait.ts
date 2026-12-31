const REPEAT_MS = 10_000;

/** The first read of a link's request can fail while the app can't verify Platform's answers yet. This
 * repeats such a read when it can, and every ten seconds until then. */
export class LinkWait {
  #ready = true;
  #due = false;
  #paused = false;
  #pauses = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly read: () => void) {}

  get ready(): boolean {
    return this.#ready;
  }

  /** How often it paused: a read that began before the last pause may be out of date. */
  get pauses(): number {
    return this.#pauses;
  }

  setReady(ready: boolean) {
    if (this.#ready === ready) return;
    this.#ready = ready;
    if (ready && !this.#paused) this.#readDue();
  }

  /** Reads again: `now`, or after ten seconds. */
  repeat(now = this.#ready) {
    this.#due = true;
    if (this.#paused) return;
    if (now) this.#readDue();
    else this.#timer = setTimeout(() => this.#readDue(), REPEAT_MS);
  }

  /** No sheet shows the request (the wallet is locked): nothing is read until `resume`. */
  pause() {
    this.#paused = true;
    this.#pauses++;
    clearTimeout(this.#timer);
  }

  resume() {
    if (!this.#paused) return;
    this.#paused = false;
    this.#readDue();
  }

  /** A read starts, or the request is over: none is due. */
  clear() {
    this.#due = false;
    clearTimeout(this.#timer);
  }

  #readDue() {
    if (!this.#due) return;
    this.clear();
    this.read();
  }
}
