<script lang="ts">
  import type { Translate } from './lib/i18n';
  import { tauriSettingsApi } from './lib/ipc';
  import { tauriOverlayHost } from './lib/overlay';
  import { tauriSessionApi } from './lib/session';
  import SessionPanel from './session/SessionPanel.svelte';
  import ProviderSettings from './settings/ProviderSettings.svelte';

  interface Props {
    t: Translate;
    isLinux: boolean;
  }
  let { t, isLinux }: Props = $props();

  type View = 'session' | 'providers';
  const views: View[] = ['session', 'providers'];
  let view = $state<View>('session');
  let profilesRevision = $state(0);
</script>

<svelte:head><title>Parley</title></svelte:head>
<nav aria-label="Parley">
  {#each views as v (v)}
    <button type="button" class:current={view === v} aria-current={view === v ? 'page' : undefined} onclick={() => (view = v)}>
      {t(`nav_${v}`)}
    </button>
  {/each}
</nav>
<!-- The session panel stays mounted so a running session keeps its channel and transcript. -->
<div hidden={view !== 'session'}>
  <SessionPanel settingsApi={tauriSettingsApi} sessionApi={tauriSessionApi} overlay={tauriOverlayHost} {t} {isLinux} {profilesRevision}
    onopenproviders={() => (view = 'providers')} />
</div>
{#if view === 'providers'}
  <ProviderSettings api={tauriSettingsApi} {t} onprofilessaved={() => profilesRevision++} />
{/if}

<style>
  nav { display: flex; gap: 4px; padding: 8px 24px 0; border-bottom: 1px solid var(--border); background: var(--surface); }
  nav button { border: 0; border-bottom: 3px solid transparent; border-radius: 0; background: transparent; padding: 8px 12px; }
  nav button.current { border-bottom-color: var(--accent); font-weight: 600; }
</style>
