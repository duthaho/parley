import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import App from './App.svelte';
import { tauriSettingsApi, type AdapterView, type ProfileView, type SettingsApi } from './lib/ipc';
import { tauriSessionApi, type SessionEvent } from './lib/session';

vi.mock('./lib/ipc', async (original) => ({
  ...await original<typeof import('./lib/ipc')>(),
  tauriSettingsApi: {
    adapters: vi.fn(), listProfiles: vi.fn(), saveProfile: vi.fn(), testProfile: vi.fn(),
  },
}));
vi.mock('./lib/overlay', () => ({
  tauriOverlayHost: {
    publish: vi.fn(async () => undefined),
    onReady: vi.fn(async () => () => undefined),
    onHidden: vi.fn(async () => () => undefined),
  },
}));
vi.mock('./lib/session', async (original) => ({
  ...await original<typeof import('./lib/session')>(),
  tauriSessionApi: {
    start: vi.fn(), stop: vi.fn(), setOutputLang: vi.fn(), switchProvider: vi.fn(),
    consentStatus: vi.fn(), consentAck: vi.fn(),
  },
}));

const adapters: AdapterView[] = ['stt', 'translate'].map((kind) => ({
  id: `test-${kind}`, kind: kind as 'stt' | 'translate',
  display_name: { en: kind, vi: kind }, locality: 'cloud', secret_fields: [],
  config_schema: {
    type: 'object', required: ['endpoint'],
    properties: { endpoint: { type: 'string', format: 'uri' } },
  },
}));
let profiles: ProfileView[];
let component: ReturnType<typeof mount> | undefined;
let acked: Set<string>;

// Mirrors core: an ack covers a profile at its current endpoint.
function consentStatus(ids: string[]) {
  const chosen = ids.map((id) => profiles.find((p) => p.id === id)!);
  return {
    version: 1,
    acked: chosen.every((p) => acked.has(`${p.id}|${String(p.config.endpoint)}`)),
    providers: chosen.map((p) => ({
      kind: p.kind, profile_id: p.id, name: p.name, adapter_id: p.adapter_id,
      adapter_name: { en: p.adapter_id, vi: p.adapter_id }, endpoint: String(p.config.endpoint), locality: 'cloud' as const,
    })),
  };
}

