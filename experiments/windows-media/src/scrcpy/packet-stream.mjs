function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export class PacketStream {
  #packet = null;
  #sawKeyframe = false;

  push(event) {
    if (event.type === "packet-start") {
      if (this.#packet) {
        fail("PACKET_IN_PROGRESS", "a packet is already being assembled");
      }
      this.#packet = { keyframe: event.keyframe, data: [] };
      return null;
    }

    if (event.type === "payload") {
      if (!this.#packet) {
        fail("NO_PACKET", "payload received without packet-start");
      }
      this.#packet.data.push(...event.data);
      return null;
    }

    if (event.type === "packet-end") {
      if (!this.#packet) {
        fail("INCOMPLETE_PACKET", "packet-end received without packet-start");
      }

      const packet = this.#packet;
      this.#packet = null;

      if (!packet.keyframe && !this.#sawKeyframe) {
        fail("KEYFRAME_REQUIRED", "first decodable packet must be a keyframe");
      }

      if (packet.keyframe) this.#sawKeyframe = true;
      return packet;
    }

    fail("UNKNOWN_EVENT", "unsupported packet stream event");
  }
}
