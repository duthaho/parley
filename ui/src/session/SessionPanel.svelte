<script lang="ts">
  import { untrack } from 'svelte';
  import { applyEvent, addLog, emptyCaptions, formatOffset, OVERLAY_LINES, type CaptionState, type LogEntry } from '../lib/captions';
  import type { Translate } from '../lib/i18n';
  import { errorCode, type ProfileView, type SettingsApi } from '../lib/ipc';
  import type { OverlayHost } from '../lib/overlay';
  import type { AudioSource, CaptureInput, ConsentProvider, ConsentStatus, SessionApi, Started } from '../lib/session';
  import AssistPanel from './AssistPanel.svelte';
  import type { AssistEvent } from '../lib/session';
  import CaptionRow from './CaptionRow.svelte';

  interface Props {
    settingsApi: SettingsApi;
    sessionApi: SessionApi;
    overlay: OverlayHost;
    t: Translate;
    isLinux: boolean;
    profilesRevision?: number;
    onopenproviders: () => void;
    onopensession?: (sessionId: string) => void;
  }
  let { settingsApi, sessionApi, overlay, t, isLinux, profilesRevision = 0, onopenproviders, onopensession = () => undefined }: Props = $props();

  type SourceForm = { enabled: boolean; mode: 'pulse' | 'wav'; path: string };
  type ProviderKindLive = 'stt' | 'translate';

  const LANGS = ['en', 'vi', 'ja', 'ko', 'zh', 'fr', 'de', 'es'];
  const SOURCES: AudioSource[] = ['remote', 'mic'];
  const LIVE_KINDS: ProviderKindLive[] = ['stt', 'translate'];
  const languageNames = $derived(new Intl.DisplayNames([t.locale], { type: 'language' }));
  const langName = (tag: string) => languageNames.of(tag) ?? tag;
  const initial = untrack(() => ({ lang: t.locale as string, mode: isLinux ? ('pulse' as const) : ('wav' as const) }));

  let profiles = $state<ProfileView[]>([]);
  let loadStatus = $state<'loading' | 'ready' | 'error'>('loading');
  let loadError = $state('');

  let assistEvent = $state<AssistEvent | null>(null);
  let sttId = $state('');
  let translateId = $state('');
  let llmId = $state('');
  let lang1 = $state('en');
  let lang2 = $state('vi');
  let outputLang = $state(initial.lang);
  let sources = $state<Record<AudioSource, SourceForm>>({
    remote: { enabled: true, mode: initial.mode, path: '' },
    mic: { enabled: false, mode: initial.mode, path: '' },
  });
  type ConsentState =
    | { status: 'loading' }
    | { status: 'error'; message: string }
    | { status: 'ready'; value: ConsentStatus };
  let consent = $state<ConsentState>({ status: 'loading' });
  let acking = $state(false);
  let switchConsent = $state<{ kind: ProviderKindLive; id: string; value: ConsentStatus } | null>(null);
  let consentRequest = 0;
  let sessionRun = 0;
  let notesState = $state<{ status: 'generating' | 'ready' | 'failed' | 'none'; errorCode: string | null } | null>(null);
  let formErrors = $state<string[]>([]);

  let phase = $state<'idle' | 'starting' | 'running' | 'stopping'>('idle');
  let session = $state<Started | null>(null);
  let captions = $state<CaptionState>(emptyCaptions());
  let actionError = $state('');
  let switching = $state<ProviderKindLive | 'lang' | null>(null);
  let overlayVisible = $state(false);
  let transcriptEl = $state<HTMLElement | null>(null);

  const live = $derived(phase === 'running' || phase === 'stopping');
  const sttProfiles = $derived(profiles.filter((p) => p.kind === 'stt'));
  const translateProfiles = $derived(profiles.filter((p) => p.kind === 'translate'));
  const llmProfiles = $derived(profiles.filter((p) => p.kind === 'llm'));
  const profileById = $derived(new Map(profiles.map((p) => [p.id, p])));

  function selectDefaults() {
    if (live) return;
    if (!profileById.has(sttId)) sttId = sttProfiles[0]?.id ?? '';
    if (!profileById.has(translateId)) translateId = translateProfiles[0]?.id ?? '';
    if (llmId && !profileById.has(llmId)) llmId = '';
  }

  async function load() {
    loadStatus = 'loading';
    try {
      profiles = await settingsApi.listProfiles();
      selectDefaults();
      loadStatus = 'ready';
    } catch (error) {
      loadError = t.error(errorCode(error));
      loadStatus = 'error';
    }
  }

  // Refreshes in place so a running session keeps its transcript.
  async function refreshProfiles() {
    if (loadStatus !== 'ready') return load();
    try {
      profiles = await settingsApi.listProfiles();
    } catch (error) {
      actionError = t.error(errorCode(error));
      return;
    }
    selectDefaults();
    void loadConsent();
  }

  function describe(p: ConsentProvider): string {
    const endpoint = p.endpoint ? ` (${p.endpoint})` : '';
    return `${p.name} — ${p.adapter_name[t.locale]}${endpoint} · ${t(`locality_${p.locality}`)}`;
  }

  function selectedIds(): string[] {
    return [sttId, translateId, llmId].filter((id) => id !== '');
  }

  // AC15: core is the source of truth for which services receive data and whether the user confirmed them.
  async function loadConsent() {
    const ids = selectedIds();
    const request = ++consentRequest;
    if (!sttId || !translateId) return;
    consent = { status: 'loading' };
    try {
      const value = await sessionApi.consentStatus(ids);
      if (request === consentRequest) consent = { status: 'ready', value };
    } catch (error) {
      if (request === consentRequest) consent = { status: 'error', message: t.error(errorCode(error)) };
    }
  }

  async function ackConsent() {
    if (consent.status !== 'ready') return;
    acking = true;
    const request = ++consentRequest;
    try {
      const value = await sessionApi.consentAck(consent.value.version, selectedIds());
      if (request === consentRequest) {
        consent = { status: 'ready', value };
        formErrors = formErrors.filter((e) => e !== t('errorConsent'));
      }
    } catch (error) {
      if (request === consentRequest) consent = { status: 'error', message: t.error(errorCode(error)) };
    }
    acking = false;
  }

  $effect(() => {
    void [sttId, translateId, llmId, loadStatus];
    if (loadStatus === 'ready' && !live) untrack(() => void loadConsent());
  });

  let seenRevision = untrack(() => profilesRevision);
  $effect(() => {
    if (profilesRevision === seenRevision) return;
    seenRevision = profilesRevision;
    untrack(() => void refreshProfiles());
  });

  // A failed live change leaves the selection on the old value; the DOM select must be put back explicitly.
  function chooseProfile(kind: ProviderKindLive, select: HTMLSelectElement) {
    const id = select.value;
    if (live) {
      void switchProvider(kind, id).then(() => (select.value = kind === 'stt' ? sttId : translateId));
      return;
    }
    if (kind === 'stt') sttId = id;
    else translateId = id;
  }

  function captureInputs(): CaptureInput[] {
    return SOURCES.filter((s) => sources[s].enabled).map((source) =>
      sources[source].mode === 'wav'
        ? { type: 'wav', source, path: sources[source].path.trim() }
        : { type: 'pulse', source, device: null },
    );
  }

  function isAbsolute(path: string): boolean {
    return path.startsWith('/') || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith('\\\\');
  }

  function validate(): string[] {
    const errors: string[] = [];
    if (!sttId) errors.push(t('errorPickSttProfile'));
    if (!translateId) errors.push(t('errorPickTranslateProfile'));
    const enabled = SOURCES.filter((s) => sources[s].enabled);
    if (enabled.length === 0) errors.push(t('errorNoSource'));
    if (enabled.some((s) => sources[s].mode === 'wav' && !isAbsolute(sources[s].path.trim()))) errors.push(t('errorWavPath'));
    if (consent.status !== 'ready' || !consent.value.acked) errors.push(t('errorConsent'));
    return errors;
  }

  async function start(event: SubmitEvent) {
    event.preventDefault();
    actionError = '';
    formErrors = validate();
    if (formErrors.length > 0) return;
    phase = 'starting';
    captions = emptyCaptions();
    notesState = null;
    assistEvent = null;
    const meetingLangs = lang2 && lang2 !== lang1 ? [lang1, lang2] : [lang1];
    const run = ++sessionRun;
    try {
      session = await sessionApi.start(
        {
          meeting_langs: meetingLangs,
          output_lang: outputLang,
          stt_profile_id: sttId,
          translate_profile_id: translateId,
          llm_profile_id: llmId || null,
          capture: captureInputs(),
        },
        (sessionEvent) => {
          // An earlier session's channel stays open for its notes; its events must not touch this one.
          if (run !== sessionRun) return;
          if (sessionEvent.type === 'assist.done' || sessionEvent.type === 'assist.error') assistEvent = sessionEvent;
          captions = applyEvent(captions, sessionEvent);
          if (sessionEvent.type === 'session.ended') phase = 'idle';
          const own = sessionEvent.type.startsWith('notes.') && 'session_id' in sessionEvent && sessionEvent.session_id === session?.session_id;
          if (sessionEvent.type === 'notes.ready' && own) notesState = { status: 'ready', errorCode: null };
          if (sessionEvent.type === 'notes.error' && own) notesState = { status: 'failed', errorCode: sessionEvent.error_code };
        },
      );
      if (phase === 'starting') phase = 'running';
    } catch (error) {
      phase = 'idle';
      session = null;
      actionError = t.error(errorCode(error));
    }
  }

  async function stop() {
    if (!session) return;
    actionError = '';
    phase = 'stopping';
    const withNotes = llmId !== '' && !session.assist_error;
    try {
      await sessionApi.stop(session.session_id);
    } catch (error) {
      actionError = t.error(errorCode(error));
    }
    phase = 'idle';
    if (notesState === null) notesState = { status: withNotes ? 'generating' : 'none', errorCode: null };
  }

  async function switchProvider(kind: ProviderKindLive, id: string) {
    if (!session) return;
    actionError = '';
    switching = kind;
    try {
      await sessionApi.switchProvider(session.session_id, kind, id);
      if (kind === 'stt') sttId = id;
      else translateId = id;
      captions = addLog(captions, { type: 'provider', kind, name: profileById.get(id)?.name ?? id });
    } catch (error) {
      if (errorCode(error) === 'CONSENT_REQUIRED') await askSwitchConsent(kind, id);
      else actionError = t.error(errorCode(error));
    }
    switching = null;
  }

  // A live switch to a destination not yet confirmed is refused by core; confirm it here, then retry.
  async function askSwitchConsent(kind: ProviderKindLive, id: string) {
    try {
      switchConsent = { kind, id, value: await sessionApi.consentStatus([id]) };
    } catch (error) {
      actionError = t.error(errorCode(error));
    }
  }

  async function ackSwitch() {
    if (!switchConsent) return;
    const { kind, id, value } = switchConsent;
    acking = true;
    try {
      await sessionApi.consentAck(value.version, [id]);
      switchConsent = null;
    } catch (error) {
      actionError = t.error(errorCode(error));
      acking = false;
      return;
    }
    acking = false;
    await switchProvider(kind, id);
  }

  async function changeOutputLang(select: HTMLSelectElement) {
    const lang = select.value;
    if (!live || !session) {
      outputLang = lang;
      return;
    }
    actionError = '';
    switching = 'lang';
    try {
      await sessionApi.setOutputLang(session.session_id, lang);
      outputLang = lang;
      captions = addLog(captions, { type: 'output_lang', lang });
    } catch (error) {
      actionError = t.error(errorCode(error));
    }
    select.value = outputLang;
    switching = null;
  }

  async function toggleOverlay() {
    actionError = '';
    try {
      if (overlayVisible) await overlay.hide();
      else await overlay.show();
      overlayVisible = !overlayVisible;
      publish();
    } catch {
      actionError = t('overlayFailed');
    }
  }

  function overlayProblem(): string | null {
    for (const kind of LIVE_KINDS) {
      const status = captions.providers[kind];
      if (status?.state === 'failed') return `${t(`kind_${kind}`)}: ${t('providerState_failed')}`;
    }
    for (const source of SOURCES) {
      const status = captions.captures[source];
      if (status?.state === 'failed') return `${t(`source_${source}`)}: ${t.error(status.errorCode ?? 'IPC_FAILED')}`;
    }
    return null;
  }

  function publish() {
    void overlay
      .publish({
        lines: $state.snapshot(captions.lines.slice(-OVERLAY_LINES)),
        outputLang,
        active: live,
        problem: overlayProblem(),
      })
      .catch(() => undefined);
  }

  function logText(entry: LogEntry): string {
    switch (entry.type) {
      case 'gap':
        return t('log_gap', {
          source: t(`source_${entry.source}`), from: formatOffset(entry.fromMs), to: formatOffset(entry.toMs), error: t.error(entry.errorCode),
        });
      case 'error':
        return t.error(entry.errorCode);
      case 'output_lang':
        return t('log_output_lang', { lang: langName(entry.lang) });
      case 'provider':
        return t('log_provider', { kind: t(`kind_${entry.kind}`), name: entry.name });
    }
  }

  $effect(publish);

  $effect(() => {
    const stops: (() => void)[] = [];
    let disposed = false;
    const keep = (unlisten: () => void) => (disposed ? unlisten() : stops.push(unlisten));
    void overlay.onReady(publish).then(keep, () => undefined);
    void overlay.onHidden(() => (overlayVisible = false)).then(keep, () => undefined);
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  });

  $effect.pre(() => {
    void captions.lines;
    const el = transcriptEl;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    if (atBottom) queueMicrotask(() => (el.scrollTop = el.scrollHeight));
  });

  void load();
