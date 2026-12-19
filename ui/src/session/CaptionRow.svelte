<script lang="ts">
  import { formatOffset, type CaptionLine } from '../lib/captions';
  import type { Translate } from '../lib/i18n';

  interface Props {
    line: CaptionLine;
    t: Translate;
    compact?: boolean;
  }
  let { line, t, compact = false }: Props = $props();

  const pending = $derived(line.seq === null);
  const showTranslation = $derived(line.translation !== null && !line.translation.sameLanguage);
</script>

<article class="row" class:compact class:pending data-source={line.source}>
  <p class="meta">
    <span class="source">{t(`source_${line.source}`)}</span>
    {#if line.startMs !== null}<time>{formatOffset(line.startMs)}</time>{/if}
    {#if pending}<span class="live">{t('speaking')}</span>{/if}
  </p>
  <p class="original" lang={line.lang ?? undefined}>{line.text}</p>
  {#if showTranslation && line.translation}
    <p class="translation" lang={line.translation.lang}>{line.translation.text}</p>
  {:else if line.translationError}
    <p class="translation error-text">{t('translationFailed', { error: t.error(line.translationError) })}</p>
  {:else if !pending && !line.translation && !compact}
    <p class="translation muted">{t('translating')}</p>
  {/if}
</article>

<style>
  .row { padding: 8px 0; border-bottom: 1px solid var(--border); }
  .row.compact { border-bottom: 0; padding: 4px 0; }
  .meta { margin: 0; font-size: 0.8rem; color: var(--muted); display: flex; gap: 8px; }
  .source { font-weight: 600; }
  [data-source='mic'] .source { color: var(--accent); }
  .original, .translation { margin: 2px 0 0; white-space: pre-wrap; overflow-wrap: anywhere; }
  .pending .original { color: var(--muted); font-style: italic; }
  .translation { font-weight: 600; }
  .compact .original { font-size: 0.95rem; }
  .compact .translation { font-size: 1.15rem; }
  .muted { color: var(--muted); font-weight: 400; }
</style>
