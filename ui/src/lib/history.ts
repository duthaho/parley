import { invoke } from '@tauri-apps/api/core';
import type { AudioSource } from './session';

export interface SessionSummary {
  session_id: string;
  title: string | null;
  started_at: number;
  ended_at: number | null;
  status: 'active' | 'ended' | 'interrupted';
  meeting_langs: string[];
  output_lang: string;
  segment_count: number;
  has_notes: boolean;
  ephemeral: boolean;
}

export interface HistoryList {
  mode: 'persistent' | 'ephemeral';
  reason: string | null;
  sessions: SessionSummary[];
}

export interface TranscriptLine {
  segment_id: string;
  source: AudioSource;
  seq: number;
  start_ms: number;
  end_ms: number;
  lang: string | null;
  text: string;
  translations: { lang: string; text: string | null; status: 'ok' | 'same_language' | 'failed' }[];
}

export interface SessionDetail {
  session: SessionSummary;
  transcript: TranscriptLine[];
}

export type Texts = Record<string, string>;

export interface Notes {
  languages: string[];
  summary: Texts;
  decisions: { segment_ids: string[]; [lang: string]: string | string[] }[];
  action_items: { text: Texts; owner: string | null; due: string | null; segment_ids: string[] }[];
}

export interface NotesView {
  status: 'none' | 'generating' | 'ready' | 'failed';
  notes: Notes | null;
  error_code: string | null;
}

export interface HistoryApi {
  list(): Promise<HistoryList>;
  get(sessionId: string): Promise<SessionDetail>;
  remove(sessionId: string): Promise<void>;
  notes(sessionId: string): Promise<NotesView>;
  regenerate(sessionId: string, llmProfileId: string): Promise<NotesView>;
  exportMarkdown(sessionId: string, locale: string): Promise<{ saved: boolean }>;
}

export const tauriHistoryApi: HistoryApi = {
  list: () => invoke('session_list'),
  get: (sessionId) => invoke('session_get', { sessionId }),
  remove: (sessionId) => invoke('session_delete', { sessionId }),
  notes: (sessionId) => invoke('notes_get', { sessionId }),
  regenerate: (sessionId, llmProfileId) => invoke('notes_regenerate', { sessionId, llmProfileId }),
  exportMarkdown: (sessionId, locale) => invoke('notes_export_markdown', { sessionId, locale }),
};

// Decisions keep their texts flat next to segment_ids (design §3.7.5 notes JSON).
export function decisionText(decision: Notes['decisions'][number], lang: string): string {
  const text = decision[lang];
  return typeof text === 'string' ? text : '';
}
