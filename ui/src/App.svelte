<script lang="ts">
  import HistoryPanel from './history/HistoryPanel.svelte';
  import { tauriHistoryApi, type HistoryApi } from './lib/history';
  import { initialLocale, localeNames, locales, saveLocale, translator } from './lib/i18n';
  import { tauriSettingsApi } from './lib/ipc';
  import type { Locale, SettingsApi } from './lib/ipc';
  import { tauriOverlayHost } from './lib/overlay';
  import { tauriSessionApi, type SessionApi } from './lib/session';
  import SessionPanel from './session/SessionPanel.svelte';
  import GlossaryEditor from './glossary/GlossaryEditor.svelte';
  import { tauriGlossaryApi } from './lib/glossary';
  import ProviderSettings from './settings/ProviderSettings.svelte';

  interface Props {
    api?: SettingsApi;
    sessionApi?: SessionApi;
    historyApi?: HistoryApi;
    isLinux?: boolean;
  }
  let { api = tauriSettingsApi, sessionApi = tauriSessionApi, historyApi = tauriHistoryApi, isLinux = false }: Props = $props();

  let locale = $state<Locale>(initialLocale());
  const t = $derived(translator(locale));

  $effect(() => {
    document.documentElement.lang = locale;
  });

  function choose(next: Locale) {
    locale = next;
    saveLocale(next);
  }

  // Providers stays last: the layout harness opens it as the last tab.
  type View = 'session' | 'history' | 'glossary' | 'providers';
  const views: View[] = ['session', 'history', 'glossary', 'providers'];
  let view = $state<View>('session');
  let profilesRevision = $state(0);
  let historySession = $state<string | null>(null);
  let historyVisit = $state(0);

  function show(next: View, sessionId: string | null = null) {
    historySession = sessionId;
    if (next === 'history') historyVisit++;
    view = next;
  }
</script>

<svelte:head><title>Parley</title></svelte:head>
<div class="topbar">
  <nav aria-label="Parley">
    {#each views as v (v)}
      <button type="button" class:current={view === v} aria-current={view === v ? 'page' : undefined} onclick={() => show(v)}>
        {t(`nav_${v}`)}
      </button>
    {/each}
  </nav>
  <div class="language">
    <label for="ui-language">{t('language')}</label>
    <select id="ui-language" value={locale} onchange={(e) => choose(e.currentTarget.value as Locale)}>
      {#each locales as l (l)}<option value={l} lang={l}>{localeNames[l]}</option>{/each}
    </select>
  </div>
</div>
{#if view === 'providers'}
  <ProviderSettings {api} {t} onprofilessaved={() => profilesRevision++} />
{:else if view === 'history'}
  {#key historyVisit}
    <HistoryPanel {historyApi} settingsApi={api} consentApi={sessionApi} {t} sessionId={historySession}
      onopenproviders={() => show('providers')} />
  {/key}
{/if}
{#if view === 'glossary'}
  <GlossaryEditor api={tauriGlossaryApi} {t} />
{/if}
<!-- The session panel stays mounted so a running session keeps its channel and transcript. -->
<div hidden={view !== 'session'}>
  <SessionPanel settingsApi={api} {sessionApi} overlay={tauriOverlayHost} {t} {isLinux} {profilesRevision}
    onopenproviders={() => show('providers')} onopensession={(id) => show('history', id)} />
</div>

<style>
  .topbar { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: flex-end; gap: 8px 16px; padding: 8px 24px 0; border-bottom: 1px solid var(--border); background: var(--surface); }
  nav { display: flex; flex-wrap: wrap; gap: 4px; min-width: 0; }
  nav button { border: 0; border-bottom: 3px solid transparent; border-radius: 0; background: transparent; padding: 8px 12px; }
  nav button.current { border-bottom-color: var(--accent); font-weight: 600; }
  .language { display: flex; align-items: center; gap: 8px; padding-bottom: 6px; }
</style>
