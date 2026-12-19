<script lang="ts">
  import { detectLocale, translator } from './lib/i18n';
  import { tauriSettingsApi } from './lib/ipc';
  import ProviderSettings from './settings/ProviderSettings.svelte';

  const t = translator(detectLocale());
  document.documentElement.lang = t.locale;
</script>

<svelte:head><title>Parley</title></svelte:head>
<ProviderSettings api={tauriSettingsApi} {t} />
