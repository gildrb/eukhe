#!/usr/bin/env node
import { createServer, type ServerResponse } from "node:http";

import { Eukhe, EukheError, type EukheEvent } from "eukhe";

const eukhe = await Eukhe.start({ cwd: process.argv[2] ?? process.cwd() });

function send(response: ServerResponse, event: EukheEvent): void {
  response.write(`event: ${event.$}\ndata: ${JSON.stringify(event)}\n\n`);
}

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://localhost");
  const text = url.searchParams.get("text");
  if (url.pathname !== "/prompt" || text === null) {
    response.writeHead(404).end("GET /prompt?text=...\n");
    return;
  }
  response.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
  try {
    const session = await eukhe.session();
    const disconnect = () => {
      void session.cancel().catch((error: unknown) => console.error(error));
    };
    response.once("close", disconnect);
    try {
      if (response.destroyed) return;
      for await (const event of session.prompt(text)) {
        if (response.destroyed) break;
        send(response, event);
      }
    } finally {
      response.off("close", disconnect);
      await session.close();
    }
  } catch (error) {
    if (response.destroyed) return;
    const message = error instanceof EukheError ? `${error.$}: ${error.message}` : String(error);
    response.write(`event: error\ndata: ${JSON.stringify(message)}\n\n`);
  }
  response.end();
});

server.listen(8787, () => console.log("listening on http://localhost:8787/prompt?text=..."));
process.once("SIGINT", () => {
  server.close();
  void eukhe.close();
});
