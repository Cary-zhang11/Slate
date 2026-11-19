// Decoded-frame ownership contract; encoded packets must never use this policy.
export class LatestFrameMailbox {
  #pending = null;
  #closed = false;

  offer(frame) {
    if (this.#closed) {
      frame.release();
      return;
    }
    const previous = this.#pending;
    this.#pending = frame;
    previous?.release();
  }

  take() {
    const frame = this.#pending;
    this.#pending = null;
    return frame;
  }

  close() {
    this.#closed = true;
    const pending = this.#pending;
    this.#pending = null;
    pending?.release();
  }
}
