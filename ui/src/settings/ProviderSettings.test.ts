import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { translator } from '../lib/i18n';
import type { AdapterView, ProfileView, SaveProfileInput, SettingsApi } from '../lib/ipc';
import ProviderSettings from './ProviderSettings.svelte';

const adapter: AdapterView = {
  id: 'demo-stt',
  kind: 'stt',
  display_name: { en: 'Demo STT', vi: 'STT mẫu' },
  config_schema: {
    type: 'object',
    properties: {
      endpoint: { type: 'string', format: 'uri', 'x-label': { en: 'Endpoint', vi: 'Địa chỉ' } },
      region: { type: 'string', enum: ['us', 'eu'] },
      timeout_ms: { type: 'integer' },
    },
    required: ['endpoint'],
  },
  secret_fields: [
    { id: 'api_key', label: { en: 'API key', vi: 'API key' }, required: true },
    { id: 'project', label: { en: 'Project key', vi: 'Key dự án' }, required: true },
  ],
  locality: 'cloud',
};

function profile(over: Partial<ProfileView> = {}): ProfileView {
  return {
    id: 'p1', adapter_id: 'demo-stt', kind: 'stt', name: 'Work', config: { endpoint: 'https://stt.example.com' },
    allow_insecure_network: false, has_secret: true, secret_error: null, ...over,
  };
}

function fakeApi(over: Partial<SettingsApi> = {}, profiles: ProfileView[] = []) {
  const api = {
    adapters: vi.fn(async () => [adapter]),
    listProfiles: vi.fn(async () => profiles),
    saveProfile: vi.fn(async (input: SaveProfileInput) => ({ id: input.id ?? 'new-id', secret_error: null as string | null })),
    testProfile: vi.fn(async () => ({ ok: true, latency_ms: 42, error_code: null as string | null })),
    ...over,
  };
  return api;
}

