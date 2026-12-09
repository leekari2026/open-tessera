import { build } from "esbuild";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const dist = path.join(root, "dist");
const uiDist = path.resolve(root, "../ui/dist");

fs.mkdirSync(dist, { recursive: true });

await build({
  entryPoints: [path.join(root, "src/main.ts")],
  bundle: true,
  platform: "node",
  format: "cjs",
  target: "node20",
  external: ["electron"],
  outfile: path.join(dist, "main.cjs"),
  logLevel: "info",
});

await build({
  entryPoints: [path.join(root, "src/preload.ts")],
  bundle: true,
  platform: "node",
  format: "cjs",
  target: "node20",
  external: ["electron"],
  outfile: path.join(dist, "preload.cjs"),
  logLevel: "info",
});

if (!fs.existsSync(uiDist)) {
  throw new Error(`找不到渲染层产物：${uiDist}。请先在 ui 目录执行 npm run build。`);
}

const renderer = path.join(dist, "renderer");
fs.rmSync(renderer, { recursive: true, force: true });
fs.cpSync(uiDist, renderer, { recursive: true });

const index = path.join(renderer, "index.html");
let html = fs.readFileSync(index, "utf8");
if (!html.includes("Content-Security-Policy")) {
  const csp =
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; " +
    "img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'";
  html = html.replace(
    "<head>",
    `<head>\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`
  );
  fs.writeFileSync(index, html);
}

console.log("electron shell built:", dist);
