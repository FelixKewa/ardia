import { createReadStream, existsSync, realpathSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, resolve, sep } from "node:path";
import { pipeline } from "node:stream";
import { pathToFileURL } from "node:url";

const types = {
  ".html": "text/html", ".htm": "text/html", ".css": "text/css", ".js": "text/javascript", ".mjs": "text/javascript",
  ".json": "application/json", ".xml": "application/xml", ".txt": "text/plain", ".md": "text/markdown",
  ".zip": "application/zip", ".gz": "application/gzip", ".tar": "application/x-tar", ".dmg": "application/x-apple-diskimage",
  ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".svg": "image/svg+xml", ".ico": "image/x-icon",
  ".pdf": "application/pdf", ".wasm": "application/wasm",
};

export function lookup(root, rawUrl) {
  let path;
  try { path = decodeURIComponent(new URL(rawUrl, "http://localhost").pathname); } catch { return { status: 400 }; }
  if (path.includes("\0")) return { status: 400 };
  let file = resolve(root, `.${path}`);
  if (file !== root && !file.startsWith(root + sep)) return { status: 404 };
  try {
    let info = statSync(file);
    if (info.isDirectory()) {
      for (const index of ["index.html", "index.htm"]) {
        try { file = resolve(file, index); info = statSync(file); if (info.isFile()) break; } catch { info = null; }
      }
    }
    if (!info?.isFile()) return { status: 404 };
    return { status: 200, file, info };
  } catch {
    return { status: 404 };
  }
}

export function byteRange(header, size) {
  const match = /^bytes=(\d*)-(\d*)$/.exec(header ?? "");
  if (!match || (match[1] === "" && match[2] === "")) return null;
  const start = match[1] === "" ? Math.max(0, size - Number(match[2])) : Number(match[1]);
  const end = match[1] === "" || match[2] === "" ? size - 1 : Math.min(Number(match[2]), size - 1);
  if (!(start <= end) || start >= size) return "invalid";
  return { start, end };
}

export function handler(root) {
  return (request, response) => {
    const send = (status, headers = {}, body = "") => {
      response.writeHead(status, { "Content-Length": Buffer.byteLength(body), ...headers });
      response.end(request.method === "HEAD" ? undefined : body);
    };
    if (request.method !== "GET" && request.method !== "HEAD") return send(501, { "Content-Type": "text/plain" }, "unsupported method\n");
    const found = lookup(root, request.url);
    if (found.status !== 200) return send(found.status, { "Content-Type": "text/plain" }, `${found.status}\n`);
    const { file, info } = found;
    const headers = {
      "Content-Type": types[extname(file).toLowerCase()] ?? "application/octet-stream",
      "Last-Modified": info.mtime.toUTCString(),
      "Accept-Ranges": "bytes",
    };
    const since = Date.parse(request.headers["if-modified-since"] ?? "");
    if (since >= Math.floor(info.mtimeMs / 1000) * 1000) return send(304, { "Last-Modified": headers["Last-Modified"] });
    const range = byteRange(request.headers.range, info.size);
    if (range === "invalid") return send(416, { "Content-Range": `bytes */${info.size}` });
    const status = range ? 206 : 200;
    const length = range ? range.end - range.start + 1 : info.size;
    response.writeHead(status, { ...headers, "Content-Length": length, ...(range ? { "Content-Range": `bytes ${range.start}-${range.end}/${info.size}` } : {}) });
    if (request.method === "HEAD" || length === 0) return response.end();
    pipeline(createReadStream(file, range ?? undefined), response, () => {});
  };
}

if (process.argv[1] && existsSync(process.argv[1]) && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  const [directory] = process.argv.slice(2);
  if (!directory) {
    console.error("usage: node serve-dir.mjs <directory>");
    process.exit(64);
  }
  const server = createServer(handler(resolve(directory)));
  server.on("clientError", (error, socket) => socket.destroy());
  server.on("error", error => {
    console.error(error.stack ?? String(error));
    process.exit(1);
  });
  server.listen(0, "127.0.0.1", () => process.stdout.write(`${server.address().port}\n`));
}
