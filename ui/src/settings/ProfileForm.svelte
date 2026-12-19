<script lang="ts">
  import type { AdapterView, ProfileView, SaveProfileInput, SettingsApi } from '../lib/ipc';
  import { untrack } from 'svelte';
  import { errorCode } from '../lib/ipc';
  import type { Translate } from '../lib/i18n';
  import { buildConfig, fieldsFromSchema, initialValues } from '../lib/schema';
  import type { FieldError, FieldValue } from '../lib/schema';

  interface Props {
    api: SettingsApi;
    t: Translate;
    adapters: AdapterView[];
    profile?: ProfileView;
    onsaved: (id: string, notice: string) => void;
    oncancel: () => void;
  }
  let { api, t, adapters, profile, onsaved, oncancel }: Props = $props();

  const isLinux = /linux/i.test(navigator.userAgent);
  const uid = $props.id();
  // The form is re-keyed per profile, so props are read once as its starting state.
  const start = untrack(() => {
    const adapter = adapters.find((a) => a.id === profile?.adapter_id);
    return {
      adapterId: adapter?.id ?? '',
      name: profile?.name ?? '',
      values: adapter ? initialValues(fieldsFromSchema(adapter.config_schema), profile?.config) : {},
      allowInsecure: profile?.allow_insecure_network ?? false,
    };
  });

  let adapterId = $state(start.adapterId);
  let name = $state(start.name);
  let values = $state<Record<string, FieldValue>>(start.values);
  let secrets = $state<Record<string, string>>({});
  let allowInsecure = $state(start.allowInsecure);
  let confirmingInsecure = $state(false);
  let errors = $state<Record<string, FieldError>>({});
  let formError = $state<string | null>(null);
  let saving = $state(false);
  let pending = $state<{ input: SaveProfileInput; code: string } | null>(null);

  const adapter = $derived(adapters.find((a) => a.id === adapterId));
  const fields = $derived(adapter ? fieldsFromSchema(adapter.config_schema) : []);
  const keyStored = $derived(Boolean(profile?.has_secret));

  function chooseAdapter(id: string) {
    adapterId = id;
    const next = adapters.find((a) => a.id === id);
    values = next ? initialValues(fieldsFromSchema(next.config_schema)) : {};
    secrets = {};
    errors = {};
  }

  function onInsecureToggle(event: Event) {
    const box = event.currentTarget as HTMLInputElement;
    if (box.checked) {
      box.checked = false;
      confirmingInsecure = true;
    } else {
      allowInsecure = false;
    }
  }

  function validate(): SaveProfileInput | null {
    if (!adapter) return null;
    const built = buildConfig(fields, values);
    const next: Record<string, FieldError> = { ...built.errors };
    if (!name.trim()) next.__name = 'required';

    const entered = Object.fromEntries(
      Object.entries(secrets).filter(([, v]) => v.trim() !== ''),
    );
    const replacing = Object.keys(entered).length > 0;
    // A saved map replaces the whole credential set, so a partial edit must not drop other keys.
    if (replacing || !profile) {
      for (const f of adapter.secret_fields) {
        if (f.required && !entered[f.id]) next[`secret:${f.id}`] = 'required';
      }
    }
    errors = next;
    if (Object.keys(next).length > 0) {
      formError = t('formInvalid');
      return null;
    }
    return {
      id: profile?.id,
      adapter_id: adapter.id,
      name: name.trim(),
      config: built.config,
      allow_insecure_network: allowInsecure,
      ...(replacing ? { secrets: entered } : {}),
    };
  }

  async function submit(input: SaveProfileInput) {
    saving = true;
    formError = null;
    try {
      const saved = await api.saveProfile(input);
      secrets = {};
      if (saved.secret_error && input.secrets) {
        pending = { input: { ...input, id: saved.id, session_only: false }, code: saved.secret_error };
        if (input.session_only) formError = t.error(saved.secret_error);
        return;
      }
      pending = null;
      onsaved(saved.id, input.session_only ? t('sessionOnlySaved') : t('saved'));
    } catch (error) {
      formError = t.error(errorCode(error));
    } finally {
      saving = false;
    }
  }

  function onSubmit(event: SubmitEvent) {
    event.preventDefault();
    const input = validate();
    if (input) void submit(input);
  }

  function useSessionOnly() {
    if (pending) void submit({ ...pending.input, session_only: true });
  }

  function discardPending() {
    if (!pending) return;
    const id = pending.input.id as string;
    pending = null;
    onsaved(id, t('saved'));
  }

  function fieldId(key: string) {
    return `${uid}-${key}`;
  }
</script>

