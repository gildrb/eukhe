// Characterization v2: dump the rendered DOM text of each fixture session (the
// product the page shows), for old vs new template.js diffing.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Window } from "happy-dom";
import { durable, legacy, live } from "/home/gilrodrigues/checkouts/html-export/crates/eukhe-core/assets/export-html/fixtures.ts";

const ASSETS = "/home/gilrodrigues/checkouts/html-export/crates/eukhe-core/assets/export-html";
const templatePath = process.argv[2];
const outPath = process.argv[3];
const templateJs = readFileSync(templatePath, "utf8");

function asset(name) {
  return readFileSync(join(ASSETS, name), "utf8");
}

const outputs = [];
for (const [name, data] of [["legacy", legacy], ["durable", durable], ["live", live]]) {
  const html = asset("template.html")
    .replace("{{CSS}}", "")
    .replace("{{SESSION_DATA}}", Buffer.from(JSON.stringify(data)).toString("base64"))
    .replace("{{MARKED_JS}}", () => asset("vendor/marked.min.js"))
    .replace("{{HIGHLIGHT_JS}}", () => asset("vendor/highlight.min.js"))
    .replace("{{JS}}", () => templateJs);
  const window = new Window({
    url: "https://example.com/export.html",
    settings: {
      enableJavaScriptEvaluation: true,
      suppressInsecureJavaScriptEnvironmentWarning: true,
    },
  });
  const errors = [];
  window.addEventListener("error", (event) => errors.push(String(event?.error ?? event)));
  window.document.write(html);
  await window.happyDOM.waitUntilComplete();
  outputs.push(`===== ${name} =====`);
  outputs.push(`errors: ${errors.length}`);
  for (const error of errors) outputs.push(`ERROR ${error}`);
  // The rendered product: every element's tag, class, id and text, in order.
  const walk = (element, depth) => {
    const pad = "  ".repeat(depth);
    const cls = element.getAttribute("class") ?? "";
    const id = element.getAttribute("id") ?? "";
    const own = [...element.childNodes].filter(n => n.nodeType === 3).map(n => n.textContent).join("");
    outputs.push(`${pad}<${element.tagName.toLowerCase()} class="${cls}" id="${id}">${own}</${element.tagName.toLowerCase()}>`);
    for (const child of element.children) walk(child, depth + 1);
  };
  walk(window.document.documentElement, 0);
  await window.happyDOM.close();
}
writeFileSync(outPath, outputs.join("\n"));
console.log(`wrote ${outPath}`);
