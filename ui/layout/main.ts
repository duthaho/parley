import { flushSync, mount } from 'svelte';
import '../src/app.css';
import App from '../src/App.svelte';
import type { AdapterView, ProfileView, SettingsApi } from '../src/lib/ipc';

const adapters: AdapterView[] = [
  {
    id: 'demo-stt', kind: 'stt', locality: 'cloud',
    display_name: { en: 'Demo speech recognition service', vi: 'Dịch vụ nhận dạng giọng nói mẫu' },
    config_schema: {
      type: 'object',
      properties: {
        endpoint: { type: 'string', format: 'uri', 'x-label': { en: 'Streaming endpoint address', vi: 'Địa chỉ endpoint truyền trực tiếp' } },
        region: { type: 'string', enum: ['asia-southeast1-singapore', 'europe-west4-netherlands'] },
        options: { type: 'object' },
      },
      required: ['endpoint', 'region'],
    },
    secret_fields: [{ id: 'api_key', label: { en: 'API key', vi: 'API key' }, required: true }],
  },
  { id: 'local-mt', kind: 'translate', locality: 'local', display_name: { en: 'Local translator', vi: 'Dịch trên máy' }, config_schema: {}, secret_fields: [] },
];

const profiles: ProfileView[] = [
  { id: 'p1', adapter_id: 'demo-stt', kind: 'stt', name: 'Work meetings with the regional team', config: {}, allow_insecure_network: false, has_secret: false, secret_error: 'PROVIDER_SECRET_PENDING' },
  { id: 'p2', adapter_id: 'local-mt', kind: 'translate', name: 'Offline', config: {}, allow_insecure_network: false, has_secret: false, secret_error: null },
];

const api: SettingsApi = {
  adapters: async () => adapters,
  listProfiles: async () => profiles,
  saveProfile: async () => ({ id: 'x', secret_error: null }),
  testProfile: async () => ({ ok: false, latency_ms: 0, error_code: 'PROVIDER_UNSUPPORTED_LANGUAGE' }),
};

const tick = () => new Promise((r) => setTimeout(r, 0));
async function settle() {
  for (let i = 0; i < 5; i++) {
    await tick();
    flushSync();
  }
}

function click(selector: string) {
  document.querySelector<HTMLElement>(selector)?.click();
}

async function openForm() {
  click('section button.primary');
  await settle();
  const select = document.querySelector<HTMLSelectElement>('form select')!;
  select.value = 'demo-stt';
  select.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  const insecure = [...document.querySelectorAll<HTMLInputElement>('form input[type=checkbox]')].at(-1)!;
  insecure.click();
  await settle();
  click('button[type=submit]');
  await settle();
}

function overflowing(): string[] {
  const width = document.documentElement.clientWidth;
  const bad: string[] = [];
  if (document.documentElement.scrollWidth > width) bad.push(`page scrollWidth ${document.documentElement.scrollWidth} > ${width}`);
  for (const el of document.querySelectorAll<HTMLElement>('#app *')) {
    const box = el.getBoundingClientRect();
    if (box.width > 0 && (box.left < 0 || box.right > width + 0.5)) {
      bad.push(`${el.tagName.toLowerCase()}${el.className ? '.' + el.className.split(' ').join('.') : ''} right=${Math.round(box.right)}`);
    }
    if (el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== 'visible') {
      bad.push(`${el.tagName.toLowerCase()} clips text (${el.scrollWidth} > ${el.clientWidth})`);
    }
  }
  return bad;
}

// Headless Chrome will not shrink its window below 500px, so the app runs in an iframe of exact width.
function host() {
  const params = new URLSearchParams(location.search);
  const frame = document.createElement('iframe');
  frame.style.cssText = `width:${params.get('width') ?? 960}px;height:900px;border:0;display:block`;
  frame.src = `${location.pathname}?frame=1&lang=${params.get('lang') ?? 'en'}`;
  document.body.append(frame);
}

async function run() {
  const params = new URLSearchParams(location.search);
  localStorage.setItem('parley.locale', params.get('lang') ?? 'en');
  mount(App, { target: document.getElementById('app')!, props: { api } });
  await settle();
  click('nav button:last-child');
  await settle();
  click('.profile .actions button:last-child');
  await settle();
  const result: Record<string, unknown> = { viewport: document.documentElement.clientWidth, list: overflowing() };
  await openForm();
  result.form = overflowing();
  const out = document.createElement('pre');
  out.id = 'layout-result';
  out.textContent = JSON.stringify(result);
  window.parent.document.body.append(out);
}

if (window === window.parent) host();
else void run();
