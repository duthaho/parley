import { Channel, invoke } from '@tauri-apps/api/core';
import type { Label, ProviderKind } from './ipc';

export type AudioSource = 'remote' | 'mic';

export type CaptureInput =
  | { type: 'pulse'; source: AudioSource; device: string | null }
  | { type: 'wav'; source: AudioSource; path: string };

export interface StartInput {
  meeting_langs: string[];
  output_lang: string;
  stt_profile_id: string;
  translate_profile_id: string;
  llm_profile_id: string | null;
  capture: CaptureInput[];
}

export interface ConsentProvider {
  kind: ProviderKind;
  profile_id: string;
  name: string;
  adapter_id: string;
  adapter_name: Label;
  endpoint: string | null;
  locality: 'cloud' | 'local';
}

export interface ConsentStatus {
  version: number;
  acked: boolean;
  providers: ConsentProvider[];
}

export interface Started {
  session_id: string;
  history: 'persistent' | 'ephemeral';
  history_reason: string | null;
  assist_error?: string | null;
}

export type AssistEvent =
  | { type: 'assist.done'; request_id: string; output: { summary: string; points: string[] } }
  | { type: 'assist.error'; request_id: string; error_code: string };

export type SessionEvent =
  | AssistEvent
  | { type: 'caption.partial'; segment_tmp_id: string; source: AudioSource; text: string }
  | {
      type: 'caption.final';
      segment_tmp_id: string;
      segment_id: string;
      session_id: string;
      source: AudioSource;
      seq: number;
      start_ms: number;
      end_ms: number;
      lang: string | null;
      text: string;
    }
  | { type: 'translation.final'; segment_id: string; lang: string; text: string; same_language: boolean }
  | { type: 'translation.error'; segment_id: string; lang: string; error_code: string }
  | { type: 'provider.status'; kind: 'stt' | 'translate'; state: 'ok' | 'retrying' | 'failed'; error_code: string | null }
  | { type: 'capture.status'; source: AudioSource; state: 'running' | 'stopped' | 'failed'; error_code: string | null }
  | { type: 'session.gap'; source: AudioSource; from_ms: number; to_ms: number; error_code: string }
  | { type: 'session.error'; error_code: string }
  | { type: 'session.ended'; ended_at: number }
  | { type: 'notes.ready'; session_id: string }
  | { type: 'notes.error'; session_id: string; error_code: string };

export interface SessionApi {
  start(input: StartInput, onEvent: (event: SessionEvent) => void): Promise<Started>;
  stop(sessionId: string): Promise<void>;
  setOutputLang(sessionId: string, lang: string): Promise<void>;
  switchProvider(sessionId: string, kind: 'stt' | 'translate', profileId: string): Promise<void>;
  consentStatus(profileIds: string[]): Promise<ConsentStatus>;
  consentAck(version: number, profileIds: string[]): Promise<ConsentStatus>;
}

export const tauriSessionApi: SessionApi = {
  start: (input, onEvent) => {
    const channel = new Channel<SessionEvent>();
    channel.onmessage = onEvent;
    return invoke('session_start', { input, channel });
  },
  stop: (sessionId) => invoke('session_stop', { sessionId }),
  setOutputLang: (sessionId, lang) => invoke('session_set_output_lang', { sessionId, lang }),
  switchProvider: (sessionId, kind, profileId) => invoke('session_switch_provider', { sessionId, kind, profileId }),
  consentStatus: (profileIds) => invoke('consent_status', { profileIds }),
  consentAck: (version, profileIds) => invoke('consent_ack', { version, profileIds }),
};

export interface AssistApi {
  catchup(sessionId: string, minutes: number, lang: string): Promise<{ request_id: string }>;
  reply(sessionId: string, intent: string, intentLang: string, targetLang: string): Promise<{ suggestions: string[] }>;
  copy(text: string): Promise<void>;
}
export const tauriAssistApi: AssistApi = {
  catchup: (sessionId, minutes, lang) => invoke('assist_catchup', { sessionId, minutes, lang }),
  reply: (sessionId, intent, intentLang, targetLang) => invoke('assist_reply', { sessionId, intent, intentLang, targetLang }),
  copy: (text) => invoke('plugin:clipboard-manager|write_text', { text }),
};
