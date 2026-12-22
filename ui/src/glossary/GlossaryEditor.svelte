<script lang="ts">
  import { onMount } from 'svelte';
  import type { GlossaryApi, GlossaryTerm } from '../lib/glossary';
  import type { Translate } from '../lib/i18n';
  import { errorCode } from '../lib/ipc';

  let { api, t }: { api: GlossaryApi; t: Translate } = $props();
  let terms = $state<GlossaryTerm[]>([]);
  let loading = $state(true);
  let busy = $state(false);
  let failure = $state('');
  let draft = $state<GlossaryTerm | null>(null);
  let aliases = $state('');
  let english = $state('');
  let vietnamese = $state('');

  async function load() {
    loading = true;
    failure = '';
    try { terms = await api.list(); }
    catch (error) { failure = errorCode(error); }
    finally { loading = false; }
  }
  onMount(() => { void load(); });

  function edit(term?: GlossaryTerm) {
    draft = term ? { ...term, aliases: [...term.aliases], translations: { ...term.translations } }
      : { id: '', term: '', term_lang: 'en', aliases: [], translations: {}, note: null };
    aliases = draft.aliases.join('\n');
    english = draft.translations.en ?? '';
    vietnamese = draft.translations.vi ?? '';
    failure = '';
  }
  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!draft || busy) return;
    busy = true;
    failure = '';
    const translations = { ...draft.translations };
    if (english.trim()) translations.en = english.trim(); else delete translations.en;
    if (vietnamese.trim()) translations.vi = vietnamese.trim(); else delete translations.vi;
    try {
      const saved = await api.upsert({ ...draft, term: draft.term.trim(),
        term_lang: draft.term_lang.trim(), aliases: aliases.split('\n').map((a) => a.trim()).filter(Boolean),
        translations });
      terms = [...terms.filter((row) => row.id !== saved.id), saved].sort((a, b) => a.term.localeCompare(b.term));
      draft = null;
    } catch (error) { failure = errorCode(error); }
    finally { busy = false; }
  }
  async function remove(id: string) {
    busy = true;
    failure = '';
    try { await api.delete(id); terms = terms.filter((term) => term.id !== id); }
    catch (error) { failure = errorCode(error); }
    finally { busy = false; }
  }
</script>

<main>
  <h1>{t('glossaryTitle')}</h1>
  <p>{t('glossaryIntro')}</p>
  {#if failure}<p role="alert">{t.error(failure)}</p>{/if}
  {#if loading}<p role="status">{t('glossaryLoading')}</p>
  {:else}
    <button type="button" disabled={busy} onclick={() => edit()}>{t('glossaryAdd')}</button>
    {#if failure && !draft}<button type="button" disabled={busy} onclick={load}>{t('retry')}</button>{/if}
    {#if draft}
      <form onsubmit={save}>
        <label for="glossary-term">{t('glossaryTerm')}</label>
        <input id="glossary-term" bind:value={draft.term} required maxlength="256" disabled={busy} />
        <label for="glossary-language">{t('glossaryLanguage')}</label>
        <input id="glossary-language" bind:value={draft.term_lang} required maxlength="64" disabled={busy} />
        <label for="glossary-aliases">{t('glossaryAliases')}</label>
        <textarea id="glossary-aliases" bind:value={aliases} disabled={busy}></textarea>
        <label for="glossary-en">{t('glossaryEnglish')}</label>
        <input id="glossary-en" bind:value={english} maxlength="256" disabled={busy} />
        <label for="glossary-vi">{t('glossaryVietnamese')}</label>
        <input id="glossary-vi" bind:value={vietnamese} maxlength="256" disabled={busy} />
        <label for="glossary-note">{t('glossaryNote')}</label>
        <textarea id="glossary-note" bind:value={draft.note} maxlength="2048" disabled={busy}></textarea>
        <div class="actions">
          <button type="submit" disabled={busy}>{t(busy ? 'saving' : 'save')}</button>
          <button type="button" disabled={busy} onclick={() => (draft = null)}>{t('cancel')}</button>
        </div>
      </form>
    {/if}
    {#if terms.length === 0}<p>{t('glossaryEmpty')}</p>{/if}
    <ul>
      {#each terms as term (term.id)}
        <li>
          <strong>{term.term}</strong> <span>({term.term_lang})</span>
          <p>{Object.entries(term.translations).map(([lang, text]) => lang + ': ' + text).join(' · ')}</p>
          {#if term.aliases.length}<p>{term.aliases.join(' · ')}</p>{/if}
          <div class="actions">
            <button type="button" disabled={busy} onclick={() => edit(term)} aria-label={t('glossaryEdit', { term: term.term })}>{t('edit')}</button>
            <button type="button" disabled={busy} onclick={() => remove(term.id)} aria-label={t('glossaryDelete', { term: term.term })}>{t('glossaryRemove')}</button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</main>

<style>
  main { max-width: 850px; margin: 0 auto; padding: 24px; }
  form { display: grid; gap: 8px; margin-top: 16px; max-width: 560px; }
  textarea { font: inherit; padding: 8px; min-height: 64px; }
  ul { padding: 0; list-style: none; }
  li { padding: 16px 0; border-bottom: 1px solid var(--border); overflow-wrap: anywhere; }
  li p { margin: 8px 0; }
  .actions { display: flex; gap: 8px; flex-wrap: wrap; }
</style>
