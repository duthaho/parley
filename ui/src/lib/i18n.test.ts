import { describe, expect, it } from 'vitest';
import { catalogs, detectLocale, initialLocale, saveLocale } from './i18n';

const placeholders = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

describe('catalogs', () => {
  for (const part of ['messages', 'errors'] as const) {
    it(`gives every ${part} entry a Vietnamese translation with the same placeholders`, () => {
      const en = catalogs.en[part] as Record<string, string>;
      const vi = catalogs.vi[part] as Record<string, string>;
      expect(Object.keys(vi).sort()).toEqual(Object.keys(en).sort());
      for (const key of Object.keys(en)) {
        expect(vi[key].trim(), key).not.toBe('');
        expect(vi[key], key).not.toBe(en[key]);
        expect(placeholders(vi[key]), key).toEqual(placeholders(en[key]));
      }
    });
  }
});

describe('locale', () => {
  it('follows the system language when nothing is saved', () => {
    expect(detectLocale(['vi-VN', 'en'])).toBe('vi');
    expect(detectLocale(['fr-FR', 'vi'])).toBe('en');
    expect(detectLocale([])).toBe('en');
  });

  it('prefers the saved choice and ignores unknown values', () => {
    const store = new Map<string, string>();
    const storage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) };
    saveLocale('vi', storage);
    expect(initialLocale(storage)).toBe('vi');
    store.set('parley.locale', 'de');
    expect(initialLocale(storage)).toBe(detectLocale());
  });
});
