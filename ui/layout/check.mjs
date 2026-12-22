// Renders the session, history and settings UI in headless Chrome at each locale and width and fails if anything overflows horizontally.
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const ui = fileURLToPath(new URL('../', import.meta.url));
const candidates = [
  process.env.CHROME_PATH,
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
  '/snap/bin/chromium',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
].filter(Boolean);
const chrome = candidates.find((p) => existsSync(p));
if (!chrome) {
  console.error('No Chrome/Chromium found; set CHROME_PATH.');
  process.exit(2);
}

const server = await createServer({ root: ui, configFile: `${ui}vite.config.ts`, logLevel: 'error', server: { port: 0, host: '127.0.0.1' } });
await server.listen();
const { port } = server.httpServer.address();

let failed = false;
try {
  for (const lang of ['vi', 'en']) {
    for (const width of [420, 960]) {
      const { stdout: dom } = await promisify(execFile)(chrome, [
        '--headless=new', '--no-sandbox', '--disable-gpu', '--hide-scrollbars',
        '--window-size=1200,1000', '--virtual-time-budget=10000', '--dump-dom',
        `http://127.0.0.1:${port}/layout/index.html?lang=${lang}&width=${width}`,
      ], { encoding: 'utf8', timeout: 60_000, maxBuffer: 16 * 1024 * 1024 });
      const match = dom.match(/<pre id="layout-result">([^<]*)<\/pre>/);
      if (!match) {
        console.error(`${lang} ${width}px: harness did not finish`);
        failed = true;
        continue;
      }
      const result = JSON.parse(match[1].replaceAll('&quot;', '"').replaceAll('&gt;', '>').replaceAll('&lt;', '<').replaceAll('&amp;', '&'));
      const problems = ['session', 'history', 'historyDetail', 'list', 'form'].flatMap((part) => result[part].map((p) => `${part}: ${p}`));
      if (result.viewport !== width) problems.push(`viewport is ${result.viewport}px, expected ${width}px`);
      console.log(`${lang} ${width}px: ${problems.length === 0 ? 'ok' : 'FAIL'}`);
      for (const p of problems) console.log(`  ${p}`);
      if (problems.length > 0) failed = true;
    }
  }
} finally {
  await server.close();
}
process.exit(failed ? 1 : 0);
