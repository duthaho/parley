import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { OverlaySnapshot } from '../lib/captions';
import { translator } from '../lib/i18n';
import type { OverlayView } from '../lib/overlay';
import CaptionOverlay from './CaptionOverlay.svelte';

let component: ReturnType<typeof mount> | null = null;
afterEach(() => {
  if (component) unmount(component);
  component = null;
  document.body.innerHTML = '';
});

async function render(isLinux = true) {
  let push: (snapshot: OverlaySnapshot) => void = () => undefined;
  const view = {
    subscribe: vi.fn(async (callback: (snapshot: OverlaySnapshot) => void) => {
      push = callback;
      return () => undefined;
    }),
    ready: vi.fn(async () => undefined),
    hide: vi.fn(async () => undefined),
  } satisfies OverlayView;
  component = mount(CaptionOverlay, { target: document.body, props: { view, t: translator('vi'), isLinux } });
  for (let i = 0; i < 3; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  return { view, push: (snapshot: OverlaySnapshot) => { push(snapshot); flushSync(); } };
}

describe('CaptionOverlay', () => {
  it('asks the main window for the current captions once it listens', async () => {
    const { view } = await render();
    expect(view.subscribe).toHaveBeenCalled();
    expect(view.ready).toHaveBeenCalled();
    expect(document.body.textContent).toContain('Chưa có phiên nào');
  });

  it('shows the Linux screen-share warning only on Linux', async () => {
    await render(true);
    expect(document.body.textContent).toContain('có thể hiện ra khi bạn chia sẻ màn hình');
    unmount(component!);
    component = null;
    await render(false);
    expect(document.body.textContent).not.toContain('chia sẻ màn hình');
  });

  it('renders forwarded lines as plain text with the translation and a problem banner', async () => {
    const { push } = await render();
    push({
      active: true,
      outputLang: 'vi',
      problem: 'Nhận dạng giọng nói: Lỗi',
      lines: [{
        tmpId: 't', segmentId: 's1', source: 'remote', seq: 1, startMs: 3000, lang: 'en', text: '<i>hello</i>',
        translation: { lang: 'vi', text: 'xin chào', sameLanguage: false }, translationError: null,
      }],
    });
    expect(document.querySelector('i')).toBeNull();
    expect(document.body.textContent).toContain('<i>hello</i>');
    expect(document.body.textContent).toContain('xin chào');
    expect(document.body.textContent).toContain('Audio cuộc họp');
    expect(document.querySelector('[role="alert"]')?.textContent).toBe('Nhận dạng giọng nói: Lỗi');
  });

  it('hides itself from the close button', async () => {
    const { view } = await render();
    (document.querySelector('button[aria-label="Ẩn cửa sổ phụ đề"]') as HTMLButtonElement).click();
    expect(view.hide).toHaveBeenCalled();
  });
});
