import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { OverlaySnapshot } from '../lib/captions';
import { translator } from '../lib/i18n';
import type { Locale, ProfileView, SettingsApi } from '../lib/ipc';
import type { OverlayHost } from '../lib/overlay';
import type { ConsentStatus, SessionApi, SessionEvent, Started, StartInput } from '../lib/session';
import { tauriAssistApi } from '../lib/session';
import SessionPanel from './SessionPanel.svelte';

function profile(id: string, kind: 'stt' | 'translate' | 'llm', name: string, endpoint: string): ProfileView {
  return {
    id, adapter_id: kind === 'stt' ? 'soniox' : 'openai-compatible', kind, name, config: { endpoint },
    allow_insecure_network: false, has_secret: true, secret_error: null,
  };
}

const defaultProfiles = [
  profile('stt1', 'stt', 'Soniox work', 'wss://stt.example.com'),
  profile('stt2', 'stt', 'Soniox backup', 'wss://backup.example.com'),
  profile('tr1', 'translate', 'Mini model', 'https://llm.example.com/v1'),
  profile('llm1', 'llm', 'Notes model', 'https://notes.example.com/v1'),
];

// Mirrors core: an ack covers each named profile; a profile not yet acked needs a new ack.
function consentFor(profiles: ProfileView[], acked: Set<string>) {
  const status = (ids: string[]): ConsentStatus => ({
    version: 1,
    acked: ids.every((id) => acked.has(id)),
    providers: ids.map((id) => {
      const p = profiles.find((x) => x.id === id)!;
      return {
        kind: p.kind, profile_id: id, name: p.name, adapter_id: p.adapter_id,
        adapter_name: { en: p.adapter_id, vi: p.adapter_id }, endpoint: String(p.config.endpoint), locality: 'cloud' as const,
      };
    }),
  });
  return {
    consentStatus: vi.fn(async (ids: string[]) => status(ids)),
    consentAck: vi.fn(async (_version: number, ids: string[]) => {
      ids.forEach((id) => acked.add(id));
      return status(ids);
    }),
  };
}

function settingsApi(profiles: ProfileView[] = defaultProfiles): SettingsApi {
  return {
    adapters: vi.fn(async () => []),
    listProfiles: vi.fn(async () => profiles),
    saveProfile: vi.fn(),
    testProfile: vi.fn(),
  };
}

