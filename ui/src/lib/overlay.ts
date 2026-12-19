import { emitTo, listen } from '@tauri-apps/api/event';
import { Window } from '@tauri-apps/api/window';
import { OVERLAY_EVENT, OVERLAY_HIDDEN, OVERLAY_READY, type OverlaySnapshot } from './captions';

export const CAPTIONS_LABEL = 'captions';

export interface OverlayHost {
  show(): Promise<void>;
  hide(): Promise<void>;
  publish(snapshot: OverlaySnapshot): Promise<void>;
  onReady(callback: () => void): Promise<() => void>;
  onHidden(callback: () => void): Promise<() => void>;
}

export interface OverlayView {
  subscribe(callback: (snapshot: OverlaySnapshot) => void): Promise<() => void>;
  ready(): Promise<void>;
  hide(): Promise<void>;
}

// `skip` attaches to the window created by the Rust shell instead of creating a new one.
function captionsWindow(): Window {
  // @ts-expect-error `skip` is handled by the constructor but absent from the public options type
  return new Window(CAPTIONS_LABEL, { skip: true });
}

export const tauriOverlayHost: OverlayHost = {
  show: () => captionsWindow().show(),
  hide: () => captionsWindow().hide(),
  publish: (snapshot) => emitTo(CAPTIONS_LABEL, OVERLAY_EVENT, snapshot),
  onReady: (callback) => listen(OVERLAY_READY, callback),
  onHidden: (callback) => listen(OVERLAY_HIDDEN, callback),
};

export function tauriOverlayView(current: Window): OverlayView {
  return {
    subscribe: (callback) => listen<OverlaySnapshot>(OVERLAY_EVENT, (event) => callback(event.payload)),
    ready: () => emitTo('main', OVERLAY_READY),
    hide: async () => {
      await current.hide();
      await emitTo('main', OVERLAY_HIDDEN);
    },
  };
}
