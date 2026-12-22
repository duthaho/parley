<script lang="ts">
  import type { AdapterView, ConnectionTest, ProfileView, ProviderKind, SettingsApi } from '../lib/ipc';
  import { errorCode } from '../lib/ipc';
  import type { Translate } from '../lib/i18n';
  import ProfileForm from './ProfileForm.svelte';

  interface Props {
    api: SettingsApi;
    t: Translate;
    onprofilessaved?: () => void;
  }
  let { api, t, onprofilessaved }: Props = $props();

  type TestState = { running: true } | { running: false; result: ConnectionTest | null; code: string | null };

  let adapters = $state<AdapterView[]>([]);
  let profiles = $state<ProfileView[]>([]);
  let status = $state<'loading' | 'ready' | 'error'>('loading');
  let loadError = $state('');
  let editing = $state<{ profile?: ProfileView } | null>(null);
  let notice = $state('');
  let tests = $state<Record<string, TestState>>({});

  const kinds: ProviderKind[] = ['stt', 'translate', 'llm'];
  const adapterById = $derived(new Map(adapters.map((a) => [a.id, a])));

  async function load() {
    status = 'loading';
    try {
      [adapters, profiles] = await Promise.all([api.adapters(), api.listProfiles()]);
      status = 'ready';
    } catch (error) {
      loadError = t.error(errorCode(error));
      status = 'error';
    }
  }

  async function refreshProfiles() {
    try {
      profiles = await api.listProfiles();
    } catch (error) {
      notice = t.error(errorCode(error));
    }
  }

  async function runTest(id: string) {
    tests[id] = { running: true };
    try {
      const result = await api.testProfile(id);
      tests[id] = { running: false, result, code: result.error_code };
    } catch (error) {
      tests[id] = { running: false, result: null, code: errorCode(error) };
    }
  }

  function saved(id: string, message: string) {
    editing = null;
    notice = message;
    delete tests[id];
    void refreshProfiles();
    onprofilessaved?.();
  }

  function keyStatus(profile: ProfileView): { text: string; tone: 'ok' | 'warn' | 'muted' } {
    const adapter = adapterById.get(profile.adapter_id);
    if (!adapter || adapter.secret_fields.length === 0) return { text: t('noKeyNeeded'), tone: 'muted' };
    if (profile.secret_error) return { text: t.error(profile.secret_error), tone: 'warn' };
    return profile.has_secret ? { text: t('keySaved'), tone: 'ok' } : { text: t('keyMissing'), tone: 'warn' };
  }

  void load();
</script>

<main class="settings">
  <header>
    <h1>{t('title')}</h1>
    <p class="hint">{t('intro')}</p>
  </header>

  <p class="notice" role="status" aria-live="polite">{notice}</p>

  {#if status === 'loading'}
    <p role="status" aria-busy="true">{t('loading')}</p>
  {:else if status === 'error'}
    <div class="panel warning" role="alert">
      <p>{t('loadFailed')} {loadError}</p>
      <button type="button" class="primary" onclick={load}>{t('retry')}</button>
    </div>
  {:else if adapters.length === 0}
    <p class="panel empty">{t('noAdapters')}</p>
  {:else}
    <div class="layout" class:with-form={editing}>
      <section aria-label={t('title')}>
        {#if profiles.length === 0}
          <p class="panel empty">{t('noProfiles')}</p>
        {/if}
        {#each kinds as kind (kind)}
          {@const group = profiles.filter((p) => p.kind === kind)}
          {#if group.length > 0}
            <h2>{t(`kind_${kind}`)}</h2>
            <ul class="profiles">
              {#each group as p (p.id)}
                {@const adapter = adapterById.get(p.adapter_id)}
                {@const key = keyStatus(p)}
                {@const test = tests[p.id]}
                <li class="panel profile">
                  <div class="profile-head">
                    <div>
                      <h3>{p.name}</h3>
                      <p class="hint">{adapter ? adapter.display_name[t.locale] : p.adapter_id}</p>
                    </div>
                    <span class="badge {key.tone}">{key.text}</span>
                  </div>
                  <div class="actions">
                    <button type="button" class="secondary" onclick={() => (editing = { profile: p })} aria-label="{t('edit')}: {p.name}">
                      {t('edit')}
                    </button>
                    <button type="button" class="secondary" onclick={() => runTest(p.id)} disabled={test?.running} aria-label="{t('test')}: {p.name}">
                      {test?.running ? t('testing') : t('test')}
                    </button>
                  </div>
                  <p class="test-result" role="status" aria-live="polite">
                    {#if test && !test.running}
                      {#if test.result?.ok}
                        <span class="ok-text">✓ {t('testOk', { ms: test.result.latency_ms })}</span>
                      {:else if test.code}
                        <span class="error-text">✕ {t.error(test.code)}</span>
                      {/if}
                    {/if}
                  </p>
                </li>
              {/each}
            </ul>
          {/if}
        {/each}
        {#if !editing}
          <button type="button" class="primary" onclick={() => { notice = ''; editing = {}; }}>{t('addProfile')}</button>
        {/if}
      </section>

      {#if editing}
        {#key editing}
          <ProfileForm {api} {t} {adapters} profile={editing.profile} onsaved={saved} oncancel={() => (editing = null)} />
        {/key}
      {/if}
    </div>
  {/if}
</main>

<style>
  .settings { max-width: 1040px; margin: 0 auto; padding: 24px; }
  header h1 { margin: 0 0 4px; font-size: 1.5rem; }
  h2 { font-size: 0.85rem; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); margin: 20px 0 8px; }
  .layout { display: grid; grid-template-columns: minmax(0, 1fr); gap: 24px; }
  .layout.with-form { grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr); align-items: start; }
  @media (max-width: 760px) { .layout.with-form { grid-template-columns: minmax(0, 1fr); } }
  .profiles { list-style: none; margin: 0; padding: 0; display: grid; gap: 12px; }
  .profile h3 { margin: 0; font-size: 1rem; }
  .profile .hint { margin: 2px 0 0; }
  .profile-head { display: flex; justify-content: space-between; gap: 12px; align-items: flex-start; }
  .badge { font-size: 0.8rem; padding: 2px 8px; border-radius: 999px; white-space: nowrap; border: 1px solid currentColor; }
  .badge.ok { color: var(--ok); }
  .badge.warn { color: var(--warn); white-space: normal; text-align: right; max-width: 55%; border-radius: 8px; }
  .badge.muted { color: var(--muted); }
  .test-result { margin: 8px 0 0; font-size: 0.9rem; }
  .test-result:empty { margin: 0; }
  .notice { min-height: 1.4em; color: var(--ok); }
  .empty { color: var(--muted); }
</style>
