<script lang="ts">
  import { untrack } from 'svelte';
  import type { Translate } from '../lib/i18n';
  import { errorCode } from '../lib/ipc';
  import { tauriAssistApi, type AssistApi, type AssistEvent } from '../lib/session';
  interface Props { sessionId: string; active: boolean; enabled: boolean; event: AssistEvent | null; t: Translate; isLinux: boolean; api?: AssistApi; provider?: string; meetingLang?: string }
  let { sessionId, active, enabled, event, t, isLinux, api = tauriAssistApi, provider = '', meetingLang }: Props = $props();
  let minutes = $state(3);
  let intent = $state('');
  let lang = $state(untrack(() => meetingLang ?? t.locale));
  let summaryLang = $state(untrack(() => t.locale));
  let catchupPending = $state(false);
  let replyPending = $state(false);
  let requestId = $state('');
  let summary = $state<{summary: string; points: string[]} | null>(null);
  let suggestions = $state<string[]>([]);
  let error = $state('');
  let copied = $state(-1);
  let generation = 0;
  let replyGeneration = 0;
  function invalidateReply() {
    replyGeneration++;
    replyPending = false; suggestions = []; copied = -1; error = '';
  }
  $effect(() => {
    void t.locale;
    invalidateReply();
  });
  $effect(() => {
    if (event && event.request_id === requestId) {
      catchupPending = false;
      if (event.type === 'assist.done') summary = event.output;
      else error = t.error(event.error_code);
    }
  });
  $effect(() => {
    if (!active) { generation++; catchupPending = false; requestId = ''; invalidateReply(); }
  });
  async function catchup() {
    error = ''; summary = null; catchupPending = true; requestId = '';
    const current = generation;
    try {
      const result = await api.catchup(sessionId, minutes, summaryLang);
      if (current === generation) requestId = result.request_id;
    } catch (e) { if (current === generation) {error = t.error(errorCode(e)); catchupPending = false;} }
  }
  async function reply(e: SubmitEvent) {
    e.preventDefault();
    if (!active || !enabled || replyPending || !intent.trim() || !lang.trim()) return;
    const query = { intent, lang, intentLang: t.locale };
    const current = ++replyGeneration;
    const isCurrent = () => active && enabled && current === replyGeneration
      && intent === query.intent && lang === query.lang && t.locale === query.intentLang;
    error = ''; suggestions = []; copied = -1; replyPending = true;
    try {
      const result = await api.reply(sessionId, query.intent, query.intentLang, query.lang);
      if (isCurrent()) suggestions = result.suggestions;
    } catch (e) { if (isCurrent()) error = t.error(errorCode(e)); }
    finally { if (current === replyGeneration) replyPending = false; }
  }
  async function copy(text: string, index: number) {
    const current = replyGeneration;
    try { await api.copy(text); if (current === replyGeneration) copied = index; }
    catch { if (current === replyGeneration) error = t('assistCopyFailed'); }
  }
</script>
<section class="panel assist" aria-label={t('assistTitle')}>
  <h2>{t('assistTitle')}</h2>
  {#if isLinux}<p class="hint">{t('assistLinux')}</p>{/if}
  {#if !enabled}<p role="note">{t('assistNoProfile')}</p>{:else}<p>{t('assistConsent', { provider })}</p>{/if}
  <fieldset disabled={!enabled || !active}>
    <label for="assist-minutes">{t('assistMinutes')}</label>
    <input id="assist-minutes" type="number" min="1" max="30" bind:value={minutes} />
    <label for="summary-lang">{t('outputLang')}</label>
    <select id="summary-lang" bind:value={summaryLang}><option value="vi">Tiếng Việt</option><option value="en">English</option></select>
    <button type="button" onclick={catchup} disabled={catchupPending || !minutes || minutes < 1 || minutes > 30}>{catchupPending ? t('assistBusy') : t('assistCatchup')}</button>
    <form onsubmit={reply}>
      <label for="assist-intent">{t('assistIntent')}</label>
      <textarea id="assist-intent" bind:value={intent} oninput={invalidateReply} maxlength="2000" required></textarea>
      <label for="assist-lang">{t('assistLanguage')}</label>
      <input id="assist-lang" bind:value={lang} oninput={invalidateReply} required maxlength="80" />
      <button type="submit" disabled={replyPending || !intent.trim()}>{replyPending ? t('assistBusy') : t('assistReplies')}</button>
    </form>
  </fieldset>
  <p role="alert">{error}</p>
  <div aria-live="polite">
    {#if summary}<h3>{t('assistSummary')}</h3><p class="content">{summary.summary}</p><ul>{#each summary.points as point, i (i)}<li class="content">{point}</li>{/each}</ul>{/if}
    {#each suggestions as suggestion, i (i)}
      <div><p class="content">{suggestion}</p><button type="button" onclick={() => copy(suggestion, i)}>{copied === i ? t('assistCopied') : t('assistCopy')}</button></div>
    {/each}
  </div>
</section>
<style>
  .assist { margin: 16px 0; }
  fieldset, form { display: grid; gap: 8px; min-width: 0; }
  textarea { min-height: 72px; width: 100%; box-sizing: border-box; }
  .content { white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
