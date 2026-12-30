const REPEAT_MS = 10_000;

/** The first read of a link's request can fail while the app can't verify Platform's answers yet. This
 * repeats such a read when it can, and every ten seconds until then. */
export class LinkWait {
  #ready = true;
  #due = false;
  #paused = false;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly read: () => void) {}

  get ready(): boolean {
    return this.#ready;
  }

  setReady(ready: boolean) {
    if (this.#ready === ready) return;
    this.#ready = ready;
    if (ready && !this.#paused) this.#repeat();
  }

  /** Reads again, now if it can be verified by now. */
  repeatLater() {
    this.#due = true;
    if (this.#paused) return;
    if (this.#ready) this.#repeat();
    else this.#timer = setTimeout(() => this.#repeat(), REPEAT_MS);
  }

  /** No sheet shows the request (the wallet is locked): nothing is read until `resume`. */
  pause() {
    this.#paused = true;
    clearTimeout(this.#timer);
  }

  resume() {
    if (!this.#paused) return;
    this.#paused = false;
    this.#repeat();
  }

  /** A read starts, or the request is over: none is due. */
  clear() {
    this.#due = false;
    clearTimeout(this.#timer);
  }

  #repeat() {
    if (!this.#due) return;
    this.clear();
    this.read();
  }
}
