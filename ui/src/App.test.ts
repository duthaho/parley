import { flushSync, mount, unmount } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import App from './App.svelte';
import type { SettingsApi } from './lib/ipc';

const api: SettingsApi = {
  adapters: vi.fn(async () => []),
  listProfiles: vi.fn(async () => []),
  saveProfile: vi.fn(),
  testProfile: vi.fn(),
};

let component: ReturnType<typeof mount> | null = null;
afterEach(() => {
  if (component) unmount(component);
  component = null;
  document.body.innerHTML = '';
  localStorage.clear();
});

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
}

it('switches the whole UI language and remembers the choice', async () => {
  localStorage.setItem('parley.locale', 'en');
  component = mount(App, { target: document.body, props: { api } });
  await settle();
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
