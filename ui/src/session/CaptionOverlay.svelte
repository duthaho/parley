<script lang="ts">
  import type { OverlaySnapshot } from '../lib/captions';
  import type { Translate } from '../lib/i18n';
  import type { OverlayView } from '../lib/overlay';
  import CaptionRow from './CaptionRow.svelte';

  interface Props {
    view: OverlayView;
    t: Translate;
    isLinux: boolean;
  }
  let { view, t, isLinux }: Props = $props();

  let snapshot = $state<OverlaySnapshot | null>(null);

  $effect(() => {
    let stop: (() => void) | undefined;
    let disposed = false;
    void view
      .subscribe((next) => (snapshot = next))
      .then((unlisten) => {
        if (disposed) unlisten();
        else stop = unlisten;
        return view.ready();
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      stop?.();
    };
  });
</script>

<main class="overlay">
  <header data-tauri-drag-region title={t('overlayDrag')}>
    <span data-tauri-drag-region>{t('overlayTitle')}</span>
    <button type="button" class="close" aria-label={t('overlayClose')} onclick={() => void view.hide()}>✕</button>
  </header>
  {#if isLinux}<p class="share-note">{t('overlayLinuxShare')}</p>{/if}
  {#if snapshot?.problem}<p class="problem" role="alert">{snapshot.problem}</p>{/if}
  <div class="lines" role="log" aria-live="polite">
    {#if !snapshot || (!snapshot.active && snapshot.lines.length === 0)}
      <p class="hint">{t('overlayIdle')}</p>
    {:else if snapshot.lines.length === 0}
      <p class="hint">{t('overlayWaiting')}</p>
    {:else}
      {#each snapshot.lines as line (line.segmentId ?? `${line.source}:${line.tmpId}`)}
        <CaptionRow {line} {t} compact />
      {/each}
    {/if}
  </div>
</main>

<style>
  .overlay { height: 100vh; display: flex; flex-direction: column; background: var(--surface); box-sizing: border-box; border: 1px solid var(--border); }
  header { display: flex; justify-content: space-between; align-items: center; padding: 2px 8px; cursor: grab; user-select: none; font-size: 0.8rem; color: var(--muted); border-bottom: 1px solid var(--border); }
  .close { padding: 0 8px; border: 0; background: transparent; color: var(--muted); }
  .share-note { margin: 0; padding: 2px 10px; font-size: 0.75rem; color: var(--warn); background: var(--warn-bg); }
  .problem { margin: 0; padding: 2px 10px; font-size: 0.85rem; color: var(--danger); }
  .lines { flex: 1; overflow: hidden; display: flex; flex-direction: column; justify-content: flex-end; padding: 4px 12px 8px; }
  .hint { margin: auto 0; }
</style>
