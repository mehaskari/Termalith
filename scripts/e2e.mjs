// End-to-end test of the built app in its real webview (Linux, Windows):
// clicks and types through WebDriver, so it covers what the UI mock and the
// Rust tests cannot. No npm packages.
//
// Usage: node scripts/e2e.mjs <app binary> [msedgedriver]
// Linux: needs `tauri-driver` in PATH; run it under xvfb-run.
// Windows: needs the Edge driver of the installed WebView2 version, and
// WebView2 listening on port 9222 (see .github/workflows/e2e.yml).
// With TERMALITH_TEST_SSH_HOST/_PORT/_USER/_PASSWORD it also saves an SSH
// session, logs in, and reconnects with the saved password.
// Screenshots go to $E2E_OUT (default: e2e-out).
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { randomBytes } from "node:crypto";
import { inflateSync } from "node:zlib";

const [bin, nativeDriver] = process.argv.slice(2);
if (!bin) throw new Error("usage: e2e.mjs <app binary> [msedgedriver]");
const windows = process.platform === "win32";
const out = resolve(process.env.E2E_OUT ?? "e2e-out");
mkdirSync(out, { recursive: true });

// Portable mode: a clean profile that leaves the machine's own data alone.
const home = mkdtempSync(join(tmpdir(), "termalith-e2e-"));
const app = join(home, basename(bin));
copyFileSync(bin, app);
if (!windows) chmodSync(app, 0o755);
mkdirSync(join(home, "TermalithData"));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const DRIVER = "http://127.0.0.1:4444";
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
const ENTER = "\uE007";
const DEBUGGER = "127.0.0.1:9222";
let session = "";
/** Windows: the app, which the driver only attaches to. */
let running;

async function wd(method, path, body, seconds = 60) {
  const r = await fetch(`${DRIVER}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: method === "POST" ? JSON.stringify(body ?? {}) : undefined,
    signal: AbortSignal.timeout(seconds * 1000),
  });
  const { value } = await r.json();
  if (value?.error) throw new Error(`${path}: ${value.error}: ${value.message}`);
  return value;
}
const cmd = (method, path, body) => wd(method, `/session/${session}${path}`, body);
const js = (script, ...args) => cmd("POST", "/execute/sync", { script, args });

async function until(what, probe, seconds = 30) {
  const end = Date.now() + seconds * 1000;
  let last;
  while (Date.now() < end) {
    try {
      const v = await probe();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${what}${last ? ` (${last.message})` : ""}`);
}

/** The first visible element for an XPath. */
const find = (xpath, seconds) =>
  until(xpath, async () => {
    for (const e of await cmd("POST", "/elements", { using: "xpath", value: xpath })) {
      const id = e[ELEMENT];
      if (await cmd("GET", `/element/${id}/displayed`)) return id;
    }
  }, seconds);
const click = async (xpath, seconds) => cmd("POST", `/element/${await find(xpath, seconds)}/click`);
const type = async (xpath, text) => {
  const id = await find(xpath);
  await cmd("POST", `/element/${id}/clear`).catch(() => {});
  await cmd("POST", `/element/${id}/value`, { text });
};
const button = (text) => `//button[normalize-space()="${text}"]`;
const labelled = (label) => `//button[@aria-label="${label}"]`;
// With several shells installed its label goes on: "(right-click to choose…)".
const LOCAL = '//nav//button[starts-with(@aria-label, "Local terminal")]';
const field = (label) => `//dialog//label[starts-with(normalize-space(), "${label}")]//input`;
const gone = (xpath) =>
  until(`${xpath} to go away`, async () => (await cmd("POST", "/elements", { using: "xpath", value: xpath })).length === 0);

/** Types into the terminal of the front tab. */
async function terminal(text) {
  const area = await until("a terminal to type in", () =>
    js(`return [...document.querySelectorAll(".terminal-host .xterm-helper-textarea")]
      .find((t) => t.closest(".terminal-host").offsetParent !== null) ?? null`));
  await js("arguments[0].focus()", area);
  await cmd("POST", `/element/${area[ELEMENT]}/value`, { text });
}

/** A command's result, through a file: proves that keys reach the shell. */
const answer = (file, seconds) =>
  until(`the shell to write ${file}`, () => {
    const text = existsSync(file) ? readFileSync(file).toString("utf8").replace(/[\0\uFFFD]/g, "").trim() : "";
    return text || null;
  }, seconds);

async function screenshot(name) {
  const png = Buffer.from(await cmd("GET", "/screenshot"), "base64");
  writeFileSync(join(out, `${name}.png`), png);
  return png;
}

