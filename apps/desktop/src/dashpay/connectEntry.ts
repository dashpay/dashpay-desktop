// "Connect an app" entry model: routes a pasted `dashpay://connect` link or a scanned QR code
// through the same `openLinkText` path File ▸ Open URI uses, keeping the sheet open with an inline
// error when the input isn't a valid App Connect request.

import { Said } from "../api/errorText";
import type { Backend } from "../api/backend";
import { bytesToBase64 } from "../app/files";
import { openLinkText } from "../app/shellBridge";
import { imageError, MAX_IMAGE_BYTES } from "../contacts/add";
import { t } from "../i18n";
import { Model } from "../onboarding/model";

export type ConnectEntryApi = Pick<Backend, "routeLink" | "scanQrFile" | "scanQrImage" | "scanQrScreen" | "cancelScreenScan">;

export type ConnectScanPhase = "idle" | "reading" | "capturing";

class TooLarge extends Said {}

export class ConnectEntryModel extends Model {
  text = "";
  submitting = false;
  scan: ConnectScanPhase = "idle";
  problem: string | null = null;
  #seq = 0;

  constructor(
    private readonly api: ConnectEntryApi,
    private readonly network: string,
    private readonly onOpened: () => void,
  ) {
    super();
  }

  get busy(): boolean {
    return this.submitting || this.scan !== "idle";
  }

  get canSubmit(): boolean {
    return !this.busy && this.text.trim() !== "";
  }

  setText(value: string) {
    if (this.busy) return;
    this.text = value;
    this.problem = null;
    this.changed();
  }

  /** Reads text from the clipboard into the link field without submitting it, so the user sees what
   * was pasted. Returns true when text was placed in the field. */
  async pasteClipboard(readText?: () => Promise<string>): Promise<boolean> {
    if (this.busy) return false;
    const seq = ++this.#seq;
    let raw: string;
    try {
      const read = readText ?? (() => navigator.clipboard.readText());
      raw = await read();
    } catch {
      if (seq !== this.#seq) return false;
      this.problem = t("dashpay.connect.entry.clipboardFailed");
      this.changed();
      return false;
    }
    if (seq !== this.#seq) return false;
    const pasted = raw.trim();
    if (!pasted) {
      this.problem = t("dashpay.connect.entry.clipboardEmpty");
      this.changed();
      return false;
    }
    this.text = pasted;
    this.problem = null;
    this.changed();
    return true;
  }

  /** Routes the entered link through File ▸ Open URI's `openLinkText`; opens AppConnectSheet on a
   * valid connect link or shows an inline error and keeps the sheet open. */
  async submit(): Promise<boolean> {
    if (!this.canSubmit) return false;
    const seq = this.#stop();
    this.submitting = true;
    this.problem = null;
    this.changed();
    const why = await openLinkText(this.api, this.network, this.text, { only: "appConnect" });
    if (seq !== this.#seq) return false;
    this.submitting = false;
    if (why !== null) {
      this.problem = why;
      this.changed();
      return false;
    }
    this.changed();
    this.onOpened();
    return true;
  }

  /** Open Image…; a cancelled dialog leaves the sheet as it is. */
  openImage(): Promise<void> {
    return this.#readQr("reading", () => this.api.scanQrFile());
  }

  /** A pasted or dropped QR image file; one too large is refused unread. */
  imageFile(file: Pick<Blob, "size" | "arrayBuffer">): Promise<void> {
    if (file.size > MAX_IMAGE_BYTES) {
      this.#stop();
      this.scan = "idle";
      this.submitting = false;
      this.problem = t("contacts.scan.imageTooLarge");
      this.changed();
      return Promise.resolve();
    }
    return this.#readQr("reading", async () => {
      const buffer = await file.arrayBuffer();
      if (buffer.byteLength > MAX_IMAGE_BYTES) throw new TooLarge(t("contacts.scan.imageTooLarge"));
      return this.api.scanQrImage(bytesToBase64(new Uint8Array(buffer)));
    });
  }

  /** The codes the camera read (Scan with Camera), opened as an image's. */
  codes(texts: string[]): Promise<void> {
    return this.#readQr("reading", () => Promise.resolve(texts));
  }

  /** Scan a screen region; the user's cancel leaves the sheet as it is. */
  screen(): Promise<void> {
    return this.#readQr("capturing", () => this.api.scanQrScreen());
  }

  cancelScreen() {
    if (this.scan !== "capturing") return;
    this.#stop();
    this.scan = "idle";
    this.changed();
  }

  dispose() {
    this.#stop();
  }

  #stop(): number {
    if (this.scan === "capturing") void this.api.cancelScreenScan().catch(() => undefined);
    return ++this.#seq;
  }

  async #readQr(kind: "reading" | "capturing", read: () => Promise<string[] | null>) {
    const seq = this.#stop();
    this.submitting = false;
    this.scan = kind;
    this.problem = null;
    this.changed();
    let texts: string[] | null;
    try {
      texts = await read();
    } catch (e) {
      if (seq !== this.#seq) return;
      this.scan = "idle";
      this.problem = e instanceof TooLarge ? e.message : imageError(e);
      this.changed();
      return;
    }
    if (seq !== this.#seq) return;
    if (texts === null) {
      this.scan = "idle";
      this.changed();
      return;
    }
    const notConnect = t("dashpay.connect.entry.notConnectLink");
    let specificProblem: string | null = null;
    for (const raw of texts) {
      const code = raw.trim();
      if (!code) continue;
      const why = await openLinkText(this.api, this.network, code, { only: "appConnect" });
      if (seq !== this.#seq) return;
      if (why === null) {
        this.scan = "idle";
        this.changed();
        this.onOpened();
        return;
      }
      if (why !== notConnect) specificProblem ??= why;
    }
    this.scan = "idle";
    this.problem = specificProblem ?? t("dashpay.connect.entry.noConnectQr");
    this.changed();
  }
}
