<script lang="ts">
  import { initialLocale, localeNames, locales, saveLocale, translator } from './lib/i18n';
  import { tauriSettingsApi } from './lib/ipc';
  import type { Locale, SettingsApi } from './lib/ipc';
  import ProviderSettings from './settings/ProviderSettings.svelte';

  let { api = tauriSettingsApi }: { api?: SettingsApi } = $props();

  let locale = $state<Locale>(initialLocale());
  const t = $derived(translator(locale));

  $effect(() => {
    document.documentElement.lang = locale;
  });

  function choose(next: Locale) {
    locale = next;
    saveLocale(next);
  }
</script>

<svelte:head><title>Parley</title></svelte:head>
<div class="topbar">
  <label for="ui-language">{t('language')}</label>
  <select id="ui-language" value={locale} onchange={(e) => choose(e.currentTarget.value as Locale)}>
    {#each locales as l (l)}<option value={l} lang={l}>{localeNames[l]}</option>{/each}
  </select>
</div>
<ProviderSettings {api} {t} />

<style>
  .topbar { max-width: 1040px; margin: 0 auto; padding: 12px 24px 0; display: flex; justify-content: flex-end; align-items: center; gap: 8px; }
</style>
