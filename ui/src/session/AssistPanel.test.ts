import { flushSync, mount, unmount } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { translator } from '../lib/i18n';
import type { AssistApi } from '../lib/session';
import AssistPanel from './AssistPanel.svelte';
let component: ReturnType<typeof mount> | undefined;
afterEach(() => { if (component) unmount(component); component = undefined; document.body.innerHTML = ''; });
async function settle() { await new Promise((r) => setTimeout(r, 0)); flushSync(); }
function button(text: string) { return [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === text)!; }
function api(): AssistApi { return { catchup: vi.fn(async () => ({request_id: 'r'})), reply: vi.fn(async () => ({suggestions:['<img src="https://evil.test" onerror="alert(1)">', 'I agree']})), copy: vi.fn(async () => {}) }; }
it('renders suggestions as text and copies exactly one only after a click', async () => {
  const service = api();
  component = mount(AssistPanel, {target:document.body, props:{sessionId:'s',active:true,enabled:true,event:null,t:translator('en'),isLinux:true,api:service}});
  const intent = document.querySelector('textarea')!;
  intent.value = 'Agree'; intent.dispatchEvent(new Event('input', {bubbles:true})); flushSync();
  document.querySelector('form')!.dispatchEvent(new Event('submit', {bubbles:true,cancelable:true}));
  await settle();
  expect(service.reply).toHaveBeenCalledWith('s','Agree','en','en');
  expect(document.body.textContent).toContain('<img src='); expect(document.querySelector('img')).toBeNull();
  expect(service.copy).not.toHaveBeenCalled();
  button('Copy').click(); await settle();
  expect(service.copy).toHaveBeenCalledExactlyOnceWith('<img src="https://evil.test" onerror="alert(1)">');
  expect(document.body.textContent).toContain('Copied');
  vi.mocked(service.copy).mockRejectedValueOnce(new Error('secret-marker'));
  button('Copy').click(); await settle();
  expect(document.body.textContent).toContain('Could not copy');
  expect(document.body.textContent).not.toContain('secret-marker');
});
it('disables assist with no profile while explaining how to enable it', () => {
  const service = api();
  component = mount(AssistPanel, {target:document.body, props:{sessionId:'s',active:true,enabled:false,event:null,t:translator('vi'),isLinux:false,api:service}});
  expect(document.querySelector('fieldset')!.disabled).toBe(true);
  expect(document.body.textContent).toContain('Phụ đề vẫn chạy');
  expect(service.catchup).not.toHaveBeenCalled();
});
it('handles request failures without raw error text', async () => {
  const service = api(); service.catchup = vi.fn(async () => { throw {code:'LLM_OUTPUT_INVALID',message:'secret-marker'}; });
  component = mount(AssistPanel, {target:document.body, props:{sessionId:'s',active:true,enabled:true,event:null,t:translator('en'),isLinux:false,api:service}});
  button('Catch me up').click(); await settle();
  expect(document.body.textContent).toContain('invalid response'); expect(document.body.textContent).not.toContain('secret-marker');
  expect(button('Catch me up').disabled).toBe(false);
});

it('does not display a reply for an intent edited while the request is pending', async () => {
  const service = api();
  let resolveReply!: (result: { suggestions: string[] }) => void;
  service.reply = vi.fn(() => new Promise<{ suggestions: string[] }>((resolve) => { resolveReply = resolve; }));
  component = mount(AssistPanel, {target:document.body, props:{sessionId:'s',active:true,enabled:true,event:null,t:translator('en'),isLinux:false,api:service}});
  const intent = document.querySelector('textarea')!;
  intent.value = 'Approve the release';
  intent.dispatchEvent(new Event('input', {bubbles:true}));
  flushSync();
  document.querySelector('form')!.dispatchEvent(new Event('submit', {bubbles:true,cancelable:true}));
  await settle();
  expect(service.reply).toHaveBeenCalledWith('s', 'Approve the release', 'en', 'en');

  intent.value = 'Do not approve the release';
  intent.dispatchEvent(new Event('input', {bubbles:true}));
  flushSync();
  resolveReply({suggestions:['I approve the release.', 'Please proceed with the release.']});
  await settle();

  expect(intent.value).toBe('Do not approve the release');
  expect(document.querySelectorAll('.content')).toHaveLength(0);
  expect(button('Suggest replies').disabled).toBe(false);
});
