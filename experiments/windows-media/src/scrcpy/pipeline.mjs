import { EncodedPacketQueue } from "./encoded-packet-queue.mjs";
import { ScrcpySession } from "./session.mjs";
import { InputLifecycle } from "../input/lifecycle.mjs";

export class ScrcpyPipeline {
  #session;
  #queue;
  #input;

  constructor({ expectedVersion, metadata, capacity, close } = {}) {
    this.#session = new ScrcpySession({ expectedVersion, metadata, close });
    this.#queue = new EncodedPacketQueue(capacity);
    this.#input = new InputLifecycle();
  }

  get state() {
    return this.#session.state;
  }

  start() {
    this.#session.start();
    return this;
  }

  receive(packet) {
    this.#session.receive(packet);
    this.#queue.offer(packet);
  }

  take() {
    return this.#queue.take();
  }

  keyDown(key) {
    this.#input.keyDown(key);
  }

  cancel() {
    const events = this.#input.cancel();
    this.#session.cancel();
    return events;
  }

  disconnect() {
    const events = this.#input.disconnect();
    this.#session.disconnect();
    return events;
  }
}