</script>

<main class="session">
  <header class="head">
    <div>
      <h1>{t('sessionTitle')}</h1>
      <p class="hint">{t('sessionIntro')}</p>
    </div>
    <button type="button" class="secondary" aria-pressed={overlayVisible} onclick={toggleOverlay}>
      {overlayVisible ? t('hideOverlay') : t('showOverlay')}
    </button>
  </header>

  {#if loadStatus === 'loading'}
    <p role="status" aria-busy="true">{t('sessionLoading')}</p>
  {:else if loadStatus === 'error'}
    <div class="panel warning" role="alert">
      <p>{t('loadFailed')} {loadError}</p>
      <button type="button" class="primary" onclick={load}>{t('retry')}</button>
    </div>
  {:else if sttProfiles.length === 0 || translateProfiles.length === 0}
    <div class="panel empty">
      <p>{t('needProfiles')}</p>
      <button type="button" class="primary" onclick={onopenproviders}>{t('goProviders')}</button>
    </div>
  {:else}
    <div class="layout">
      <form class="panel controls" onsubmit={start} novalidate aria-label={t('sessionTitle')}>
        <div class="field">
          <label for="stt-profile">{t('sttProfile')}</label>
          <select id="stt-profile" value={sttId} disabled={phase === 'starting' || phase === 'stopping' || switching !== null}
            onchange={(e) => chooseProfile('stt', e.currentTarget)}>
            {#if !sttId}<option value="">{t('chooseProfile')}</option>{/if}
            {#each sttProfiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
        </div>
        <div class="field">
          <label for="translate-profile">{t('translateProfile')}</label>
          <select id="translate-profile" value={translateId} disabled={phase === 'starting' || phase === 'stopping' || switching !== null}
            onchange={(e) => chooseProfile('translate', e.currentTarget)}>
            {#if !translateId}<option value="">{t('chooseProfile')}</option>{/if}
            {#each translateProfiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
        </div>
        {#if live}<p class="hint">{switching === 'stt' || switching === 'translate' ? t('switching') : t('switchHint')}</p>{/if}
        {#if live && switchConsent}
          <section class="panel nested consent" aria-labelledby="switch-consent-title">
            <h3 id="switch-consent-title">{t('consentTitle')}</h3>
            <p>{t('consentSwitch')}</p>
            <ul class="destinations">
              {#each switchConsent.value.providers as p (p.profile_id)}
                <li><strong>{t(`consentRole_${p.kind}`)}</strong><span class="dest">{describe(p)}</span></li>
              {/each}
            </ul>
            <p>{t('consentResponsibility')}</p>
            <div class="actions">
              <button type="button" onclick={() => (switchConsent = null)} disabled={acking}>{t('cancel')}</button>
              <button type="button" class="primary" onclick={ackSwitch} disabled={acking}>{acking ? t('saving') : t('consentAck')}</button>
            </div>
          </section>
        {/if}
        <div class="field">
          <label for="llm-profile">{t('llmProfile')}</label>
          <select id="llm-profile" value={llmId} disabled={phase !== 'idle'} aria-describedby="llm-profile-hint"
            onchange={(e) => (llmId = e.currentTarget.value)}>
            <option value="">{t('noLlm')}</option>
            {#each llmProfiles as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
          <p class="hint" id="llm-profile-hint">{t('llmHint')}</p>
        </div>

        <div class="row2">
          <div class="field">
            <label for="lang1">{t('meetingLang1')}</label>
            <select id="lang1" value={lang1} disabled={phase !== 'idle'} onchange={(e) => (lang1 = e.currentTarget.value)}>
              {#each LANGS as tag (tag)}<option value={tag}>{langName(tag)}</option>{/each}
            </select>
          </div>
          <div class="field">
            <label for="lang2">{t('meetingLang2')}</label>
            <select id="lang2" bind:value={lang2} disabled={phase !== 'idle'}>
              <option value="">{t('noSecondLang')}</option>
              {#each LANGS.filter((tag) => tag !== lang1) as tag (tag)}<option value={tag}>{langName(tag)}</option>{/each}
            </select>
          </div>
        </div>
        <div class="field">
          <label for="output-lang">{t('outputLang')}</label>
          <select id="output-lang" value={outputLang} disabled={phase === 'starting' || phase === 'stopping' || switching !== null}
            onchange={(e) => changeOutputLang(e.currentTarget)}>
            {#each LANGS as tag (tag)}<option value={tag}>{langName(tag)}</option>{/each}
          </select>
        </div>

        <fieldset disabled={phase !== 'idle'}>
          <legend>{t('sources')}</legend>
          {#if !isLinux}<p class="hint">{t('nativeCaptureLater')}</p>{/if}
          {#each SOURCES as source (source)}
            {@const form = sources[source]}
            <div class="source">
              <div class="field inline">
                <input id="src-{source}" type="checkbox" bind:checked={form.enabled} />
                <label for="src-{source}">{t(`source_${source}`)}</label>
              </div>
              {#if form.enabled}
                <div class="field">
                  <label for="mode-{source}" class="sr-only">{t('sourceMode', { source: t(`source_${source}`) })}</label>
                  <select id="mode-{source}" bind:value={form.mode}>
                    {#if isLinux}<option value="pulse">{t('sourceSystem')}</option>{/if}
                    <option value="wav">{t('sourceWav')}</option>
                  </select>
                </div>
                {#if form.mode === 'wav'}
                  <div class="field">
                    <label for="wav-{source}">{t('wavPath', { source: t(`source_${source}`) })}</label>
                    <input id="wav-{source}" type="text" spellcheck="false" autocomplete="off" bind:value={form.path}
                      aria-describedby="wav-{source}-hint" />
                    <p class="hint" id="wav-{source}-hint">{t('wavPathHint')}</p>
                  </div>
                {/if}
              {/if}
            </div>
          {/each}
        </fieldset>

        {#if phase === 'idle'}
          <section class="panel nested consent" aria-labelledby="consent-title">
            <h3 id="consent-title">{t('consentTitle')}</h3>
            {#if consent.status === 'loading'}
              <p role="status" aria-busy="true">{t('consentLoading')}</p>
            {:else if consent.status === 'error'}
              <p class="error-text" role="alert">{t('consentFailed')} {consent.message}</p>
              <button type="button" class="secondary" onclick={loadConsent}>{t('retry')}</button>
            {:else}
              <p>{t('consentIntro')}</p>
              <ul class="destinations">
                {#each consent.value.providers as p (p.profile_id)}
                  <li>
                    <strong>{t(`consentRole_${p.kind}`)}</strong>
                    <span class="dest">{describe(p)}</span>
                  </li>
                {/each}
              </ul>
              {#if consent.value.acked}
                <p class="ok-text">{t('consentAcked')}</p>
              {:else}
                <p>{t('consentResponsibility')}</p>
                <button type="button" class="primary" onclick={ackConsent} disabled={acking}>{acking ? t('saving') : t('consentAck')}</button>
              {/if}
            {/if}
          </section>
        {/if}

        {#if formErrors.length > 0}
          <ul class="error-text" role="alert">
            {#each formErrors as message (message)}<li>{message}</li>{/each}
          </ul>
        {/if}

        <div class="actions">
          {#if phase === 'idle' || phase === 'starting'}
            <button type="submit" class="primary" disabled={phase === 'starting'}>
              {phase === 'starting' ? t('starting') : t('start')}
            </button>
          {:else}
            <button type="button" class="danger" onclick={stop} disabled={phase === 'stopping'}>
              {phase === 'stopping' ? t('stopping') : t('stop')}
            </button>
          {/if}
        </div>
      </form>

      <section class="output" aria-label={t('transcript')}>
        <p class="error-text" role="alert">{actionError}</p>

        {#if session}
          <div class="panel status" aria-label={t('status')}>
            <p class="state">
              {#if live}<span class="dot" aria-hidden="true"></span>{t('running')}{:else}{t('ended')}{/if}
            </p>
            {#if session.history === 'ephemeral'}
              <p class="badge-warn" role="note">
                <strong>{t('historyEphemeral')}</strong>
                {#if session.history_reason}<span>({t.error(session.history_reason)})</span>{/if}
                <span class="hint">{t('historyEphemeralHint')}</span>
              </p>
            {:else}
              <p class="hint">{t('historySaved')}</p>
            {/if}
            <dl>
              {#each LIVE_KINDS as kind (kind)}
                {@const status = captions.providers[kind]}
                {#if status}
                  <dt>{t(`kind_${kind}`)}</dt>
                  <dd class:warning-text={status.state !== 'ok'}>
                    {t(`providerState_${status.state}`)}{#if status.errorCode} — {t.error(status.errorCode)}{/if}
                  </dd>
                {/if}
              {/each}
              {#each SOURCES as source (source)}
                {@const status = captions.captures[source]}
                {#if status}
                  <dt>{t(`source_${source}`)}</dt>
                  <dd class:warning-text={status.state === 'failed'}>
                    {t(`captureState_${status.state}`)}{#if status.errorCode} — {t.error(status.errorCode)}{/if}
                  </dd>
                {/if}
              {/each}
            </dl>
          </div>
        {/if}

        {#if session && !live && notesState}
          <div class="panel notes-status" class:warning={notesState.status === 'failed'}>
            {#if notesState.status === 'generating'}
              <p role="status" aria-busy="true">{t('notesGenerating')}</p>
            {:else if notesState.status === 'ready'}
              <p role="status" class="ok-text">{t('notesReady')}</p>
              <button type="button" class="primary" onclick={() => session && onopensession(session.session_id)}>{t('openNotes')}</button>
            {:else}
              <p role={notesState.status === 'failed' ? 'alert' : undefined}>
                {notesState.status === 'failed' ? t('notesFailed', { error: t.error(notesState.errorCode ?? 'IPC_FAILED') }) : t('notesNone')}
              </p>
              <button type="button" class="secondary" onclick={() => session && onopensession(session.session_id)}>{t('openInHistory')}</button>
            {/if}
          </div>
        {/if}

        {#if captions.log.length > 0}
          <section class="events" aria-label={t('events')}>
            <h2>{t('events')}</h2>
            <ul>
              {#each captions.log as entry (entry.id)}
                <li class:warning-text={entry.type === 'gap' || entry.type === 'error'}>{logText(entry)}</li>
              {/each}
            </ul>
          </section>
        {/if}

        {#if session}
          {#if session.assist_error}<p role="alert">{t.error(session.assist_error)}</p>{/if}
          {#key session.session_id}
            <AssistPanel meetingLang={lang1} sessionId={session.session_id} active={phase === 'running'} enabled={!!llmId && !session.assist_error} provider={String(profileById.get(llmId)?.config.endpoint ?? profileById.get(llmId)?.name ?? llmId)} event={assistEvent} {t} {isLinux} />
          {/key}
        {/if}
        <h2>{t('transcript')}</h2>
        <div class="panel transcript" role="log" aria-label={t('transcript')} bind:this={transcriptEl}>
          {#if captions.lines.length === 0}
            <p class="hint">{session ? t('transcriptEmpty') : t('transcriptIdle')}</p>
          {:else}
            {#each captions.lines as line (line.segmentId ?? `${line.source}:${line.tmpId}`)}
              <CaptionRow {line} {t} />
            {/each}
          {/if}
        </div>
      </section>
    </div>
  {/if}
</main>

<style>
  .session { max-width: 1180px; margin: 0 auto; padding: 24px; }
  .head { display: flex; justify-content: space-between; align-items: flex-start; gap: 16px; }
  .head h1 { margin: 0 0 4px; font-size: 1.5rem; }
  .layout { display: grid; grid-template-columns: minmax(280px, 380px) minmax(0, 1fr); gap: 24px; align-items: start; margin-top: 16px; }
  @media (max-width: 820px) { .layout { grid-template-columns: 1fr; } }
  .controls fieldset { min-width: 0; }
  .controls select, .controls input[type='text'] { width: 100%; box-sizing: border-box; }
  .row2 { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 12px; align-items: end; }
  .source { margin-bottom: 4px; }
  .consent p { margin: 0 0 12px; }
  .destinations { margin: 0 0 12px; padding-left: 18px; }
  .destinations li { margin-bottom: 6px; overflow-wrap: anywhere; }
  .destinations .dest { display: block; color: var(--muted); }
  .notes-status { margin-top: 12px; }
  .notes-status p { margin: 0 0 8px; }
  .consent h3 { margin-bottom: 6px; }
  ul.error-text { padding-left: 18px; }
  h2 { font-size: 0.85rem; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); margin: 16px 0 8px; }
  .output > .error-text:empty { display: none; }
  .status p { margin: 0 0 6px; }
  .state { font-weight: 600; display: flex; align-items: center; gap: 8px; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--danger); }
  .badge-warn { color: var(--warn); display: flex; flex-wrap: wrap; gap: 6px; align-items: baseline; }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 2px 12px; margin: 8px 0 0; }
  dt { color: var(--muted); }
  dd { margin: 0; }
  .events ul { margin: 0; padding-left: 18px; font-size: 0.9rem; }
  .transcript { max-height: 60vh; overflow-y: auto; padding-top: 4px; padding-bottom: 4px; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
  .empty p { margin-top: 0; }
</style>
