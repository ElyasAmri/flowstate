import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { remote } from "webdriverio";

// Exercises the external-driver route used by tauri-driver, without a browser download.
test("WebdriverIO connects to an external Tauri-style driver", { timeout: 10000 }, async () => {
  const requests = [];
  const server = createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    requests.push({ method: req.method, path: req.url, body: body ? JSON.parse(body) : null });
    let value;
    if (req.method === "POST" && req.url === "/session") {
      value = { sessionId: "dependency-check", capabilities: { browserName: "wry" } };
    } else if (req.method === "GET" && req.url === "/session/dependency-check/window") {
      value = "main";
    } else if (req.method === "GET" && req.url === "/session/dependency-check/title") {
      value = "Flowstate dependency check";
    } else if (req.method === "DELETE" && req.url === "/session/dependency-check") {
      value = null;
    } else {
      res.writeHead(404);
      res.end(JSON.stringify({ value: { error: "unknown command" } }));
      return;
    }
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ value }));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  let browser;
  try {
    browser = await remote({
      hostname: "127.0.0.1",
      port: server.address().port,
      path: "/",
      logLevel: "error",
      connectionRetryCount: 0,
      connectionRetryTimeout: 3000,
      capabilities: { "tauri:options": { application: "dependency-check.exe" } },
    });
    assert.equal(await browser.getTitle(), "Flowstate dependency check");
    assert.equal(requests[0].body.capabilities.alwaysMatch["tauri:options"].application, "dependency-check.exe");
  } finally {
    try {
      if (browser) await browser.deleteSession();
    } finally {
      await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
    }
  }
  assert.equal(requests.at(-1).method, "DELETE");
});
