/**
 * Strict Windows drive-rooted local file URI sanitizer for Engram Live MCP App.
 * Rejects control characters, traversal segments (.. / %2e%2e), UNC paths
 * (\\host\share, //host/share, file://host/..., file:////host/...), and non-drive
 * paths; strips trailing :line[:col] suffixes and percent-encodes spaces cleanly.
 */

function hasForbiddenPathChars(s: string): boolean {
  for (let i = 0; i < s.length; i++) {
    const code = s.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f || code === 0x3c /* < */ || code === 0x3e /* > */ || code === 0x22 /* " */) {
      return true;
    }
  }
  return false;
}

export function normalizeLocalFileUri(raw: string): string | null {
  const preTrim = raw.trim();
  if (!preTrim || hasForbiddenPathChars(preTrim)) {
    return null;
  }
  // Reject explicit trailing traversal segments before stripping trailing punctuation.
  if (/(?:^|[\\/])\.\.?$/.test(preTrim)) {
    return null;
  }

  const trimmed = preTrim.replace(/[),.;:]+$/, "");
  if (!trimmed || hasForbiddenPathChars(trimmed)) {
    return null;
  }
  // Reject UNC paths and network-host file:// URIs immediately.
  if (trimmed.startsWith("\\\\") || trimmed.startsWith("//") || /^file:\/\/\/\//i.test(trimmed)) {
    return null;
  }

  let drive = "";
  let rest = "";

  if (/^file:\/\//i.test(trimmed)) {
    // Strictly require drive-rooted file:///C:/... or two-slash file://C:/...
    const m = /^file:\/\/\/?([A-Za-z]):\/(.*)$/i.exec(trimmed);
    if (!m) {
      return null;
    }
    drive = m[1];
    rest = m[2];
  } else {
    // Strictly require Windows drive-rooted absolute path C:\... or C:/...
    const m = /^([A-Za-z]):[\\/](.*)$/.exec(trimmed);
    if (!m) {
      return null;
    }
    drive = m[1];
    rest = m[2];
  }

  // Strip optional trailing :line or :line:col location suffix.
  rest = rest.replace(/:\d+(?::\d+)?$/, "");
  if (!rest) {
    return null;
  }

  // Normalize separators and validate every path segment against traversal / encoded separators.
  const normalizedSlash = rest.replace(/\\/g, "/");
  if (normalizedSlash.startsWith("/") || normalizedSlash.endsWith("/")) {
    return null;
  }
  const segments = normalizedSlash.split("/");
  const encodedSegments: string[] = [];
  for (const seg of segments) {
    if (!seg || seg === "." || seg === "..") {
      return null;
    }
    let decoded = seg;
    try {
      decoded = decodeURIComponent(seg);
    } catch {
      return null;
    }
    if (
      !decoded ||
      decoded === "." ||
      decoded === ".." ||
      decoded.includes("/") ||
      decoded.includes("\\") ||
      hasForbiddenPathChars(decoded)
    ) {
      return null;
    }
    encodedSegments.push(seg.replace(/ /g, "%20"));
  }
  if (encodedSegments.length === 0) {
    return null;
  }
  return `file:///${drive}:/${encodedSegments.join("/")}`;
}
