function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export class EncodedPacketQueue {
  #capacity;
  #packets = [];

  constructor(capacity) {
    if (!Number.isSafeInteger(capacity) || capacity <= 0) {
      fail("INVALID_CAPACITY", "encoded packet queue capacity must be a positive integer");
    }
    this.#capacity = capacity;
  }

  offer(packet) {
    if (this.#packets.length >= this.#capacity) {
      fail("QUEUE_FULL", "encoded packet queue is full; apply backpressure");
    }
    this.#packets.push(packet);
  }

  take() {
    return this.#packets.shift() ?? null;
  }
}