beforeEach(() => {
  profiles = [];
  acked = new Set();
  vi.mocked(tauriSessionApi.consentStatus).mockImplementation(async (ids) => consentStatus(ids));
  vi.mocked(tauriSessionApi.consentAck).mockImplementation(async (_version, ids) => {
    for (const p of consentStatus(ids).providers) acked.add(`${p.profile_id}|${p.endpoint}`);
    return consentStatus(ids);
  });
  vi.mocked(tauriSettingsApi.adapters).mockImplementation(async () => adapters);
  vi.mocked(tauriSettingsApi.listProfiles).mockImplementation(async () => structuredClone(profiles));
  vi.mocked(tauriSettingsApi.saveProfile).mockImplementation(async (input) => {
    const adapter = adapters.find((a) => a.id === input.adapter_id)!;
    const profile: ProfileView = {
      id: input.id ?? `profile-${profiles.length}`, adapter_id: input.adapter_id,
      kind: adapter.kind, name: input.name, config: input.config,
      has_secret: false, secret_error: null, allow_insecure_network: false,
    };
    profiles = [...profiles.filter((p) => p.id !== profile.id), profile];
    return { id: profile.id, secret_error: null };
  });
});
afterEach(() => {
  if (component) unmount(component);
  component = undefined;
  document.body.innerHTML = '';
  localStorage.clear();
  vi.clearAllMocks();
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setTimeout(resolve, 0));
    flushSync();
  }
}
function button(text: string): HTMLButtonElement {
  const result = [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
  if (!result) throw new Error(`Missing button: ${text}`);
  return result;
}
function field(text: string): HTMLInputElement | HTMLSelectElement {
  const label = [...document.querySelectorAll('label')].find((l) => l.textContent?.trim().startsWith(text));
  if (!label) throw new Error(`Missing label: ${text}`);
  return document.getElementById(label.htmlFor) as HTMLInputElement | HTMLSelectElement;
}
function type(text: string, value: string) {
  const input = field(text);
  input.value = value;
  input.dispatchEvent(new Event(input instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
  flushSync();
}
async function click(text: string) {
  button(text).click();
  await settle();
}
async function render() {
  localStorage.setItem('parley.locale', 'en');
  component = mount(App, { target: document.body, props: { isLinux: true } });
  await settle();
}
async function addProfile(kind: 'stt' | 'translate', name: string) {
  await click('Add profile');
  type('Provider', `test-${kind}`);
  type('Profile name', name);
  type('endpoint', `https://${kind}.example.com`);
  await click('Save');
}

it('uses profiles saved under Providers when returning to Live captions without restarting', async () => {
  await render();
  await click('Open provider settings');
  await addProfile('stt', 'Meeting speech');
  await addProfile('translate', 'Meeting translation');
  expect(profiles).toHaveLength(2);
  await click('Live captions');

  const panel = document.querySelector('main.session')!;
  expect(panel.querySelector('#stt-profile'), 'saved STT must be selectable immediately').not.toBeNull();
  expect(panel.querySelector('#translate-profile')?.textContent).toContain('Meeting translation');
  expect(panel.textContent).toContain('https://stt.example.com');
  expect(panel.textContent).toContain('https://translate.example.com');
});

it('shows an edited destination and requires fresh consent before starting', async () => {
  profiles = adapters.map((adapter, index) => ({
    id: `profile-${index}`, adapter_id: adapter.id, kind: adapter.kind,
    name: adapter.kind, config: { endpoint: `https://${adapter.kind}.example.com` },
    has_secret: false, secret_error: null, allow_insecure_network: false,
  }));
  await render();
  await click('I understand and agree');
  await click('Providers');
  await click('Edit');
  type('endpoint', 'https://replacement.example.com');
  await click('Save');
  await click('Live captions');

  expect(profiles.find((p) => p.kind === 'stt')?.config.endpoint).toBe('https://replacement.example.com');
  expect.soft(document.querySelector('main.session')?.textContent).toContain('https://replacement.example.com');
  expect.soft(button('I understand and agree')).toBeTruthy();
});

it('keeps the running session and transcript when visiting Providers and returning', async () => {
  profiles = adapters.map((adapter, index) => ({
    id: `profile-${index}`, adapter_id: adapter.id, kind: adapter.kind,
    name: adapter.kind, config: { endpoint: `https://${adapter.kind}.example.com` },
    has_secret: false, secret_error: null, allow_insecure_network: false,
  }));
  let emit: (event: SessionEvent) => void = () => undefined;
  vi.mocked(tauriSessionApi.start).mockImplementation(async (_input, onEvent) => {
    emit = onEvent;
    return { session_id: 'meeting', history: 'ephemeral', history_reason: 'KEYCHAIN_UNAVAILABLE' };
  });
  await render();
  await click('I understand and agree');
  await click('Start captions');
  emit({
    type: 'caption.final', segment_tmp_id: 'utterance', segment_id: 'segment', session_id: 'meeting',
    source: 'remote', seq: 1, start_ms: 0, end_ms: 1000, lang: 'en', text: 'Preserve this transcript',
  });
  flushSync();
  await click('Providers');
  await click('Live captions');

  expect(document.querySelector('main.session')?.textContent).toContain('Preserve this transcript');
  expect(button('Stop')).toBeTruthy();
  expect(tauriSessionApi.start).toHaveBeenCalledTimes(1);
  expect(tauriSessionApi.stop).not.toHaveBeenCalled();
});

it('refreshes profiles saved during a running session without stopping it or losing the transcript', async () => {
  profiles = adapters.map((adapter, index) => ({
    id: `profile-${index}`, adapter_id: adapter.id, kind: adapter.kind,
    name: adapter.kind, config: { endpoint: `https://${adapter.kind}.example.com` },
    has_secret: false, secret_error: null, allow_insecure_network: false,
  }));
  let emit: (event: SessionEvent) => void = () => undefined;
  vi.mocked(tauriSessionApi.start).mockImplementation(async (_input, onEvent) => {
    emit = onEvent;
    return { session_id: 'meeting', history: 'ephemeral', history_reason: 'KEYCHAIN_UNAVAILABLE' };
  });
  await render();
  await click('I understand and agree');
  await click('Start captions');
  emit({
    type: 'caption.final', segment_tmp_id: 'utterance', segment_id: 'segment', session_id: 'meeting',
    source: 'remote', seq: 1, start_ms: 0, end_ms: 1000, lang: 'en', text: 'Preserve this transcript',
  });
  flushSync();
  await click('Providers');
  await addProfile('stt', 'Backup speech');
  await click('Live captions');

  expect(document.querySelector('#stt-profile')?.textContent).toContain('Backup speech');
  expect(document.querySelector('main.session')?.textContent).toContain('Preserve this transcript');
  expect(button('Stop')).toBeTruthy();
  expect(tauriSessionApi.start).toHaveBeenCalledTimes(1);
  expect(tauriSessionApi.stop).not.toHaveBeenCalled();
});

it('switches the whole UI language and remembers the choice', async () => {
  const api: SettingsApi = {
    adapters: vi.fn(async () => []),
    listProfiles: vi.fn(async () => []),
    saveProfile: vi.fn(),
    testProfile: vi.fn(),
  };
  localStorage.setItem('parley.locale', 'en');
  component = mount(App, { target: document.body, props: { api } });
  await settle();
  await click('Providers');
  expect(document.querySelector('h1')?.textContent).toBe('Providers');
  expect(document.documentElement.lang).toBe('en');

  const select = document.getElementById('ui-language') as HTMLSelectElement;
  select.value = 'vi';
  select.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();

  expect(document.querySelector('h1')?.textContent).toBe('Nhà cung cấp');
  expect(document.querySelector('label[for="ui-language"]')?.textContent).toBe('Ngôn ngữ');
  expect(document.body.textContent).toContain('Bản build này chưa có adapter');
  expect(document.documentElement.lang).toBe('vi');
  expect(localStorage.getItem('parley.locale')).toBe('vi');
});
