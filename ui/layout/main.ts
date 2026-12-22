import { flushSync, mount } from 'svelte';
import '../src/app.css';
import App from '../src/App.svelte';
import type { HistoryApi } from '../src/lib/history';
import type { AdapterView, ProfileView, SettingsApi } from '../src/lib/ipc';
import type { SessionApi } from '../src/lib/session';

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

const started = Date.UTC(2026, 11, 22, 2, 0);
const historyApi: HistoryApi = {
  list: async () => ({
    mode: 'ephemeral', reason: 'KEYCHAIN_UNAVAILABLE',
    sessions: [{
      session_id: 's1', title: 'Quarterly planning with the regional partner team and external vendors', started_at: started,
      ended_at: started + 3_600_000, status: 'interrupted', meeting_langs: ['en', 'vi'], output_lang: 'vi', segment_count: 720,
      has_notes: true, ephemeral: true,
    }],
  }),
  get: async () => ({
    session: (await historyApi.list()).sessions[0],
    transcript: [{
      segment_id: 'a', source: 'remote', seq: 1, start_ms: 3_599_000, end_ms: 3_600_000, lang: 'en',
      text: 'https://example.com/a/very/long/link/that/should/wrap/inside/the/transcript/panel/without/overflowing',
      translations: [{ lang: 'vi', text: 'Chúng ta sẽ chốt kế hoạch phát hành bản beta vào thứ Hai tuần sau.', status: 'ok' }],
    }],
  }),
  remove: async () => undefined,
  notes: async () => ({
    status: 'ready', error_code: null,
    notes: {
      languages: ['en', 'vi'],
      summary: { en: 'The team agreed on the beta release plan and the owners for each follow-up.', vi: 'Nhóm thống nhất kế hoạch phát hành beta và người phụ trách từng việc tiếp theo.' },
      decisions: [{ en: 'Ship the beta next Monday.', vi: 'Phát hành beta vào thứ Hai tuần sau.', segment_ids: ['a'] }],
      action_items: [{ text: { en: 'Send the release checklist to everyone.', vi: 'Gửi checklist phát hành cho mọi người.' }, owner: 'Nguyễn Thị Lan', due: 'Friday', segment_ids: ['a'] }],
    },
  }),
  regenerate: async () => ({ status: 'generating', notes: null, error_code: null }),
  exportMarkdown: async () => ({ saved: true }),
};
const llm: ProfileView = { id: 'p3', adapter_id: 'demo-llm', kind: 'llm', name: 'Notes', config: {}, allow_insecure_network: false, has_secret: true, secret_error: null };
const sessionApi: SessionApi = {
  start: async () => { throw new Error('unused'); },
  stop: async () => undefined,
  setOutputLang: async () => undefined,
  switchProvider: async () => undefined,
  consentStatus: async (ids) => ({
    version: 1, acked: false,
    providers: ids.map((id) => ({
      kind: profiles.find((p) => p.id === id)?.kind ?? 'llm', profile_id: id, name: 'Work meetings with the regional team',
      adapter_id: 'demo-stt', adapter_name: { en: 'Demo speech recognition service', vi: 'Dịch vụ nhận dạng giọng nói mẫu' },
      endpoint: 'wss://speech.example.com/v1/stream/realtime-transcription', locality: 'cloud',
    })),
  }),
  consentAck: async () => { throw new Error('unused'); },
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
    if (el.closest('.sr-only')) continue;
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
  mount(App, { target: document.getElementById('app')!, props: { api: { ...api, listProfiles: async () => [...profiles, llm] }, sessionApi, historyApi } });
  await settle();
  const session = overflowing();
  click('nav button:nth-child(2)');
  await settle();
  const history = overflowing();
  click('.session-item');
  await settle();
  const historyDetail = overflowing();
  click('.detail-head button.danger');
  await settle();
  historyDetail.push(...overflowing());
  click('nav button:last-child');
  await settle();
  click('.profile .actions button:last-child');
  await settle();
  const result: Record<string, unknown> = { viewport: document.documentElement.clientWidth, list: overflowing(), session, history, historyDetail };
  await openForm();
  result.form = overflowing();
  const out = document.createElement('pre');
  out.id = 'layout-result';
  out.textContent = JSON.stringify(result);
  window.parent.document.body.append(out);
}

if (window === window.parent) host();
else void run();
