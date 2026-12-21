import { getCurrentWindow } from '@tauri-apps/api/window';
import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import { initialLocale, translator } from './lib/i18n';
import { CAPTIONS_LABEL, tauriOverlayView } from './lib/overlay';
import CaptionOverlay from './session/CaptionOverlay.svelte';

const isLinux = /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);
const current = getCurrentWindow();
const target = document.getElementById('app');
if (target) {
  if (current.label === CAPTIONS_LABEL) {
    const t = translator(initialLocale());
    document.documentElement.lang = t.locale;
    mount(CaptionOverlay, { target, props: { view: tauriOverlayView(current), t, isLinux } });
  } else {
    mount(App, { target, props: { isLinux } });
  }
}