/** Share of pixels that differ from the most common one (8-bit RGB/RGBA PNG). */
function ink(png) {
  let at = 8;
  let width = 0;
  let bpp = 0;
  const data = [];
  while (at < png.length) {
    const len = png.readUInt32BE(at);
    const kind = png.toString("latin1", at + 4, at + 8);
    const body = png.subarray(at + 8, at + 8 + len);
    if (kind === "IHDR") {
      width = body.readUInt32BE(0);
      if (body[8] !== 8 || (body[9] !== 2 && body[9] !== 6)) throw new Error("unexpected PNG format");
      bpp = body[9] === 6 ? 4 : 3;
    } else if (kind === "IDAT") data.push(body);
    at += len + 12;
  }
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * bpp;
  let prev = Buffer.alloc(stride);
  const colors = new Map();
  let total = 0;
  for (let y = 0; y * (stride + 1) < raw.length; y++) {
    const filter = raw[y * (stride + 1)];
    const line = Buffer.from(raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1)));
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? line[i - bpp] : 0;
      const b = prev[i];
      const c = i >= bpp ? prev[i - bpp] : 0;
      const p = a + b - c;
      const [pa, pb, pc] = [Math.abs(p - a), Math.abs(p - b), Math.abs(p - c)];
      const paeth = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      line[i] = (line[i] + [0, a, b, (a + b) >> 1, paeth][filter]) & 255;
    }
    for (let i = 0; i < stride; i += bpp) {
      const color = (line[i] << 16) | (line[i + 1] << 8) | line[i + 2];
      colors.set(color, (colors.get(color) ?? 0) + 1);
      total++;
    }
    prev = line;
  }
  return 1 - Math.max(...colors.values()) / total;
}

async function start() {
  await until("the driver", () => wd("GET", "/status", undefined, 5));
  if (windows) {
    running = spawn(app, [], { stdio: "ignore" });
    await until("the webview's debugging port", async () => (await fetch(`http://${DEBUGGER}/json/version`, { signal: AbortSignal.timeout(5000) })).ok, 90);
  }
  const alwaysMatch = windows
    ? { browserName: "webview2", "ms:edgeOptions": { debuggerAddress: DEBUGGER } }
    : { "tauri:options": { application: app } };
  const caps = await wd("POST", "/session", { capabilities: { alwaysMatch } }, 150);
  session = caps.sessionId;
  await find(LOCAL, 60);
}
async function stop() {
  await wd("DELETE", `/session/${session}`);
  session = "";
  await quit();
  await sleep(1500);
}

/** Closes the window as a user would; ends the app if that is not enough. */
async function quit() {
  if (!running) return;
  const { pid } = running;
  const ended = () => running.exitCode !== null || running.signalCode !== null;
  spawnSync("taskkill", ["/pid", String(pid)]);
  for (let i = 0; i < 20 && !ended(); i++) await sleep(250);
  if (!ended()) spawnSync("taskkill", ["/f", "/t", "/pid", String(pid)]);
  running = undefined;
}

const steps = [];
async function step(name, run) {
  const t = Date.now();
  await run();
  steps.push(name);
  console.log(`ok   ${name} (${Date.now() - t} ms)`);
}

const quote = (f) => (windows ? `"${f}"` : `'${f}'`);
const driver = windows
  ? spawn(nativeDriver, ["--port=4444", "--verbose", `--log-path=${join(out, "msedgedriver.log")}`], { stdio: "inherit" })
  : spawn("tauri-driver", [], { stdio: "inherit" });
driver.on("error", (e) => {
  console.error(`driver: ${e.message}`);
  process.exit(1);
});
let finished = false;
driver.on("exit", (code) => {
  if (finished) return;
  console.error(`driver ended (${code})`);
  process.exit(1);
});

