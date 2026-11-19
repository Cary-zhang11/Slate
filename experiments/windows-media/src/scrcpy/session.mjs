import { assertStreamMetadata } from "./stream-metadata.mjs";

function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export class ScrcpySession {
  #expectedVersion;
  #metadata;
  #close;
  #state = "idle";
  #packets = [];

  constructor({ expectedVersion, metadata, close = () => {} }) {
    this.#expectedVersion = expectedVersion;
    this.#metadata = metadata;
    this.#close = close;
  }

  get state() {
    return this.#state;
  }

  start() {
    assertStreamMetadata(this.#metadata, this.#expectedVersion);
    this.#state = "streaming";
    return this;
  }

  receive(packet) {
    if (this.#state !== "streaming") {
      fail("SESSION_CLOSED", "session is not accepting encoded packets");
    }
    this.#packets.push(packet);
  }

  disconnect() {
    this.#closeOnce("closed");
  }

  cancel() {
    this.#closeOnce("cancelled");
  }

  #closeOnce(nextState) {
    if (this.#state === "closed" || this.#state === "cancelled") return;
    this.#state = nextState;
    this.#close();
  }
}
