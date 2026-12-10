import { appendFileSync } from "node:fs";
import { createServer } from "node:http";

const [log] = process.argv.slice(2);
if (!log) {
  console.error("usage: node handoff-race-server.mjs <requests log>");
  process.exit(64);
}
const server = createServer((request, response) => {
  appendFileSync(log, `${request.url}\n`);
  response.writeHead(200, { "Content-Type": "text/html" });
  response.end("<!doctype html><title>late</title>late");
});
server.on("clientError", (error, socket) => socket.destroy());
server.on("error", error => {
  console.error(error.stack ?? String(error));
  process.exit(1);
});
server.listen(0, "127.0.0.1", () => process.stdout.write(`${server.address().port}\n`));
