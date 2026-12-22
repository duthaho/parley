import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { HistoryApi, HistoryList, Notes, NotesView, SessionDetail, SessionSummary } from '../lib/history';
import { translator } from '../lib/i18n';
import type { ProfileView, SettingsApi } from '../lib/ipc';
import type { ConsentStatus } from '../lib/session';
import HistoryPanel from './HistoryPanel.svelte';

function summary(id: string, extra: Partial<SessionSummary> = {}): SessionSummary {
  return {
    session_id: id, title: null, started_at: Date.UTC(2026, 11, 22, 9, 0), ended_at: Date.UTC(2026, 11, 22, 9, 45),
    status: 'ended', meeting_langs: ['en', 'vi'], output_lang: 'vi', segment_count: 2, has_notes: true, ephemeral: false, ...extra,
  };
}

const notes: Notes = {
  languages: ['en', 'vi'],
  summary: { en: 'We agreed the beta date.', vi: 'Chúng ta chốt ngày beta.' },
  decisions: [{ en: '<img src=x onerror=alert(1)> Ship Monday', vi: 'Phát hành thứ Hai', segment_ids: ['s1'] }],
  action_items: [
    { text: { en: 'Send checklist', vi: 'Gửi checklist' }, owner: 'Lan', due: 'Friday', segment_ids: ['s1'] },
    { text: { en: 'Book room', vi: 'Đặt phòng' }, owner: null, due: null, segment_ids: [] },
  ],
};

const detail: SessionDetail = {
  session: summary('a'),
  transcript: [
    {
      segment_id: 's1', source: 'remote', seq: 1, start_ms: 65_000, end_ms: 66_000, lang: 'en', text: '<b>Ship it</b> **now**',
      translations: [{ lang: 'vi', text: 'Phát hành <i>ngay</i>', status: 'ok' }],
    },
    { segment_id: 's2', source: 'mic', seq: 2, start_ms: 70_000, end_ms: 71_000, lang: 'vi', text: 'Đồng ý', translations: [{ lang: 'vi', text: 'Đồng ý', status: 'same_language' }] },
  ],
};

const llm: ProfileView = {
  id: 'llm1', adapter_id: 'openai-compatible', kind: 'llm', name: 'Notes model', config: { endpoint: 'https://notes.example.com' },
  allow_insecure_network: false, has_secret: true, secret_error: null,
};

function historyApi(overrides: Partial<HistoryApi> = {}, list: HistoryList = { mode: 'persistent', reason: null, sessions: [summary('a'), summary('b', { title: 'Weekly sync', has_notes: false, status: 'interrupted' })] }) {
  return {
    list: vi.fn(async () => structuredClone(list)),
    get: vi.fn(async () => structuredClone(detail)),
    remove: vi.fn(async () => undefined),
    notes: vi.fn(async (): Promise<NotesView> => ({ status: 'ready', notes: structuredClone(notes), error_code: null })),
    regenerate: vi.fn(async (): Promise<NotesView> => ({ status: 'generating', notes: null, error_code: null })),
    exportMarkdown: vi.fn(async () => ({ saved: true })),
    ...overrides,
  } satisfies HistoryApi;
}

function settingsApi(profiles: ProfileView[] = [llm]): SettingsApi {
  return { adapters: vi.fn(async () => []), listProfiles: vi.fn(async () => profiles), saveProfile: vi.fn(), testProfile: vi.fn() };
}

function consentApi(acked = false) {
  let ok = acked;
  const status = (): ConsentStatus => ({
    version: 1, acked: ok,
    providers: [{ kind: 'llm', profile_id: 'llm1', name: 'Notes model', adapter_id: 'openai-compatible', adapter_name: { en: 'OpenAI-compatible', vi: 'Tương thích OpenAI' }, endpoint: 'https://notes.example.com', locality: 'cloud' }],
  });
  return {
    consentStatus: vi.fn(async () => status()),
    consentAck: vi.fn(async () => {
      ok = true;
      return status();
    }),
  };
}

