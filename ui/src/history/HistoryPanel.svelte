<script lang="ts">
  import { untrack } from 'svelte';
  import { formatOffset } from '../lib/captions';
  import { decisionText, type HistoryApi, type HistoryList, type NotesView, type SessionDetail, type SessionSummary } from '../lib/history';
  import type { Translate } from '../lib/i18n';
  import { errorCode, type ProfileView, type SettingsApi } from '../lib/ipc';
  import type { SessionApi } from '../lib/session';

  interface Props {
    historyApi: HistoryApi;
    settingsApi: SettingsApi;
    consentApi: Pick<SessionApi, 'consentStatus' | 'consentAck'>;
    t: Translate;
    sessionId?: string | null;
    onopenproviders: () => void;
  }
  let { historyApi, settingsApi, consentApi, t, sessionId = null, onopenproviders }: Props = $props();

  const NOTES_POLL_MS = 2000;

  let list = $state<HistoryList | null>(null);
  let listStatus = $state<'loading' | 'ready' | 'error'>('loading');
  let listError = $state('');
  let message = $state('');

  let selected = $state<string | null>(untrack(() => sessionId));
  let detail = $state<SessionDetail | null>(null);
  let detailStatus = $state<'loading' | 'ready' | 'error'>('loading');
  let detailError = $state('');
  let notes = $state<NotesView | null>(null);
  let llmProfiles = $state<ProfileView[]>([]);
  let llmId = $state('');
  let notesBusy = $state(false);
  let notesMessage = $state('');
  let notesError = $state('');
  let consentNeeded = $state<string | null>(null);
  let confirmingDelete = $state(false);
  let deleting = $state(false);
  let deleteError = $state('');
  let headingEl = $state<HTMLElement | null>(null);
  let confirmEl = $state<HTMLElement | null>(null);

  const dateTime = $derived(new Intl.DateTimeFormat(t.locale, { dateStyle: 'medium', timeStyle: 'short' }));
  const languageNames = $derived(new Intl.DisplayNames([t.locale], { type: 'language' }));
  const langName = (tag: string) => languageNames.of(tag) ?? tag;

  function title(s: SessionSummary): string {
    return s.title ?? t('untitledSession', { date: dateTime.format(new Date(s.started_at)) });
  }
  function minutes(s: SessionSummary): number | null {
    return s.ended_at === null ? null : Math.max(1, Math.round((s.ended_at - s.started_at) / 60000));
  }

  function detailMeta(s: SessionSummary): string {
    const length = minutes(s);
    return [
      dateTime.format(new Date(s.started_at)),
      length === null ? '' : t('sessionDuration', { minutes: length }),
      t(`status_${s.status}`),
      s.ephemeral ? t('inMemoryOnly') : '',
    ].filter(Boolean).join(' · ');
  }

  async function loadList() {
    listStatus = 'loading';
    try {
      list = await historyApi.list();
      listStatus = 'ready';
    } catch (error) {
      listError = t.error(errorCode(error));
      listStatus = 'error';
    }
  }

  async function loadNotes(id: string) {
    try {
      const view = await historyApi.notes(id);
      if (selected === id) notes = view;
    } catch (error) {
      if (selected === id) notesError = t.error(errorCode(error));
    }
  }

  async function open(id: string) {
    selected = id;
    detail = null;
    notes = null;
    notesMessage = '';
    notesError = '';
    consentNeeded = null;
    confirmingDelete = false;
    deleteError = '';
    message = '';
    detailStatus = 'loading';
    try {
      const [value, profiles] = await Promise.all([historyApi.get(id), settingsApi.listProfiles().catch(() => [] as ProfileView[])]);
      if (selected !== id) return;
      detail = value;
      llmProfiles = profiles.filter((p) => p.kind === 'llm');
      if (!llmProfiles.some((p) => p.id === llmId)) llmId = llmProfiles[0]?.id ?? '';
      detailStatus = 'ready';
      queueMicrotask(() => headingEl?.focus());
      await loadNotes(id);
    } catch (error) {
      if (selected !== id) return;
      detailError = t.error(errorCode(error));
      detailStatus = 'error';
    }
  }

  function back() {
    selected = null;
    detail = null;
    notes = null;
    void loadList();
  }

  $effect(() => {
    if (notes?.status !== 'generating' || !selected) return;
    const id = selected;
    const timer = setTimeout(() => void loadNotes(id), NOTES_POLL_MS);
    return () => clearTimeout(timer);
  });

  async function writeNotes() {
    if (!detail || !llmId) return;
    const id = detail.session.session_id;
    notesBusy = true;
    notesMessage = '';
    notesError = '';
    try {
      const consent = await consentApi.consentStatus([llmId]);
      if (!consent.acked) {
        const p = consent.providers[0];
        consentNeeded = `${p.name} — ${p.adapter_name[t.locale]}${p.endpoint ? ` (${p.endpoint})` : ''}`;
        notesBusy = false;
        return;
      }
      notes = await historyApi.regenerate(id, llmId);
    } catch (error) {
      notesError = t.error(errorCode(error));
    }
    notesBusy = false;
  }

  async function ackAndWrite() {
    notesBusy = true;
    try {
      await consentApi.consentAck((await consentApi.consentStatus([llmId])).version, [llmId]);
      consentNeeded = null;
    } catch (error) {
      notesError = t.error(errorCode(error));
      notesBusy = false;
      return;
    }
    await writeNotes();
  }

  async function exportNotes() {
    if (!detail) return;
    notesBusy = true;
    notesMessage = '';
    notesError = '';
    try {
      const { saved } = await historyApi.exportMarkdown(detail.session.session_id, t.locale);
      notesMessage = saved ? t('exported') : t('exportCancelled');
    } catch (error) {
      notesError = t.error(errorCode(error));
    }
    notesBusy = false;
  }

  function askDelete() {
    confirmingDelete = true;
    deleteError = '';
    queueMicrotask(() => confirmEl?.focus());
  }

  async function remove() {
    if (!detail) return;
    deleting = true;
    deleteError = '';
    try {
      await historyApi.remove(detail.session.session_id);
      deleting = false;
      back();
      message = t('deleted');
    } catch (error) {
      deleteError = t.error(errorCode(error));
      deleting = false;
    }
  }

  function confirmKeys(event: KeyboardEvent) {
    if (event.key === 'Escape') confirmingDelete = false;
  }

  void loadList();
  untrack(() => selected && void open(selected));