try {
  await step("the window opens on the home screen", async () => {
    await start();
    await screenshot("1-home");
  });

  await step("typing reaches a local shell", async () => {
    await click(LOCAL);
    await sleep(3000);
    const file = join(home, "typed.txt");
    const word = "It-Works_42";
    await terminal(`echo ${word} > ${quote(file)}${ENTER}`);
    const got = await answer(file);
    if (got !== word) throw new Error(`the shell got ${JSON.stringify(got)}`);
  });

  await step("output is drawn", async () => {
    const before = ink(await screenshot("2-before-output"));
    const line = "#".repeat(60);
    await terminal((windows ? `cmd /c "for /L %i in (1,1,20) do @echo ${line}"` : `for i in $(seq 20); do echo '${line}'; done`) + ENTER);
    await sleep(2000);
    const after = ink(await screenshot("3-after-output"));
    console.log(`     drawn pixels: ${(before * 100).toFixed(1)} % -> ${(after * 100).toFixed(1)} %`);
    if (after < before + 0.01) throw new Error("the terminal did not draw the output");
  });

  await step("the shell follows the window size", async () => {
    const columns = async (name) => {
      const file = join(home, `${name}.txt`);
      await terminal((windows ? `cmd /c "mode con" > ${quote(file)}` : `stty size | cut -d' ' -f2 > ${quote(file)}`) + ENTER);
      // Windows prints a table: "Columns:  120".
      return Number(/(?:Columns:\s*)?(\d+)\s*$/m.exec((await answer(file)).replace(/^(?!.*Columns).*:.*$/gm, ""))?.[1]);
    };
    await cmd("POST", "/window/rect", { width: 1000, height: 700 });
    await sleep(1500);
    const narrow = await columns("narrow");
    await cmd("POST", "/window/rect", { width: 1280, height: 720 });
    await sleep(1500);
    const wide = await columns("wide");
    console.log(`     ${narrow} -> ${wide} columns`);
    if (!(wide > narrow && narrow > 20)) throw new Error("the size did not change");
  });

  const theme = () => js("return document.documentElement.dataset.theme");
  let chosen = "";
  await step("a setting is saved", async () => {
    chosen = (await theme()) === "dark" ? "light" : "dark";
    await click(labelled("Settings"));
    await click(`//dialog//*[@aria-label="Theme"]//button[normalize-space()="${chosen === "dark" ? "Dark" : "Light"}"]`);
    await click(`//dialog${button("Save")}`);
    await gone("//dialog");
    await until("the theme", async () => (await theme()) === chosen);
    await screenshot("4-other-theme");
  });

  // Portable mode saves server passwords only under a master password.
  const master = randomBytes(12).toString("hex");
  await step("a master password is set", async () => {
    await click(labelled("Settings"));
    await click('//nav[@aria-label="Settings sections"]//button[contains(normalize-space(), "Security")]');
    await click(button("Set master password…"));
    await type(field("New master password"), master);
    await type(field("Repeat it"), master);
    await click(`//dialog${button("Set")}`);
    await find(button("Lock now"));
    await click(`//dialog${button("Cancel")}`);
    await gone("//dialog");
  });

  const { TERMALITH_TEST_SSH_HOST: host, TERMALITH_TEST_SSH_PORT: port, TERMALITH_TEST_SSH_USER: user, TERMALITH_TEST_SSH_PASSWORD: password } = process.env;
  const row = '//button[starts-with(@aria-label, "e2e-server,")]';
  const whoami = async (name) => {
    const file = join(tmpdir(), `${basename(home)}-${name}.txt`);
    await sleep(2000);
    await terminal(`id -un > ${quote(file)}${ENTER}`);
    const got = await answer(file);
    if (got !== user) throw new Error(`logged in as ${got}`);
  };
  if (host) {
    await step("an SSH session is saved and logs in", async () => {
      await click(labelled("New session"));
      await type(field("Name"), "e2e-server");
      await type(field("Host"), host);
      await type(field("Port"), port ?? "22");
      await type(field("User"), user);
      await click(`//dialog${button("Save")}`);
      await gone("//dialog");
      await click(row);
      const box = '//dialog//input[@type="password"]';
      await type(box, password);
      await js(`const c = document.querySelector('#password-form input[type="checkbox"]'); if (!c.checked) c.click();`);
      await click(`//dialog${button("Connect")}`);
      await click(button("Trust and connect"));
      await gone("//dialog");
      await whoami("first");
      await screenshot("5-ssh");
    });
  } else console.log("skip SSH: TERMALITH_TEST_SSH_HOST is not set");

  await step("settings and sessions survive a restart", async () => {
    await stop();
    await start();
    await type(field("Master password"), master);
    await click(`//dialog${button("Unlock")}`);
    await gone("//dialog");
    await until("the saved theme", async () => (await theme()) === chosen);
    if (host) {
      // Neither the host key nor the password is asked again.
      await click(row);
      await whoami("second");
      if ((await cmd("POST", "/elements", { using: "xpath", value: "//dialog" })).length) throw new Error("a question came up");
    }
    await screenshot("6-restarted");
  });
  console.log(`PASS: ${steps.length} steps`);
} catch (e) {
  console.error(`FAIL after "${steps.at(-1) ?? "start"}": ${e.message}`);
  if (session) {
    await screenshot("failure").catch(() => {});
    const text = await js("return document.body.innerText").catch(() => "");
    console.error(`--- on screen:\n${String(text).slice(0, 3000)}`);
  } else if (windows) {
    // The app never answered the driver: which programs run?
    const list = spawnSync("tasklist", ["/v", "/fo", "csv"], { encoding: "utf8" }).stdout ?? "";
    console.error(list.split("\n").filter((l) => /termalith|webview2|msedge|werfault/i.test(l)).join("\n"));
  }
  process.exitCode = 1;
} finally {
  if (session) await stop().catch(() => {});
  await quit();
  finished = true;
  driver.kill();
  rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