let component: ReturnType<typeof mount> | null = null;
afterEach(() => {
  if (component) unmount(component);
  component = null;
  document.body.innerHTML = '';
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
}

async function render(opts: { api?: HistoryApi; settings?: SettingsApi; consent?: ReturnType<typeof consentApi>; sessionId?: string | null; locale?: 'en' | 'vi'; onopenproviders?: () => void } = {}) {
  component = mount(HistoryPanel, {
    target: document.body,
    props: {
      historyApi: opts.api ?? historyApi(),
      settingsApi: opts.settings ?? settingsApi(),
      consentApi: opts.consent ?? consentApi(true),
      t: translator(opts.locale ?? 'en'),
      sessionId: opts.sessionId ?? null,
      onopenproviders: opts.onopenproviders ?? (() => undefined),
    },
  });
  await settle();
}

function button(text: string): HTMLButtonElement {
  const b = [...document.querySelectorAll('button')].find((x) => x.textContent?.trim().includes(text));
  if (!b) throw new Error(`no button ${text}`);
  return b;
}
async function click(text: string) {
  button(text).click();
  await settle();
}
const text = () => document.body.textContent ?? '';

describe('HistoryPanel', () => {
  it('lists sessions newest first with status, notes and length', async () => {
    await render();
    const items = [...document.querySelectorAll('.session-item')].map((b) => b.textContent ?? '');
    expect(items).toHaveLength(2);
    expect(items[0]).toContain('Meeting on');
    expect(items[0]).toContain('45 min');
    expect(items[0]).toContain('Has notes');
    expect(items[1]).toContain('Weekly sync');
    expect(items[1]).toContain('Interrupted');
  });

  it('shows empty, unsaved-history and error states', async () => {
    await render({ api: historyApi({}, { mode: 'ephemeral', reason: 'KEYCHAIN_LOCKED', sessions: [] }) });
    expect(text()).toContain('History is not saved on this computer');
    expect(text()).toContain('locked');
    expect(text()).toContain('No sessions yet.');
    unmount(component!);
    component = null;

    const api = historyApi({ list: vi.fn().mockRejectedValueOnce({ code: 'STORE_ERROR' }).mockResolvedValue({ mode: 'persistent', reason: null, sessions: [] }) });
    await render({ api });
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('The history store failed.');
    await click('Try again');
    expect(text()).toContain('No sessions yet.');
  });

  it('opens a session with bilingual notes and a plain-text transcript', async () => {
    await render();
    await click('Meeting on');
    const notesEl = document.querySelector('.notes')!;
    expect(notesEl.textContent).toContain('We agreed the beta date.');
    expect(notesEl.textContent).toContain('Chúng ta chốt ngày beta.');
    expect(notesEl.textContent).toContain('<img src=x onerror=alert(1)> Ship Monday');
    expect(notesEl.textContent).toContain('Owner: Lan · Due: Friday');
    expect(notesEl.textContent).toContain('No owner named');
    expect(document.querySelector('.notes [lang="vi"]')).not.toBeNull();
    const transcript = document.querySelector('.transcript')!;
    expect(transcript.querySelector('img, b, i, strong')).toBeNull();
    expect(transcript.textContent).toContain('<b>Ship it</b> **now**');
    expect(transcript.textContent).toContain('Phát hành <i>ngay</i>');
    expect(transcript.querySelector('time')?.textContent).toBe('01:05');
    expect(document.activeElement?.tagName).toBe('H1');
  });

  it('exports Markdown through core with the UI language and reports the outcome', async () => {
    const api = historyApi();
    await render({ api, sessionId: 'a', locale: 'vi' });
    await click('Xuất Markdown');
    expect(api.exportMarkdown).toHaveBeenCalledWith('a', 'vi');
    expect(text()).toContain('Đã lưu biên bản.');
    expect(text()).toContain('xóa phiên không xóa các file này');
    vi.mocked(api.exportMarkdown).mockResolvedValueOnce({ saved: false });
    await click('Xuất Markdown');
    expect(text()).toContain('Đã hủy xuất file.');
    vi.mocked(api.exportMarkdown).mockRejectedValueOnce({ code: 'EXPORT_WRITE_FAILED' });
    await click('Xuất Markdown');
    expect(document.querySelector('.notes [role="alert"]')?.textContent).toContain('Không ghi được file');
  });

  it('deletes only after confirmation and returns to the list', async () => {
    const api = historyApi();
    await render({ api, sessionId: 'a' });
    await click('Delete session');
    const dialog = document.querySelector('[role="alertdialog"]')!;
    expect(dialog.textContent).toContain('This cannot be undone. Exported Markdown files are not affected.');
    expect(document.activeElement).toBe(dialog);
    await click('Cancel');
    expect(document.querySelector('[role="alertdialog"]')).toBeNull();
    expect(api.remove).not.toHaveBeenCalled();

    await click('Delete session');
    vi.mocked(api.remove).mockRejectedValueOnce({ code: 'NOTES_GENERATING' });
    await click('Delete permanently');
    expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain('Notes are still being written.');
    await click('Delete permanently');
    expect(api.remove).toHaveBeenLastCalledWith('a');
    expect(text()).toContain('Session deleted.');
    expect(document.querySelectorAll('.session-item')).toHaveLength(2);
  });

  it('cannot delete a running session', async () => {
    const api = historyApi({ get: vi.fn(async () => ({ ...structuredClone(detail), session: summary('a', { status: 'active', ended_at: null }) })) });
    await render({ api, sessionId: 'a' });
    expect(button('Delete session').disabled).toBe(true);
    expect(text()).not.toContain('Write again');
  });

  it('asks consent for the notes model before sending the transcript, then writes notes', async () => {
    const api = historyApi({ notes: vi.fn(async (): Promise<NotesView> => ({ status: 'failed', notes: null, error_code: 'LLM_OUTPUT_INVALID' })) });
    const consent = consentApi(false);
    await render({ api, consent, sessionId: 'a' });
    expect(document.querySelector('.notes [role="alert"]')?.textContent).toContain('unexpected format');
    await click('Write notes');
    expect(api.regenerate).not.toHaveBeenCalled();
    expect(text()).toContain('Writing notes sends the full transcript to Notes model — OpenAI-compatible (https://notes.example.com).');
    await click('I understand and agree');
    expect(consent.consentAck).toHaveBeenCalledWith(1, ['llm1']);
    expect(api.regenerate).toHaveBeenCalledWith('a', 'llm1');
    expect(text()).toContain('Writing bilingual notes');
  });

  it('polls while notes are being written', async () => {
    const api = historyApi({
      notes: vi.fn()
        .mockResolvedValueOnce({ status: 'generating', notes: null, error_code: null })
        .mockResolvedValue({ status: 'ready', notes: structuredClone(notes), error_code: null }),
    });
    await render({ api, sessionId: 'a' });
    expect(text()).toContain('Writing bilingual notes');
    await new Promise((r) => setTimeout(r, 2100));
    await settle();
    expect(text()).toContain('We agreed the beta date.');
  });

  it('points to Providers when no notes model exists', async () => {
    const onopenproviders = vi.fn();
    await render({ settings: settingsApi([]), sessionId: 'a', onopenproviders, api: historyApi({ notes: vi.fn(async (): Promise<NotesView> => ({ status: 'none', notes: null, error_code: null })) }) });
    expect(text()).toContain('This session has no notes yet.');
    expect(text()).toContain('Add an assistant profile under Providers');
    await click('Open provider settings');
    expect(onopenproviders).toHaveBeenCalled();
  });
});