{#if pending}
  <section class="panel warning" aria-labelledby="{uid}-pending-title">
    <h3 id="{uid}-pending-title">{t('sessionOnlyTitle')}</h3>
    <p class="error-text" role="alert">{t.error(pending.code)}</p>
    <p>{t('sessionOnlyBody')}</p>
    {#if isLinux && pending.code === 'KEYCHAIN_UNAVAILABLE'}<p>{t('linuxKeychainHelp')}</p>{/if}
    {#if formError}<p class="error-text" role="alert">{formError}</p>{/if}
    <div class="actions">
      <button type="button" class="secondary" onclick={discardPending} disabled={saving}>{t('sessionOnlyDiscard')}</button>
      <button type="button" class="primary" onclick={useSessionOnly} disabled={saving}>
        {saving ? t('saving') : t('sessionOnlyUse')}
      </button>
    </div>
  </section>
{:else}
  <form class="panel" onsubmit={onSubmit} novalidate aria-labelledby="{uid}-title">
    <h3 id="{uid}-title">{profile ? t('editProfile') : t('newProfile')}</h3>

    <div class="field">
      <label for={fieldId('__adapter')}>{t('adapter')}</label>
      <select
        id={fieldId('__adapter')}
        value={adapterId}
        disabled={Boolean(profile)}
        onchange={(e) => chooseAdapter(e.currentTarget.value)}
      >
        <option value="" disabled>{t('chooseAdapter')}</option>
        {#each adapters as a (a.id)}
          <option value={a.id}>
            {a.display_name[t.locale]} · {t(`kind_${a.kind}`)} · {t(`locality_${a.locality}`)}
          </option>
        {/each}
      </select>
    </div>

    {#if adapter}
      <div class="field">
        <label for={fieldId('__name')}>{t('name')} <span class="req">({t('required')})</span></label>
        <input
          id={fieldId('__name')}
          bind:value={name}
          maxlength="120"
          autocomplete="off"
          aria-invalid={errors.__name ? 'true' : undefined}
          aria-describedby={errors.__name ? fieldId('__name-err') : undefined}
        />
        {#if errors.__name}<p id={fieldId('__name-err')} class="error-text">{t('fieldError_required')}</p>{/if}
      </div>

      {#if fields.length > 0}
        <fieldset>
          <legend>{t('settings')}</legend>
          {#each fields as f (f.key)}
            {@const id = fieldId(f.key)}
            {@const description = f.description(t.locale)}
            {@const describedBy = [description ? `${id}-desc` : '', errors[f.key] ? `${id}-err` : ''].filter(Boolean).join(' ') || undefined}
            <div class="field" class:inline={f.control === 'boolean'}>
              {#if f.control === 'boolean'}
                <input {id} type="checkbox" bind:checked={values[f.key] as boolean} aria-describedby={describedBy} />
                <label for={id}>{f.label(t.locale)}</label>
              {:else}
                <label for={id}>
                  {f.label(t.locale)}
                  {#if f.required}<span class="req">({t('required')})</span>{/if}
                </label>
                {#if f.control === 'select'}
                  <select {id} value={values[f.key]} onchange={(e) => (values[f.key] = e.currentTarget.value)} aria-invalid={errors[f.key] ? 'true' : undefined} aria-describedby={describedBy}>
                    {#if !f.required}<option value=""></option>{/if}
                    {#each f.options as o (o.value)}<option value={o.value}>{String(o.raw)}</option>{/each}
                  </select>
                {:else if f.control === 'json'}
                  <textarea {id} rows="4" bind:value={values[f.key]} spellcheck="false" aria-invalid={errors[f.key] ? 'true' : undefined} aria-describedby={describedBy}></textarea>
                {:else}
                  <input
                    {id}
                    type={f.control === 'url' ? 'url' : f.control === 'text' ? 'text' : 'number'}
                    step={f.control === 'integer' ? '1' : f.control === 'number' ? 'any' : undefined}
                    min={f.min}
                    max={f.max}
                    maxlength={f.maxLength}
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={values[f.key]}
                    aria-invalid={errors[f.key] ? 'true' : undefined}
                    aria-describedby={describedBy}
                  />
                {/if}
              {/if}
              {#if description}<p id="{id}-desc" class="hint">{description}</p>{/if}
              {#if errors[f.key]}<p id="{id}-err" class="error-text">{t(`fieldError_${errors[f.key]}`)}</p>{/if}
            </div>
          {/each}
        </fieldset>
      {/if}

      {#if adapter.secret_fields.length > 0}
        <fieldset>
          <legend>{t('keys')}</legend>
          {#if profile}<p class="hint">{t('keyReplaceAll')}</p>{/if}
          {#each adapter.secret_fields as s (s.id)}
            {@const id = fieldId(`secret-${s.id}`)}
            {@const err = errors[`secret:${s.id}`]}
            <div class="field">
              <label for={id}>
                {s.label[t.locale]}
                {#if s.required}<span class="req">({t('required')})</span>{/if}
              </label>
              <input
                {id}
                type="password"
                autocomplete="off"
                spellcheck="false"
                maxlength="2048"
                placeholder={keyStored ? '••••••••' : ''}
                bind:value={secrets[s.id]}
                aria-invalid={err ? 'true' : undefined}
                aria-describedby={[keyStored ? `${id}-keep` : '', err ? `${id}-err` : ''].filter(Boolean).join(' ') || undefined}
              />
              {#if keyStored}<p id="{id}-keep" class="hint">{t('keyKeepHint')}</p>{/if}
              {#if err}<p id="{id}-err" class="error-text">{t('fieldError_required')}</p>{/if}
            </div>
          {/each}
        </fieldset>
      {/if}

      <div class="field inline">
        <input id={fieldId('__insecure')} type="checkbox" checked={allowInsecure} onchange={onInsecureToggle} />
        <label for={fieldId('__insecure')}>{t('insecure')}</label>
      </div>
      {#if confirmingInsecure}
        <div class="panel warning nested" role="alert">
          <p>{t('insecureWarning')}</p>
          <div class="actions">
            <button type="button" class="secondary" onclick={() => (confirmingInsecure = false)}>{t('cancel')}</button>
            <button type="button" class="danger" onclick={() => { allowInsecure = true; confirmingInsecure = false; }}>
              {t('insecureAccept')}
            </button>
          </div>
        </div>
      {:else if allowInsecure}
        <p class="hint warning-text">{t('insecureWarning')}</p>
      {/if}
    {/if}

    {#if formError}<p class="error-text" role="alert">{formError}</p>{/if}

    <div class="actions">
      <button type="button" class="secondary" onclick={oncancel} disabled={saving}>{t('cancel')}</button>
      <button type="submit" class="primary" disabled={saving || !adapter}>{saving ? t('saving') : t('save')}</button>
    </div>
  </form>
{/if}
