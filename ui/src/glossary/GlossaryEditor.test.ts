import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { GlossaryApi, GlossaryTerm } from '../lib/glossary';
import { translator } from '../lib/i18n';
import GlossaryEditor from './GlossaryEditor.svelte';

let component: ReturnType<typeof mount> | null = null;
afterEach(() => { if (component) unmount(component); component = null; document.body.innerHTML = ''; });
async function settle() {
  for (let i = 0; i < 6; i++) { await Promise.resolve(); flushSync(); }
}
function button(text: string) {
  const result = [...document.querySelectorAll('button')].find((b) => b.textContent === text);
  if (!result) throw new Error(text);
  return result;
}
function input(id: string, value: string) {
  const field = document.getElementById(id) as HTMLInputElement;
  field.value = value;
  field.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}
function api(rows: GlossaryTerm[] = []): GlossaryApi {
  return {
    list: vi.fn(async () => rows),
    upsert: vi.fn(async (row: GlossaryTerm) => ({ ...row, id: row.id || 'new-id' })),
    delete: vi.fn(async () => undefined),
  };
}
describe('glossary editor', () => {
  for (const locale of ['en', 'vi'] as const) {
    it(`creates and deletes terms in ${locale} without losing translations`, async () => {
      const backend = api();
      const t = translator(locale);
      component = mount(GlossaryEditor, { target: document.body, props: { api: backend, t } });
      await settle();
      button(t('glossaryAdd')).click(); flushSync();
      input('glossary-term', 'Parley');
      input('glossary-aliases', 'par lay\nparley app');
      input('glossary-en', 'Parley');
      input('glossary-vi', 'Parley Việt');
      document.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
      await settle();
      expect(backend.upsert).toHaveBeenCalledWith(expect.objectContaining({
        term: 'Parley', term_lang: 'en', aliases: ['par lay', 'parley app'],
        translations: { en: 'Parley', vi: 'Parley Việt' },
      }));
      expect(document.querySelector('li')!.textContent).toContain('Parley Việt');
      button(t('edit')).click(); flushSync();
      input('glossary-vi', 'Parley mới');
      document.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
      await settle();
      expect(backend.upsert).toHaveBeenLastCalledWith(expect.objectContaining({
        id: 'new-id', translations: { en: 'Parley', vi: 'Parley mới' },
      }));
      button(t('glossaryRemove')).click();
      await settle();
      expect(backend.delete).toHaveBeenCalledWith('new-id');
      expect(document.querySelectorAll('li')).toHaveLength(0);
    });
  }
  it('renders provider data as plain text and keeps the draft after save fails', async () => {
    const backend = api([{ id: 'one', term: '<img src=x onerror=bad()>', term_lang: 'en',
      aliases: ['<script>bad()</script>'], translations: {}, note: null }]);
    backend.upsert = vi.fn(async () => { throw { code: 'GLOSSARY_DUPLICATE' }; });
    const t = translator('en');
    component = mount(GlossaryEditor, { target: document.body, props: { api: backend, t } });
    await settle();
    expect(document.querySelector('li')!.textContent).toContain('<img');
    expect(document.querySelector('img')).toBeNull();
    expect(document.querySelector('script')).toBeNull();
    button(t('edit')).click(); flushSync();
    document.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await settle();
    expect(document.querySelector('[role=alert]')!.textContent).toContain('already exists');
    expect((document.getElementById('glossary-term') as HTMLInputElement).value).toContain('<img');
  });
});
