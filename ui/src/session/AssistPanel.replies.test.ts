import { flushSync, mount, unmount } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { translator } from '../lib/i18n';
import type { AssistApi } from '../lib/session';
import AssistPanel from './AssistPanel.svelte';

let component: ReturnType<typeof mount> | undefined;
afterEach(() => { if (component) unmount(component); component = undefined; document.body.innerHTML = ''; });
async function settle() { await new Promise((resolve) => setTimeout(resolve, 0)); flushSync(); }
function deferred() {
  let resolve!: (value: { suggestions: string[] }) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<{ suggestions: string[] }>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function render(reply: AssistApi['reply'], meetingLang = 'en') {
  const api: AssistApi = { catchup: vi.fn(), reply, copy: vi.fn() };
  component = mount(AssistPanel, { target: document.body, props: { sessionId: 's', active: true, enabled: true, event: null, t: translator('en'), isLinux: false, api, meetingLang } });
  return api;
}
function edit(selector: string, value: string) {
  const field = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector)!;
  field.value = value; field.dispatchEvent(new Event('input', { bubbles: true })); flushSync();
}
async function submit() { document.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); await settle(); }
function submitButton() { return document.querySelector<HTMLButtonElement>('button[type="submit"]')!; }

it.each(['resolve', 'reject'] as const)('ignores an old %s after language changes without releasing a newer request', async (completion) => {
  const old = deferred(); const current = deferred();
  const reply = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
  render(reply); edit('textarea', 'Agree'); await submit();
  edit('#assist-lang', 'vi'); expect(submitButton().disabled).toBe(false); await submit();
  expect(reply).toHaveBeenLastCalledWith('s', 'Agree', 'en', 'vi');
  if (completion === 'resolve') old.resolve({ suggestions: ['Old English', 'Old response'] });
  else old.reject({ code: 'LLM_OUTPUT_INVALID' });
  await settle();
  expect(document.querySelectorAll('.content')).toHaveLength(0);
  expect(document.querySelector('[role="alert"]')!.textContent).toBe('');
  expect(submitButton().disabled).toBe(true);
  current.resolve({ suggestions: ['Tôi đồng ý', 'Nhất trí'] }); await settle();
  expect(document.body.textContent).toContain('Tôi đồng ý'); expect(submitButton().disabled).toBe(false);
  edit('textarea', 'Disagree');
  expect(document.querySelectorAll('.content')).toHaveLength(0);
  expect([...document.querySelectorAll('button')].filter((b) => b.textContent === 'Copy')).toHaveLength(0);
});

it('does not revive an earlier request after editing intent away and back', async () => {
  const old = deferred(); render(vi.fn(() => old.promise));
  edit('textarea', 'Agree'); await submit();
  edit('textarea', 'Disagree'); edit('textarea', 'Agree');
  old.resolve({ suggestions: ['Old agreement', 'Old response'] }); await settle();
  expect(document.querySelectorAll('.content')).toHaveLength(0); expect(submitButton().disabled).toBe(false);
});

it('initializes the reply language from the meeting while intent_lang follows the UI locale', async () => {
  const reply = vi.fn(async () => ({ suggestions: ['Đồng ý', 'Nhất trí'] })); render(reply, 'vi');
  expect(document.querySelector<HTMLInputElement>('#assist-lang')!.value).toBe('vi');
  edit('textarea', 'Agree'); await submit();
  expect(reply).toHaveBeenCalledWith('s', 'Agree', 'en', 'vi');
});