</script>

<main class="history">
  {#if selected === null}
    <header>
      <h1>{t('historyTitle')}</h1>
      <p class="hint">{t('historyIntro')}</p>
    </header>
    <p role="status" class="ok-text">{message}</p>
    {#if listStatus === 'loading'}
      <p role="status" aria-busy="true">{t('historyLoading')}</p>
    {:else if listStatus === 'error'}
      <div class="panel warning" role="alert">
        <p>{t('historyLoadFailed')} {listError}</p>
        <button type="button" class="primary" onclick={loadList}>{t('retry')}</button>
      </div>
    {:else if list}
      {#if list.mode === 'ephemeral'}
        <div class="panel warning off" role="note">
          <p><strong>{t('historyOff')}</strong>{list.reason ? ` (${t.error(list.reason)})` : ''}</p>
          <p class="hint">{t('historyOffHint')}</p>
        </div>
      {/if}
      {#if list.sessions.length === 0}
        <div class="panel empty"><p>{t('historyEmpty')}</p></div>
      {:else}
        <ul class="sessions">
          {#each list.sessions as s (s.session_id)}
            {@const length = minutes(s)}
            <li>
              <button type="button" class="session-item" onclick={() => open(s.session_id)}>
                <span class="name">{title(s)}</span>
                <span class="meta">
                  <span>{dateTime.format(new Date(s.started_at))}</span>
                  {#if length !== null}<span>{t('sessionDuration', { minutes: length })}</span>{/if}
                  <span>{t('sessionLines', { count: s.segment_count })}</span>
                  <span>{s.meeting_langs.map(langName).join(' · ')}</span>
                </span>
                <span class="tags">
                  {#if s.status !== 'ended'}<span class="tag warn">{t(`status_${s.status}`)}</span>{/if}
                  {#if s.has_notes}<span class="tag">{t('hasNotes')}</span>{/if}
                  {#if s.ephemeral}<span class="tag warn">{t('inMemoryOnly')}</span>{/if}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}
  {:else}
    <button type="button" class="link" onclick={back}>← {t('backToList')}</button>
    {#if detailStatus === 'loading'}
      <p role="status" aria-busy="true">{t('historyLoading')}</p>
    {:else if detailStatus === 'error'}
      <div class="panel warning" role="alert">
        <p>{t('sessionLoadFailed')} {detailError}</p>
        <button type="button" class="primary" onclick={() => selected && open(selected)}>{t('retry')}</button>
      </div>
    {:else if detail}
      {@const s = detail.session}
      <header class="detail-head">
        <div>
          <h1 tabindex="-1" bind:this={headingEl}>{title(s)}</h1>
          <p class="hint">{detailMeta(s)}</p>
        </div>
        <button type="button" class="danger" onclick={askDelete} disabled={s.status === 'active' || deleting}>{t('deleteSession')}</button>
      </header>

      {#if confirmingDelete}
        <div class="panel warning confirm" role="alertdialog" aria-modal="false" aria-labelledby="delete-title" aria-describedby="delete-body"
          tabindex="-1" bind:this={confirmEl} onkeydown={confirmKeys}>
          <h3 id="delete-title">{t('deleteConfirmTitle')}</h3>
          <p id="delete-body">{t('deleteConfirmBody')}</p>
          {#if deleteError}<p class="error-text" role="alert">{deleteError}</p>{/if}
          <div class="actions">
            <button type="button" onclick={() => (confirmingDelete = false)} disabled={deleting}>{t('cancel')}</button>
            <button type="button" class="danger" onclick={remove} disabled={deleting}>{deleting ? t('deleting') : t('deleteConfirm')}</button>
          </div>
        </div>
      {/if}

      <section class="panel notes" aria-labelledby="notes-title">
        <h2 id="notes-title">{t('notesTitle')}</h2>
        {#if notes === null}
          <p role="status" aria-busy="true">{t('historyLoading')}</p>
        {:else if notes.status === 'generating'}
          <p role="status" aria-busy="true">{t('notesGenerating')}</p>
        {:else if notes.status === 'ready' && notes.notes}
          {@const n = notes.notes}
          <h3>{t('notesSummary')}</h3>
          {#each n.languages as lang (lang)}
            <p class="bilingual" {lang}><span class="lang">{lang.toUpperCase()}</span>{n.summary[lang]}</p>
          {/each}
          <h3>{t('notesDecisions')}</h3>
          {#if n.decisions.length === 0}
            <p class="hint">{t('notesNoneRecorded')}</p>
          {:else}
            <ol>
              {#each n.decisions as d, i (i)}
                <li>{#each n.languages as lang (lang)}<p class="bilingual" {lang}><span class="lang">{lang.toUpperCase()}</span>{decisionText(d, lang)}</p>{/each}</li>
              {/each}
            </ol>
          {/if}
          <h3>{t('notesActions')}</h3>
          {#if n.action_items.length === 0}
            <p class="hint">{t('notesNoneRecorded')}</p>
          {:else}
            <ul>
              {#each n.action_items as a, i (i)}
                <li>
                  {#each n.languages as lang (lang)}<p class="bilingual" {lang}><span class="lang">{lang.toUpperCase()}</span>{a.text[lang]}</p>{/each}
                  <p class="hint">{[a.owner ? t('notesOwner', { name: a.owner }) : t('notesNoOwner'), a.due ? t('notesDue', { date: a.due }) : ''].filter(Boolean).join(' · ')}</p>
                </li>
              {/each}
            </ul>
          {/if}
        {:else if notes.status === 'failed'}
          <p class="error-text" role="alert">{t('notesFailed', { error: t.error(notes.error_code ?? 'IPC_FAILED') })}</p>
        {:else}
          <p class="hint">{t('notesEmpty')}</p>
        {/if}

        {#if notes && notes.status !== 'generating'}
          <div class="notes-actions">
            {#if notes.status === 'ready'}
              <button type="button" class="primary" onclick={exportNotes} disabled={notesBusy}>{notesBusy ? t('exporting') : t('exportMarkdown')}</button>
            {/if}
            {#if s.status !== 'active'}
              {#if llmProfiles.length === 0}
                <p class="hint">{t('notesNeedLlm')} <button type="button" class="link" onclick={onopenproviders}>{t('goProviders')}</button></p>
              {:else}
                <div class="field">
                  <label for="notes-llm">{t('llmProfile')}</label>
                  <select id="notes-llm" value={llmId} disabled={notesBusy} onchange={(e) => (llmId = e.currentTarget.value)}>
                    {#each llmProfiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
                  </select>
                </div>
                <button type="button" onclick={writeNotes} disabled={notesBusy || !llmId}>
                  {notes.status === 'ready' ? t('notesRegenerate') : t('notesGenerate')}
                </button>
              {/if}
            {/if}
          </div>
          {#if consentNeeded}
            <div class="panel nested consent" role="group" aria-labelledby="notes-consent">
              <h3 id="notes-consent">{t('consentTitle')}</h3>
              <p>{t('notesConsent', { name: consentNeeded })}</p>
              <p>{t('consentResponsibility')}</p>
              <button type="button" class="primary" onclick={ackAndWrite} disabled={notesBusy}>{t('consentAck')}</button>
            </div>
          {/if}
          {#if notes.status === 'ready'}<p class="hint">{t('exportHint')}</p>{/if}
          <p role="status" class="ok-text">{notesMessage}</p>
          {#if notesError}<p class="error-text" role="alert">{notesError}</p>{/if}
        {/if}
      </section>

      <h2>{t('transcript')}</h2>
      <ol class="panel transcript" aria-label={t('transcript')}>
        {#each detail.transcript as line (line.segment_id)}
          {@const translation = line.translations.find((x) => x.lang === s.output_lang) ?? line.translations[0]}
          <li data-source={line.source}>
            <p class="meta"><time>{formatOffset(line.start_ms)}</time> · {[t(`source_${line.source}`), line.lang].filter(Boolean).join(' · ')}</p>
            <p class="original" lang={line.lang ?? undefined}>{line.text}</p>
            {#if translation?.text && translation.status === 'ok'}
              <p class="translation" lang={translation.lang}>{translation.text}</p>
            {:else if translation?.status !== 'same_language'}
              <p class="hint">{t('translationUnavailable')}</p>
            {/if}
          </li>
        {:else}
          <li class="hint">{t('transcriptEmpty')}</li>
        {/each}
      </ol>
    {/if}
  {/if}
</main>

<style>
  .history { max-width: 960px; margin: 0 auto; padding: 24px; }
  h1 { margin: 0 0 4px; font-size: 1.5rem; overflow-wrap: anywhere; }
  h1:focus { outline: none; }
  h2 { font-size: 0.85rem; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); margin: 20px 0 8px; }
  .panel h2 { margin-top: 0; }
  .panel h3 { margin: 12px 0 6px; font-size: 1rem; }
  [role='status']:empty { display: none; }
  .off p { margin: 0 0 4px; }
  .sessions { list-style: none; margin: 16px 0 0; padding: 0; display: grid; gap: 8px; }
  .session-item {
    width: 100%; text-align: left; display: grid; gap: 4px; padding: 12px 14px;
    background: var(--surface); border-radius: 10px;
  }
  .session-item .name { font-weight: 600; overflow-wrap: anywhere; }
  .meta, .tags { display: flex; flex-wrap: wrap; gap: 4px 12px; color: var(--muted); font-size: 0.9rem; }
  .tag { border: 1px solid var(--border); border-radius: 999px; padding: 0 8px; font-size: 0.8rem; }
  .tag.warn { color: var(--warn); border-color: var(--warn); }
  .detail-head { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: flex-start; gap: 12px; margin: 12px 0 16px; }
  button.link { border: 0; background: none; padding: 4px 0; color: var(--accent); text-decoration: underline; }
  .confirm { margin-bottom: 16px; }
  .confirm h3 { margin-top: 0; }
  .notes ol, .notes ul { padding-left: 20px; margin: 0; }
  .notes li { margin-bottom: 8px; }
  .bilingual { margin: 0 0 4px; overflow-wrap: anywhere; }
  .lang { display: inline-block; min-width: 2.2em; color: var(--muted); font-size: 0.8rem; font-weight: 600; }
  .notes-actions { display: flex; flex-wrap: wrap; align-items: flex-end; gap: 8px 12px; margin-top: 16px; }
  .notes-actions .field { margin-bottom: 0; min-width: 0; }
  .transcript { list-style: none; padding: 8px 16px; }
  .transcript li { padding: 8px 0; border-bottom: 1px solid var(--border); }
  .transcript li:last-child { border-bottom: 0; }
  .transcript p { margin: 0; overflow-wrap: anywhere; }
  .transcript .translation { color: var(--muted); }
</style>
