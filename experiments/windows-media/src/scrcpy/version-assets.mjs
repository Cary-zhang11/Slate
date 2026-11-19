const SHA256 = /^[0-9a-fA-F]{64}$/;

function fail(code, message) {
  const error = new Error(`${code}: ${message}`);
  error.code = code;
  throw error;
}

export function pinScrcpyAssets(manifest) {
  if (!manifest || manifest.status !== "PINNED" || !manifest.selectedVersion) {
    fail("BLOCKED", "scrcpy assets are not pinned");
  }

  const { client, server } = manifest;
  if (
    !client?.version ||
    !server?.version ||
    client.version !== server.version ||
    client.version !== manifest.selectedVersion
  ) {
    fail("VERSION_MISMATCH", "client and server must match the selected version exactly");
  }

  if (!SHA256.test(client.sha256 ?? "") || !SHA256.test(server.sha256 ?? "")) {
    fail("MISSING_HASH", "both client and server require a SHA-256");
  }

  return {
    version: client.version,
    clientSha256: client.sha256,
    serverSha256: server.sha256,
    protocolDocCommit: manifest.protocolDocCommit
  };
}
