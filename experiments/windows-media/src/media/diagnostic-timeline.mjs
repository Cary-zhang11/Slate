function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export class DiagnosticTimeline {
  #now;
  #events = [];

  constructor({ now = () => performance.now() } = {}) {
    this.#now = now;
  }

  mark(type, data = {}) {
    const hostTime = this.#now();
    const previous = this.#events.at(-1);
    if (previous && hostTime < previous.hostTime) {
      fail("NON_MONOTONIC_CLOCK", "diagnostic host clock must not move backwards");
    }

    const event = Object.freeze({
      seq: this.#events.length + 1,
      hostTime,
      type,
      data
    });
    this.#events.push(event);
    return event;
  }

  duration(fromSeq, toSeq) {
    const from = this.#events.find(event => event.seq === fromSeq);
    const to = this.#events.find(event => event.seq === toSeq);
    return to.hostTime - from.hostTime;
  }

  segment(fromSeq, toSeq) {
    return this.#events.filter(event => event.seq >= fromSeq && event.seq <= toSeq);
  }
}
