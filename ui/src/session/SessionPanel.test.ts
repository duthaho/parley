import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { OverlaySnapshot } from '../lib/captions';
import { translator } from '../lib/i18n';
import type { Locale, ProfileView, SettingsApi } from '../lib/ipc';
import type { OverlayHost } from '../lib/overlay';
import type { SessionApi, SessionEvent, Started, StartInput } from '../lib/session';
import SessionPanel from './SessionPanel.svelte';

function profile(id: string, kind: 'stt' | 'translate', name: string, endpoint: string): ProfileView {
  return {
    id, adapter_id: kind === 'stt' ? 'soniox' : 'openai-compatible', kind, name, config: { endpoint },
    allow_insecure_network: false, has_secret: true, secret_error: null,
  };
}

const defaultProfiles = [
  profile('stt1', 'stt', 'Soniox work', 'wss://stt.example.com'),
  profile('stt2', 'stt', 'Soniox backup', 'wss://backup.example.com'),
  profile('tr1', 'translate', 'Mini model', 'https://llm.example.com/v1'),
];

function settingsApi(profiles: ProfileView[] = defaultProfiles): SettingsApi {
  return {
    adapters: vi.fn(async () => []),
    listProfiles: vi.fn(async () => profiles),
    saveProfile: vi.fn(),
    testProfile: vi.fn(),
  };
}

function sessionApi(started: Partial<Started> = {}) {
  let emit: (event: SessionEvent) => void = () => undefined;
  const api = {
    start: vi.fn(async (_input: StartInput, onEvent: (event: SessionEvent) => void) => {
      emit = onEvent;
      return { session_id: 'sess', history: 'persistent', history_reason: null, ...started } as Started;
    }),
    stop: vi.fn(async () => undefined),
    setOutputLang: vi.fn(async () => undefined),
    switchProvider: vi.fn(async () => undefined),
  } satisfies SessionApi;
  return { api, emit: (event: SessionEvent) => { emit(event); flushSync(); } };
}

