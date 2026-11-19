function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export class InputLifecycle {
  #keys = new Set();
  #touches = new Map();

  keyDown(key) {
    this.#keys.add(key);
  }

  keyUp(key) {
    this.#keys.delete(key);
  }

  touchDown(id, point) {
    this.#touches.set(id, point);
  }

  touchMove(id, point) {
    if (!this.#touches.has(id)) {
      fail("UNKNOWN_TOUCH", "touchMove requires an active touch id");
    }
    this.#touches.set(id, point);
  }

  touchUp(id) {
    this.#touches.delete(id);
  }

  activeKeys() {
    return [...this.#keys];
  }

  activeTouches() {
    return [...this.#touches.keys()];
  }

  focusLost() {
    return this.#releaseAll("focus-lost");
  }

  disconnect() {
    return this.#releaseAll("disconnect");
  }

  cancel() {
    return this.#releaseAll("cancel");
  }

  takeover() {
    return this.#releaseAll("takeover");
  }

  #releaseAll(reason) {
    if (this.#keys.size === 0 && this.#touches.size === 0) return [];

    const events = [
      ...[...this.#keys].map(key => ({ type: "keyup", key, reason })),
      ...[...this.#touches.keys()].map(id => ({ type: "touchup", id, reason }))
    ];

    this.#keys.clear();
    this.#touches.clear();
    return events;
  }
}
