// Injected into a target webview by the maestro tauri connector for every
// DOM/webview action. This file is an async arrow function expression; the
// connector appends the call arguments, e.g.
//
//   <this file>("<req_id>", { action, selector, ... });
//
// Everything stays inside the function scope: crucially, nothing is declared
// at global scope, so re-injecting for the next action cannot collide with a
// previous injection. (A top-level `const` would throw "already declared" on the
// second eval and silently break every action after the first.)
//
// The body runs the action and posts the result back as a Tauri event
// (maestro://tauri-result), which the connector's Rust listener correlates by
// req_id. We use window.__TAURI_INTERNALS__ directly so the host app does not
// need withGlobalTauri enabled. Values returned must be JSON-serializable; the
// connector treats a missing reply (timeout) as a failure.
async (reqId, P) => {
  const reply = (ok, value) => {
    try {
      window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
        event: "maestro://tauri-result",
        payload: { req_id: reqId, ok: ok, value: value },
      });
    } catch (e) {
      // Nothing we can do from here; the connector will time the request out.
    }
  };
  // Runs model code with top-level await. A synchronous script keeps indirect
  // eval's completion value; otherwise the code runs as an async expression or,
  // failing that, an async function body whose value comes from `return`.
  // Candidates are only compiled (never run) until one parses, so a runtime
  // SyntaxError (JSON.parse) cannot trigger a second execution. A class static
  // block rejects both `await` and `return`, exactly as a script does.
  const evalAsync = (code) => {
    const AsyncFunction = (async () => {}).constructor;
    const compile = (make) => {
      try {
        return make();
      } catch (e) {
        if (e instanceof SyntaxError) return null;
        throw e;
      }
    };
    if (compile(() => new Function("(class{static{\n" + code + "\n}})"))) {
      return (0, eval)(code);
    }
    const fn =
      compile(() => new AsyncFunction("return (\n" + code + "\n);")) ||
      compile(() => new AsyncFunction(code));
    return fn ? fn() : (0, eval)(code);
  };
  try {
    let result;
    switch (P.action) {
      case "read": {
        const el = P.selector ? document.querySelector(P.selector) : document.body;
        result = {
          text: el ? el.innerText || el.textContent || "" : "",
          matched: !!el,
        };
        break;
      }
      case "find": {
        const limit = typeof P.limit === "number" ? P.limit : 20;
        const needle = P.text ? String(P.text).toLowerCase() : null;
        if (!P.selector && needle === null) {
          throw new Error("find requires `selector` or `text`");
        }
        const base = P.selector
          ? Array.from(document.querySelectorAll(P.selector))
          : Array.from(document.querySelectorAll("*"));
        const cssPath = (el) => {
          if (el.id) return "#" + CSS.escape(el.id);
          const parts = [];
          let node = el;
          while (node && node.nodeType === 1 && parts.length < 6) {
            let part = node.tagName.toLowerCase();
            const parent = node.parentElement;
            if (parent) {
              const sibs = Array.from(parent.children).filter((c) => c.tagName === node.tagName);
              if (sibs.length > 1) part += ":nth-of-type(" + (sibs.indexOf(node) + 1) + ")";
            }
            parts.unshift(part);
            if (node.id) {
              parts[0] = "#" + CSS.escape(node.id);
              break;
            }
            node = parent;
          }
          return parts.join(" > ");
        };
        const matches = [];
        for (const el of base) {
          if (matches.length >= limit) break;
          const t = el instanceof HTMLElement ? el.innerText : el.textContent || "";
          if (needle !== null && !t.toLowerCase().includes(needle)) continue;
          const r = el.getBoundingClientRect();
          matches.push({
            selector: cssPath(el),
            tag: el.tagName.toLowerCase(),
            text: t.trim().slice(0, 200),
            rect: { x: r.x, y: r.y, width: r.width, height: r.height },
          });
        }
        result = { matches };
        break;
      }
      case "click": {
        const el = document.querySelector(P.selector);
        if (!el) throw new Error("no element matches selector: " + P.selector);
        if (el instanceof HTMLElement) el.click();
        else el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
        result = { clicked: true, selector: P.selector };
        break;
      }
      case "type": {
        const el = document.querySelector(P.selector);
        if (!el) throw new Error("no element matches selector: " + P.selector);
        if (el instanceof HTMLElement) el.focus();
        const text = typeof P.text === "string" ? P.text : "";
        if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
          el.value = text;
          el.dispatchEvent(new Event("input", { bubbles: true }));
          el.dispatchEvent(new Event("change", { bubbles: true }));
        } else if (el instanceof HTMLElement && el.isContentEditable) {
          el.textContent = text;
          el.dispatchEvent(new Event("input", { bubbles: true }));
        } else {
          throw new Error("element is not editable: " + P.selector);
        }
        if (P.submit) {
          const form = el.form || (el.closest && el.closest("form"));
          if (form && typeof form.requestSubmit === "function") form.requestSubmit();
          else if (form) form.submit();
        }
        result = { typed: true, selector: P.selector };
        break;
      }
      case "eval": {
        result = { value: await evalAsync(P.expression) };
        break;
      }
      case "invoke": {
        result = await window.__TAURI_INTERNALS__.invoke(P.command, P.args || {});
        break;
      }
      default:
        throw new Error("unknown action: " + P.action);
    }
    reply(true, result);
  } catch (e) {
    reply(false, String((e && e.message) || e));
  }
};