function overlayHost() {
  const published: OverlaySnapshot[] = [];
  let hidden: () => void = () => undefined;
  const host = {
    show: vi.fn(async () => undefined),
    hide: vi.fn(async () => undefined),
    publish: vi.fn(async (snapshot: OverlaySnapshot) => { published.push(snapshot); }),
    onReady: vi.fn(async () => () => undefined),
    onHidden: vi.fn(async (callback: () => void) => {
      hidden = callback;
      return () => undefined;
    }),
  } satisfies OverlayHost;
  return { host, published, hiddenFromOverlay: () => { hidden(); flushSync(); } };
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

async function render(opts: { settings?: SettingsApi; session?: SessionApi; overlay?: OverlayHost; isLinux?: boolean; onopenproviders?: () => void; locale?: Locale } = {}) {
  component = mount(SessionPanel, {
    target: document.body,
    props: {
      settingsApi: opts.settings ?? settingsApi(),
      sessionApi: opts.session ?? sessionApi().api,
      overlay: opts.overlay ?? overlayHost().host,
      t: translator(opts.locale ?? 'en'),
      isLinux: opts.isLinux ?? true,
      onopenproviders: opts.onopenproviders ?? (() => undefined),
    },
  });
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

function choose(el: HTMLSelectElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event('change', { bubbles: true }));
  flushSync();
}

function check(el: HTMLInputElement, checked = true) {
  el.checked = checked;
  el.dispatchEvent(new Event('change', { bubbles: true }));
  flushSync();
}

function type(el: HTMLInputElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}

async function startSession() {
  check(byLabel('I understand'));
  button('Start captions').click();
  await settle();
}

describe('SessionPanel', () => {
  for (const [locale, sttFields, translationFields, acknowledgment] of [
    ['en', ['audio', 'glossary', 'aliases'], ['text', 'context', 'glossary'], ['glossary', 'context']],
    ['vi', ['audio', 'thuật ngữ', 'cách gọi khác'], ['văn bản', 'ngữ cảnh', 'thuật ngữ'], ['thuật ngữ', 'ngữ cảnh']],
  ] as const) {
    it(`discloses glossary and context transmission in the ${locale} consent`, async () => {
      await render({ locale });
      const consent = document.querySelector('.consent')!;
      const sentences = consent.querySelector('p')!.textContent!.toLowerCase().split(/(?<=\.)\s+/);
      const speech = sentences.find((s) => s.includes('wss://stt.example.com'))!;
      const translation = sentences.find((s) => s.includes('https://llm.example.com/v1'))!;
      expect(speech).toBeDefined();
      expect(translation).toBeDefined();
      for (const field of sttFields) expect(speech).toContain(field);
      for (const field of translationFields) expect(translation).toContain(field);
      const label = consent.querySelector('label')!.textContent!.toLowerCase();
      for (const field of acknowledgment) expect(label).toContain(field);
      expect(consent.querySelector<HTMLInputElement>('input[type=checkbox]')!.checked).toBe(false);
    });
  }

  it('sends the user to provider settings when a required profile kind is missing', async () => {
    const onopenproviders = vi.fn();
    await render({ settings: settingsApi([defaultProfiles[0]]), onopenproviders });
    expect(document.body.textContent).toContain('Add a speech-to-text profile and a translation profile');
    button('Open provider settings').click();
    expect(onopenproviders).toHaveBeenCalled();
  });

  it('refuses to start without consent and names the endpoints that will receive data', async () => {
    const { api } = sessionApi();
    await render({ session: api });
    expect(document.body.textContent).toContain('wss://stt.example.com');
    expect(document.body.textContent).toContain('https://llm.example.com/v1');
    button('Start captions').click();
    await settle();
    expect(api.start).not.toHaveBeenCalled();
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('Confirm where meeting audio and text are sent');
  });

  it('resets consent when the destination profile changes before start', async () => {
    await render();
    check(byLabel('I understand'));
    choose(byLabel('Speech-to-text profile'), 'stt2');
    expect(byLabel<HTMLInputElement>('I understand').checked).toBe(false);
    expect(document.body.textContent).toContain('wss://backup.example.com');
  });

  it('starts a Linux session with system audio and the chosen languages', async () => {
    const { api } = sessionApi();
    await render({ session: api });
    choose(byLabel('Translate into'), 'vi');
    check(byLabel('My microphone'));
    await startSession();
    expect(api.start).toHaveBeenCalledWith(
      {
        meeting_langs: ['en', 'vi'],
        output_lang: 'vi',
        stt_profile_id: 'stt1',
        translate_profile_id: 'tr1',
        capture: [
          { type: 'pulse', source: 'remote', device: null },
          { type: 'pulse', source: 'mic', device: null },
        ],
        consent_acked: true,
      },
      expect.any(Function),
    );
    expect(button('Stop')).toBeTruthy();
    expect(document.body.textContent).toContain('History is saved encrypted');
  });

  it('requires an absolute WAV path and offers only WAV where native capture is not available', async () => {
    const { api } = sessionApi();
    await render({ session: api, isLinux: false });
    const mode = document.getElementById('mode-remote') as HTMLSelectElement;
    expect([...mode.options].map((o) => o.value)).toEqual(['wav']);
    type(byLabel('Absolute path of the WAV file for Meeting audio'), 'meeting.wav');
    await startSession();
    expect(api.start).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain('Enter an absolute path to a WAV file.');
    type(byLabel('Absolute path of the WAV file for Meeting audio'), 'C:\\audio\\meeting.wav');
    button('Start captions').click();
    await settle();
    expect(api.start.mock.calls[0][0].capture).toEqual([{ type: 'wav', source: 'remote', path: 'C:\\audio\\meeting.wav' }]);
  });

  it('shows the backend error code as a message when start fails', async () => {
    const { api } = sessionApi();
    api.start.mockRejectedValueOnce({ code: 'CAPTURE_DEVICE_UNAVAILABLE' });
    await render({ session: api });
    await startSession();
    expect(document.body.textContent).toContain('The audio device is not available.');
    expect(button('Start captions').disabled).toBe(false);
  });

  it('renders captions as plain text with source, timestamp and translation', async () => {
    const { api, emit } = sessionApi();
    await render({ session: api });
    await startSession();
    emit({ type: 'caption.partial', segment_tmp_id: 't', source: 'mic', text: 'I think' });
    expect(document.body.textContent).toContain('speaking…');
    emit({
      type: 'caption.final', segment_tmp_id: 'u', segment_id: 's1', session_id: 'sess', source: 'remote', seq: 1,
      start_ms: 61_000, end_ms: 62_000, lang: 'en', text: '<img src=x onerror=alert(1)> **ship it**',
    });
    emit({ type: 'translation.final', segment_id: 's1', lang: 'vi', text: '<b>giao hàng</b>', same_language: false });
    const row = document.querySelector('[data-source="remote"]') as HTMLElement;
    expect(row.querySelector('img, b, strong')).toBeNull();
    expect(row.textContent).toContain('<img src=x onerror=alert(1)> **ship it**');
    expect(row.textContent).toContain('<b>giao hàng</b>');
    expect(row.textContent).toContain('Meeting audio');
    expect(row.querySelector('time')?.textContent).toBe('01:01');
  });

  it('keeps the original visible and reports provider trouble, gaps and unsaved history', async () => {
    const { api, emit } = sessionApi({ history: 'ephemeral', history_reason: 'KEYCHAIN_UNAVAILABLE' });
    await render({ session: api });
    await startSession();
    expect(document.body.textContent).toContain('History is not saved');
    expect(document.body.textContent).toContain('No system keychain is available.');
    emit({
      type: 'caption.final', segment_tmp_id: 'u', segment_id: 's1', session_id: 'sess', source: 'remote', seq: 1,
      start_ms: 0, end_ms: 1, lang: 'en', text: 'Budget is approved',
    });
    emit({ type: 'translation.error', segment_id: 's1', lang: 'en', error_code: 'PROVIDER_TIMEOUT' });
    emit({ type: 'provider.status', kind: 'stt', state: 'failed', error_code: 'PROVIDER_NETWORK' });
    emit({ type: 'session.gap', source: 'remote', from_ms: 5000, to_ms: 9000, error_code: 'PROVIDER_NETWORK' });
    const text = document.body.textContent ?? '';
    expect(text).toContain('Budget is approved');
    expect(text).toContain('Translation failed: The provider did not respond in time.');
    expect(text).toContain('Failed — switch provider to continue');
    expect(text).toContain('Meeting audio: no captions 00:05–00:09.');
  });

  it('switches provider and output language mid-session without clearing the transcript', async () => {
    const { api, emit } = sessionApi();
    await render({ session: api });
    await startSession();
    emit({
      type: 'caption.final', segment_tmp_id: 'u', segment_id: 's1', session_id: 'sess', source: 'remote', seq: 1,
      start_ms: 0, end_ms: 1, lang: 'en', text: 'Keep me',
    });
    choose(byLabel('Speech-to-text profile'), 'stt2');
    await settle();
    expect(api.switchProvider).toHaveBeenCalledWith('sess', 'stt', 'stt2');
    expect(document.body.textContent).toContain('Speech-to-text switched to Soniox backup.');
    choose(byLabel('Translate into'), 'ja');
    await settle();
    expect(api.setOutputLang).toHaveBeenCalledWith('sess', 'ja');
    expect(document.body.textContent).toContain('Translating into Japanese from now on.');
    expect(document.body.textContent).toContain('Keep me');
  });

  it('restores the previous provider when a switch fails', async () => {
    const { api } = sessionApi();
    api.switchProvider.mockRejectedValueOnce({ code: 'PROVIDER_AUTH' });
    await render({ session: api });
    await startSession();
    choose(byLabel('Speech-to-text profile'), 'stt2');
    await settle();
    expect(byLabel<HTMLSelectElement>('Speech-to-text profile').value).toBe('stt1');
    expect(document.body.textContent).toContain('The provider rejected the key.');
    api.setOutputLang.mockRejectedValueOnce({ code: 'SESSION_NOT_FOUND' });
    choose(byLabel('Translate into'), 'ja');
    await settle();
    expect(byLabel<HTMLSelectElement>('Translate into').value).toBe('en');
  });

  it('stops the session and keeps the transcript readable', async () => {
    const { api, emit } = sessionApi();
    await render({ session: api });
    await startSession();
    emit({
      type: 'caption.final', segment_tmp_id: 'u', segment_id: 's1', session_id: 'sess', source: 'remote', seq: 1,
      start_ms: 0, end_ms: 1, lang: 'en', text: 'Last words',
    });
    button('Stop').click();
    await settle();
    emit({ type: 'session.ended', ended_at: 1 });
    expect(api.stop).toHaveBeenCalledWith('sess');
    expect(document.body.textContent).toContain('Session ended');
    expect(document.body.textContent).toContain('Last words');
    expect(button('Start captions')).toBeTruthy();
  });

  it('opens the caption window and forwards only the latest lines', async () => {
    const { api, emit } = sessionApi();
    const { host, published, hiddenFromOverlay } = overlayHost();
    await render({ session: api, overlay: host });
    button('Show caption window').click();
    await settle();
    expect(host.show).toHaveBeenCalled();
    expect(button('Hide caption window').getAttribute('aria-pressed')).toBe('true');
    await startSession();
    for (let seq = 1; seq <= 6; seq++) {
      emit({
        type: 'caption.final', segment_tmp_id: `u${seq}`, segment_id: `s${seq}`, session_id: 'sess', source: 'remote', seq,
        start_ms: seq, end_ms: seq, lang: 'en', text: `line ${seq}`,
      });
    }
    await settle();
    const last = published.at(-1);
    expect(last?.active).toBe(true);
    expect(last?.lines.map((l) => l.text)).toEqual(['line 3', 'line 4', 'line 5', 'line 6']);
    hiddenFromOverlay();
    expect(button('Show caption window').getAttribute('aria-pressed')).toBe('false');
  });
});
