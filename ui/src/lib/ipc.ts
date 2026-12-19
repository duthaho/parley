import { invoke } from '@tauri-apps/api/core';

export type ProviderKind = 'stt' | 'translate' | 'llm';
export type Locale = 'en' | 'vi';
export type Label = Record<Locale, string>;

export interface SecretField {
  id: string;
  label: Label;
  required: boolean;
}

export interface AdapterView {
  id: string;
  kind: ProviderKind;
  display_name: Label;
  config_schema: Record<string, unknown>;
  secret_fields: SecretField[];
  locality: 'cloud' | 'local';
}

export interface ProfileView {
  id: string;
  adapter_id: string;
  kind: ProviderKind;
  name: string;
  config: Record<string, unknown>;
  allow_insecure_network: boolean;
  has_secret: boolean;
  secret_error: string | null;
}

export interface SaveProfileInput {
  id?: string;
  adapter_id: string;
  name: string;
  config: Record<string, unknown>;
  secrets?: Record<string, string>;
  session_only?: boolean;
  allow_insecure_network?: boolean;
}

export interface SavedProfile {
  id: string;
  secret_error: string | null;
}

export interface ConnectionTest {
  ok: boolean;
  latency_ms: number;
  error_code: string | null;
}

export interface SettingsApi {
  adapters(): Promise<AdapterView[]>;
  listProfiles(): Promise<ProfileView[]>;
  saveProfile(input: SaveProfileInput): Promise<SavedProfile>;
  testProfile(id: string): Promise<ConnectionTest>;
}

export const tauriSettingsApi: SettingsApi = {
  adapters: () => invoke('provider_adapters'),
  listProfiles: () => invoke('provider_profile_list'),
  saveProfile: (input) => invoke('provider_profile_save', { input }),
  testProfile: (id) => invoke('provider_profile_test', { id }),
};

// Tauri rejects with a bare string when a command is not permitted for this window.
export function errorCode(error: unknown): string {
  if (error && typeof error === 'object' && 'code' in error && typeof error.code === 'string') {
    return error.code;
  }
  return 'IPC_FAILED';
}