function sessionApi(started: Partial<Started> = {}, acked = new Set<string>()) {
  let emit: (event: SessionEvent) => void = () => undefined;
  const api = {
    ...consentFor(defaultProfiles, acked),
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

async function render(opts: {
  settings?: SettingsApi; session?: SessionApi; overlay?: OverlayHost; isLinux?: boolean;
  onopenproviders?: () => void; onopensession?: (id: string) => void; locale?: Locale;
} = {}) {
  component = mount(SessionPanel, {
    target: document.body,
    props: {
      settingsApi: opts.settings ?? settingsApi(),
      sessionApi: opts.session ?? sessionApi().api,
      overlay: opts.overlay ?? overlayHost().host,
      t: translator(opts.locale ?? 'en'),
      isLinux: opts.isLinux ?? true,
      onopenproviders: opts.onopenproviders ?? (() => undefined),
      onopensession: opts.onopensession ?? (() => undefined),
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
  button('I understand and agree').click();
  await settle();
  button('Start captions').click();
  await settle();
}

describe('SessionPanel', () => {
  for (const [locale, sttFields, translationFields, notesFields, responsibility] of [
    ['en', ['audio', 'glossary', 'aliases'], ['text', 'context', 'glossary'], ['full transcript', 'after the meeting'], 'Other participants'],
    ['vi', ['audio', 'thuật ngữ', 'cách gọi khác'], ['văn bản', 'ngữ cảnh', 'thuật ngữ'], ['toàn bộ transcript', 'sau cuộc họp'], 'những người khác'],
  ] as const) {
    it(`discloses glossary, context and notes transmission in the ${locale} consent`, async () => {
      const { api } = sessionApi();
      await render({ locale, session: api });
      choose(document.querySelector<HTMLSelectElement>('#llm-profile')!, 'llm1');
      await settle();
      const consent = document.querySelector('.consent')!;
      const rows = [...consent.querySelectorAll('.destinations li')].map((row) => row.textContent!.toLowerCase());
      const speech = rows.find((s) => s.includes('wss://stt.example.com'))!;
      const translation = rows.find((s) => s.includes('https://llm.example.com/v1'))!;
      const notes = rows.find((s) => s.includes('https://notes.example.com/v1'))!;
      expect(speech).toBeDefined();
      expect(translation).toBeDefined();
      expect(notes).toBeDefined();
      for (const field of sttFields) expect(speech).toContain(field);
      for (const field of translationFields) expect(translation).toContain(field);
      for (const field of notesFields) expect(notes).toContain(field);
      expect(consent.textContent).toContain(responsibility);
      expect(consent.querySelector('button')!.textContent).toBe(translator(locale)('consentAck'));
      expect(api.start).not.toHaveBeenCalled();
    });
  }

  it('sends the user to provider settings when a required profile kind is missing', async () => {
    const onopenproviders = vi.fn();
    await render({ settings: settingsApi([defaultProfiles[0]]), onopenproviders });
    expect(document.body.textContent).toContain('Add a speech-to-text profile and a translation profile');
    button('Open provider settings').click();
    expect(onopenproviders).toHaveBeenCalled();
  });

  it('refuses to start without consent and names every service that will receive data', async () => {
    const { api } = sessionApi();
    await render({ session: api });
    const consent = document.querySelector('.consent')!.textContent!;
    expect(consent).toContain('Speech-to-text — receives meeting audio');
    expect(consent).toContain('Soniox work');
    expect(consent).toContain('wss://stt.example.com');
    expect(consent).toContain('https://llm.example.com/v1');
    expect(consent).toContain('responsible for telling them');
    button('Start captions').click();
    await settle();
    expect(api.start).not.toHaveBeenCalled();
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('Confirm where meeting audio and text are sent');
  });

  it('asks once: a confirmed set needs no new ack, a new destination does', async () => {
    const { api } = sessionApi();
    await render({ session: api });
    button('I understand and agree').click();
    await settle();
    expect(api.consentAck).toHaveBeenCalledWith(1, ['stt1', 'tr1']);
    expect(document.body.textContent).toContain('You have confirmed these destinations.');
    choose(byLabel('Speech-to-text profile'), 'stt2');
    await settle();
    expect(document.body.textContent).toContain('wss://backup.example.com');
    expect(button('I understand and agree')).toBeTruthy();
    choose(byLabel('Speech-to-text profile'), 'stt1');
    await settle();
    expect(document.body.textContent).toContain('You have confirmed these destinations.');
  });

  it('names the notes model in consent and sends it with the session, then reports notes', async () => {
    const { api, emit } = sessionApi({}, new Set(['stt1', 'tr1']));
    const onopensession = vi.fn();
    await render({ session: api, onopensession });
    expect(document.body.textContent).toContain('You have confirmed these destinations.');
    choose(byLabel('Assistant and notes model'), 'llm1');
    await settle();
    expect(document.querySelector('.consent')!.textContent).toContain('Assistant and notes — receives recent transcript and typed intent on request, and the full transcript after the meeting');
    expect(document.querySelector('.consent')!.textContent).toContain('https://notes.example.com/v1');
    await startSession();
    expect(api.start.mock.calls[0][0].llm_profile_id).toBe('llm1');
    button('Stop').click();
    await settle();
    expect(document.body.textContent).toContain('Writing bilingual notes');
    emit({ type: 'notes.ready', session_id: 'sess' });
    button('Open notes').click();
    expect(onopensession).toHaveBeenCalledWith('sess');
  });

  it('reports a notes failure and points to History', async () => {
    const { api, emit } = sessionApi({}, new Set(['stt1', 'tr1', 'llm1']));
    await render({ session: api });
    choose(byLabel('Assistant and notes model'), 'llm1');
    await settle();
    button('Start captions').click();
    await settle();
    button('Stop').click();
    await settle();
    emit({ type: 'notes.error', session_id: 'sess', error_code: 'LLM_OUTPUT_INVALID' });
    expect(document.querySelector('.notes-status [role="alert"]')?.textContent).toContain('The assistant returned an invalid response. Try again.');
    expect(button('Open in History')).toBeTruthy();
  });

  it.each(['notes.ready', 'notes.error'] as const)('ignores a late %s from the previous session', async (type) => {
    const { api } = sessionApi({}, new Set(['stt1', 'tr1', 'llm1']));
    const callbacks: ((event: SessionEvent) => void)[] = [];
    api.start.mockImplementation(async (_input, onEvent) => {
      callbacks.push(onEvent);
      return { session_id: `session-${callbacks.length}`, history: 'persistent', history_reason: null };
    });
    await render({ session: api });
    choose(byLabel('Assistant and notes model'), 'llm1');
    await settle();

    for (let i = 0; i < 2; i++) {
      button('Start captions').click();
      await settle();
      button('Stop').click();
      await settle();
    }
    expect(api.stop).toHaveBeenNthCalledWith(1, 'session-1');
    expect(api.stop).toHaveBeenNthCalledWith(2, 'session-2');
    expect(document.querySelector('.notes-status')?.textContent).toContain('Writing bilingual notes');

    callbacks[0](type === 'notes.ready'
      ? { type, session_id: 'session-1' }
      : { type, session_id: 'session-1', error_code: 'LLM_OUTPUT_INVALID' });
    flushSync();
    expect(document.querySelector('.notes-status')?.textContent).toContain('Writing bilingual notes');

    callbacks[1]({ type: 'notes.ready', session_id: 'session-2' });
    flushSync();
    expect(document.querySelector('.notes-status')?.textContent).toContain('Notes are ready.');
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
        llm_profile_id: null,
        capture: [
          { type: 'pulse', source: 'remote', device: null },
          { type: 'pulse', source: 'mic', device: null },
        ],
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

  it('asks consent for an unconfirmed destination during a live switch, then switches', async () => {
    const { api } = sessionApi();
    api.switchProvider.mockRejectedValueOnce({ code: 'CONSENT_REQUIRED' });
    await render({ session: api });
    await startSession();
    choose(byLabel('Speech-to-text profile'), 'stt2');
    await settle();
    expect(byLabel<HTMLSelectElement>('Speech-to-text profile').value).toBe('stt1');
    const consent = document.querySelector('[aria-labelledby="switch-consent-title"]')!;
    expect(consent.textContent).toContain('a destination you have not confirmed yet');
    expect(consent.textContent).toContain('wss://backup.example.com');
    expect(api.consentStatus).toHaveBeenLastCalledWith(['stt2']);
    button('I understand and agree').click();
    await settle();
    expect(api.consentAck).toHaveBeenLastCalledWith(1, ['stt2']);
    expect(api.switchProvider).toHaveBeenCalledTimes(2);
    expect(byLabel<HTMLSelectElement>('Speech-to-text profile').value).toBe('stt2');
    expect(document.querySelector('[aria-labelledby="switch-consent-title"]')).toBeNull();
  });

  it('cancelling the switch consent keeps the current provider', async () => {
    const { api } = sessionApi();
    api.switchProvider.mockRejectedValueOnce({ code: 'CONSENT_REQUIRED' });
    await render({ session: api });
    await startSession();
    choose(byLabel('Speech-to-text profile'), 'stt2');
    await settle();
    button('Cancel').click();
    await settle();
    expect(api.switchProvider).toHaveBeenCalledTimes(1);
    expect(byLabel<HTMLSelectElement>('Speech-to-text profile').value).toBe('stt1');
    expect(document.querySelector('[aria-labelledby="switch-consent-title"]')).toBeNull();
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

it('shows only the matching catch-up event, preserves captions, and reports assistant errors', async () => {
  const profiles=[...defaultProfiles, profile('assistant1','llm','Assistant','https://assistant.example/v1')];
  const {api,emit}=sessionApi();
  Object.assign(api,consentFor(profiles,new Set(['stt1','tr1'])));
  const catchup = vi.spyOn(tauriAssistApi, 'catchup').mockResolvedValue({ request_id: 'request-1' });
  await render({ session: api, settings: settingsApi(profiles) });
  choose(byLabel('Assistant and notes model'),'assistant1');
  await settle();
  expect(button('I understand and agree')).toBeTruthy();
  expect(document.body.textContent).toContain('https://assistant.example/v1');
  await startSession();
  expect(api.start.mock.calls[0][0].llm_profile_id).toBe('assistant1');
  button('Catch me up').click(); await settle();
  emit({ type:'assist.done',request_id:'stale',output:{summary:'Wrong request',points:['bad']} });
  expect(document.body.textContent).not.toContain('Wrong request');
  emit({ type:'assist.done',request_id:'request-1',output:{summary:'<script>plain text</script>',points:['Ship']} });
  expect(document.body.textContent).toContain('<script>plain text</script>');
  expect(document.querySelector('script')).toBeNull();
  expect(button('Stop')).toBeTruthy();
  catchup.mockResolvedValue({request_id:'request-2'});
  button('Catch me up').click(); await settle();
  emit({type:'assist.error',request_id:'request-2',error_code:'LLM_OUTPUT_INVALID'});
  expect(document.body.textContent).toContain('invalid response');
  expect(button('Catch me up').disabled).toBe(false);
  catchup.mockRestore();
});

it('keeps captions running when the selected assistant cannot be prepared', async () => {
  const {api}=sessionApi({assist_error:'PROVIDER_AUTH'});
  await render({session:api});
  choose(byLabel('Assistant and notes model'),'llm1'); await settle();
  await startSession();
  expect(button('Stop')).toBeTruthy();
  expect(document.querySelector('.assist fieldset')?.hasAttribute('disabled')).toBe(true);
  button('Stop').click(); await settle();
  expect(api.stop).toHaveBeenCalledWith('sess');
  expect(document.querySelector('.notes-status')?.textContent ?? '').not.toContain('Writing bilingual notes');
});

it('passes the primary meeting language to the live reply assistant', async () => {
  const {api}=sessionApi(); await render({session:api});
  choose(byLabel('Meeting language'),'vi');
  choose(byLabel('Assistant and notes model'),'llm1'); await settle(); await startSession();
  expect(api.start.mock.calls[0][0].meeting_langs[0]).toBe('vi');
  expect(document.querySelector<HTMLInputElement>('#assist-lang')!.value).toBe('vi');
});