let component: ReturnType<typeof mount> | null = null;
afterEach(() => {
  if (component) unmount(component);
  component = null;
  document.body.innerHTML = '';
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
}

async function render(api: SettingsApi, locale: 'en' | 'vi' = 'en') {
  component = mount(ProviderSettings, { target: document.body, props: { api, t: translator(locale) } });
  await settle();
}

function byLabel<T extends HTMLElement>(text: string): T {
  const label = [...document.querySelectorAll('label')].find((l) => l.textContent?.trim().startsWith(text));
  if (!label) throw new Error(`no label ${text}`);
  return document.getElementById(label.htmlFor) as T;
}

function button(text: string): HTMLButtonElement {
  const b = [...document.querySelectorAll('button')].find((x) => x.textContent?.trim() === text);
  if (!b) throw new Error(`no button ${text}`);
  return b;
}

function type(el: HTMLInputElement | HTMLSelectElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
  flushSync();
}

async function click(el: HTMLElement) {
  el.click();
  await settle();
}

async function openNewForm() {
  await click(button('Add profile'));
  type(byLabel<HTMLSelectElement>('Provider'), 'demo-stt');
}

describe('ProviderSettings', () => {
  it('explains when the build has no adapters', async () => {
    await render(fakeApi({ adapters: vi.fn(async () => []) }));
    expect(document.body.textContent).toContain('no provider adapters yet');
  });

  it('shows a retryable error when settings cannot load', async () => {
    const api = fakeApi({ listProfiles: vi.fn().mockRejectedValueOnce({ code: 'CONFIG_VERSION_UNSUPPORTED' }).mockResolvedValue([]) });
    await render(api);
    expect(document.querySelector('[role=alert]')?.textContent).toContain('newer Parley version');
    await click(button('Try again'));
    expect(document.body.textContent).toContain('No profiles yet');
  });

  it('renders the form from the descriptor in the selected locale', async () => {
    await render(fakeApi(), 'vi');
    await click(button('Thêm profile'));
    type(byLabel<HTMLSelectElement>('Nhà cung cấp'), 'demo-stt');
    expect(byLabel<HTMLInputElement>('Địa chỉ').type).toBe('url');
    expect(byLabel<HTMLSelectElement>('region').options.length).toBe(3);
    expect(byLabel<HTMLInputElement>('Key dự án').type).toBe('password');
  });

  it('saves typed config and keys, then clears key inputs', async () => {
    const api = fakeApi();
    await render(api);
    await openNewForm();
    type(byLabel('Profile name'), ' Team ');
    type(byLabel('Endpoint'), 'https://stt.example.com');
    type(byLabel<HTMLSelectElement>('region'), '"eu"');
    type(byLabel('timeout_ms'), '3000');
    type(byLabel('API key'), 'sk-secret');
    type(byLabel('Project key'), 'proj-secret');
    await click(button('Save'));

    expect(api.saveProfile).toHaveBeenCalledWith({
      id: undefined, adapter_id: 'demo-stt', name: 'Team', allow_insecure_network: false,
      config: { endpoint: 'https://stt.example.com', region: 'eu', timeout_ms: 3000 },
      secrets: { api_key: 'sk-secret', project: 'proj-secret' },
    });
    expect(document.querySelector('[role=status]')?.textContent).toBe('Profile saved.');
    expect(document.querySelector('form')).toBeNull();
    expect([...document.querySelectorAll('input')].some((i) => i.value.includes('secret'))).toBe(false);
    expect(api.listProfiles).toHaveBeenCalledTimes(2);
  });

  it('requires all required fields and keys on create', async () => {
    const api = fakeApi();
    await render(api);
    await openNewForm();
    type(byLabel('API key'), 'sk-secret');
    await click(button('Save'));
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(document.querySelector('[role=alert]')?.textContent).toBe('Check the highlighted fields.');
    expect(byLabel('Profile name').getAttribute('aria-invalid')).toBe('true');
    expect(byLabel('Endpoint').getAttribute('aria-invalid')).toBe('true');
    expect(byLabel('Project key').getAttribute('aria-invalid')).toBe('true');
  });

  it('keeps stored keys when editing without entering new ones', async () => {
    const api = fakeApi({}, [profile()]);
    await render(api);
    await click(button('Edit'));
    expect(byLabel<HTMLSelectElement>('Provider').disabled).toBe(true);
    expect(byLabel<HTMLInputElement>('Endpoint').value).toBe('https://stt.example.com');
    expect(byLabel<HTMLInputElement>('API key').value).toBe('');
    type(byLabel('Profile name'), 'Home');
    await click(button('Save'));
    const input = vi.mocked(api.saveProfile).mock.calls[0][0];
    expect(input).toMatchObject({ id: 'p1', name: 'Home' });
    expect('secrets' in input).toBe(false);
  });

  it('does not let a partial key edit drop the other keys', async () => {
    const api = fakeApi({}, [profile()]);
    await render(api);
    await click(button('Edit'));
    type(byLabel('API key'), 'sk-new');
    await click(button('Save'));
    expect(api.saveProfile).not.toHaveBeenCalled();
    expect(byLabel('Project key').getAttribute('aria-invalid')).toBe('true');
  });

  it('offers session-only use only after an explicit choice when the keychain fails', async () => {
    const save = vi.fn(async (input: SaveProfileInput) => ({
      id: 'new-id', secret_error: input.session_only ? null : 'KEYCHAIN_UNAVAILABLE',
    }));
    const api = fakeApi({ saveProfile: save });
    await render(api);
    await openNewForm();
    type(byLabel('Profile name'), 'Team');
    type(byLabel('Endpoint'), 'https://stt.example.com');
    type(byLabel('API key'), 'k1');
    type(byLabel('Project key'), 'k2');
    await click(button('Save'));

    expect(save).toHaveBeenCalledTimes(1);
    expect(save.mock.calls[0][0].session_only).toBeUndefined();
    expect(document.body.textContent).toContain('The key was not saved to the keychain');
    expect(document.body.textContent).toContain('No system keychain is available.');
    expect([...document.querySelectorAll('input')].some((i) => i.value === 'k1')).toBe(false);

    await click(button('Use for this session only'));
    expect(save).toHaveBeenCalledTimes(2);
    expect(save.mock.calls[1][0]).toMatchObject({ id: 'new-id', session_only: true, secrets: { api_key: 'k1', project: 'k2' } });
    expect(document.querySelector('[role=status]')?.textContent).toBe('Key is active for this session only.');
  });

  it('can discard the key instead of using it for the session', async () => {
    const save = vi.fn(async () => ({ id: 'new-id', secret_error: 'KEYCHAIN_LOCKED' }));
    await render(fakeApi({ saveProfile: save }));
    await openNewForm();
    type(byLabel('Profile name'), 'Team');
    type(byLabel('Endpoint'), 'https://stt.example.com');
    type(byLabel('API key'), 'k1');
    type(byLabel('Project key'), 'k2');
    await click(button('Save'));
    await click(button('Discard key'));
    expect(save).toHaveBeenCalledTimes(1);
    expect(document.body.textContent).not.toContain('The key was not saved');
  });

  it('enables insecure network only after accepting the warning', async () => {
    const api = fakeApi({}, [profile()]);
    await render(api);
    await click(button('Edit'));
    const box = byLabel<HTMLInputElement>('Allow unencrypted HTTP');
    box.click();
    flushSync();
    expect(box.checked).toBe(false);
    await click(button('Cancel'));
    expect(byLabel<HTMLInputElement>('Allow unencrypted HTTP').checked).toBe(false);

    byLabel<HTMLInputElement>('Allow unencrypted HTTP').click();
    flushSync();
    await click(button('I understand, allow it'));
    expect(byLabel<HTMLInputElement>('Allow unencrypted HTTP').checked).toBe(true);
    await click(button('Save'));
    expect(vi.mocked(api.saveProfile).mock.calls[0][0].allow_insecure_network).toBe(true);
  });

  it('shows key status and connection test results per profile', async () => {
    const test = vi.fn()
      .mockResolvedValueOnce({ ok: true, latency_ms: 42, error_code: null })
      .mockResolvedValueOnce({ ok: false, latency_ms: 10000, error_code: 'PROVIDER_TIMEOUT' })
      .mockRejectedValueOnce({ code: 'PROVIDER_SECRET_PENDING' });
    await render(fakeApi({ testProfile: test }, [profile(), profile({ id: 'p2', name: 'Lost', has_secret: false, secret_error: 'PROVIDER_SECRET_MISSING' })]));
    expect(document.body.textContent).toContain('Key saved');
    expect(document.body.textContent).toContain('The key is missing. Enter it again.');

    const testWork = document.querySelector<HTMLButtonElement>('button[aria-label="Test connection: Work"]')!;
    await click(testWork);
    expect(document.body.textContent).toContain('Connected in 42 ms');
    await click(testWork);
    expect(document.body.textContent).toContain('The provider did not respond in time.');
    await click(document.querySelector<HTMLButtonElement>('button[aria-label="Test connection: Lost"]')!);
    expect(document.body.textContent).toContain('A previous key update did not finish.');
    expect(test).toHaveBeenNthCalledWith(3, 'p2');
  });
});
