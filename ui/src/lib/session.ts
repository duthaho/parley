import { Channel, invoke } from '@tauri-apps/api/core';

export type AudioSource = 'remote' | 'mic';

export type CaptureInput =
  | { type: 'pulse'; source: AudioSource; device: string | null }
  | { type: 'wav'; source: AudioSource; path: string };

export interface StartInput {
  meeting_langs: string[];
  output_lang: string;
  stt_profile_id: string;
  translate_profile_id: string;
  capture: CaptureInput[];
  consent_acked: boolean;
}

export interface Started {
  session_id: string;
  history: 'persistent' | 'ephemeral';
  history_reason: string | null;
}

export type SessionEvent =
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
  | { type: 'session.ended'; ended_at: number };

export interface SessionApi {
  start(input: StartInput, onEvent: (event: SessionEvent) => void): Promise<Started>;
  stop(sessionId: string): Promise<void>;
  setOutputLang(sessionId: string, lang: string): Promise<void>;
  switchProvider(sessionId: string, kind: 'stt' | 'translate', profileId: string): Promise<void>;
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
};
