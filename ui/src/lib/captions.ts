import type { AudioSource, SessionEvent } from './session';

export interface Translation {
  lang: string;
  text: string;
  sameLanguage: boolean;
}

export interface CaptionLine {
  tmpId: string;
  segmentId: string | null;
  source: AudioSource;
  seq: number | null;
  startMs: number | null;
  lang: string | null;
  text: string;
  translation: Translation | null;
  translationError: string | null;
}

export type ProviderState = { state: 'ok' | 'retrying' | 'failed'; errorCode: string | null };
export type CaptureState = { state: 'running' | 'stopped' | 'failed'; errorCode: string | null };

export type LogEntry =
  | { id: number; type: 'gap'; source: AudioSource; fromMs: number; toMs: number; errorCode: string }
  | { id: number; type: 'error'; errorCode: string }
  | { id: number; type: 'output_lang'; lang: string }
  | { id: number; type: 'provider'; kind: 'stt' | 'translate'; name: string };

type WithoutId<T> = T extends unknown ? Omit<T, 'id'> : never;
export type LogInput = WithoutId<LogEntry>;

export interface CaptionState {
  lines: CaptionLine[];
  providers: { stt: ProviderState | null; translate: ProviderState | null };
  captures: Partial<Record<AudioSource, CaptureState>>;
  log: LogEntry[];
  endedAt: number | null;
  nextLogId: number;
}

export const MAX_LINES = 1000;
const MAX_LOG = 200;

export function emptyCaptions(): CaptionState {
  return { lines: [], providers: { stt: null, translate: null }, captures: {}, log: [], endedAt: null, nextLogId: 1 };
}

export function addLog(state: CaptionState, entry: LogInput): CaptionState {
  const log = [...state.log, { ...entry, id: state.nextLogId } as LogEntry].slice(-MAX_LOG);
  return { ...state, log, nextLogId: state.nextLogId + 1 };
}

// Committed lines are ordered by `seq` (commit order across sources); open partials follow in arrival order.
function ordered(lines: CaptionLine[]): CaptionLine[] {
  const finals = lines.filter((l) => l.seq !== null).sort((a, b) => (a.seq ?? 0) - (b.seq ?? 0));
  const partials = lines.filter((l) => l.seq === null);
  return [...finals, ...partials].slice(-MAX_LINES);
}

function updateSegment(state: CaptionState, segmentId: string, update: (line: CaptionLine) => CaptionLine): CaptionState {
  const index = state.lines.findIndex((l) => l.segmentId === segmentId);
  if (index < 0) return state;
  const lines = [...state.lines];
  lines[index] = update(lines[index]);
  return { ...state, lines };
}

export function applyEvent(state: CaptionState, event: SessionEvent): CaptionState {
  switch (event.type) {
    case 'assist.done':
    case 'assist.error':
      return state;
    case 'caption.partial': {
      const index = state.lines.findIndex((l) => l.seq === null && l.tmpId === event.segment_tmp_id && l.source === event.source);
      if (index >= 0) {
        const lines = [...state.lines];
        lines[index] = { ...lines[index], text: event.text };
        return { ...state, lines };
      }
      const line: CaptionLine = {
        tmpId: event.segment_tmp_id, segmentId: null, source: event.source, seq: null, startMs: null,
        lang: null, text: event.text, translation: null, translationError: null,
      };
      return { ...state, lines: ordered([...state.lines, line]) };
    }
    case 'caption.final': {
      if (state.lines.some((l) => l.segmentId === event.segment_id)) return state;
      const line: CaptionLine = {
        tmpId: event.segment_tmp_id, segmentId: event.segment_id, source: event.source, seq: event.seq,
        startMs: event.start_ms, lang: event.lang, text: event.text, translation: null, translationError: null,
      };
      const rest = state.lines.filter((l) => !(l.seq === null && l.tmpId === event.segment_tmp_id && l.source === event.source));
      return { ...state, lines: ordered([...rest, line]) };
    }
    case 'translation.final':
      return updateSegment(state, event.segment_id, (l) => ({
        ...l,
        translation: { lang: event.lang, text: event.text, sameLanguage: event.same_language },
        translationError: null,
      }));
    case 'translation.error':
      return updateSegment(state, event.segment_id, (l) =>
        l.translation?.lang === event.lang ? l : { ...l, translationError: event.error_code },
      );
    case 'provider.status':
      return {
        ...state,
        providers: { ...state.providers, [event.kind]: { state: event.state, errorCode: event.error_code } },
      };
    case 'capture.status':
      return { ...state, captures: { ...state.captures, [event.source]: { state: event.state, errorCode: event.error_code } } };
    case 'session.gap':
      return addLog(state, { type: 'gap', source: event.source, fromMs: event.from_ms, toMs: event.to_ms, errorCode: event.error_code });
    case 'session.error':
      return addLog(state, { type: 'error', errorCode: event.error_code });
    case 'session.ended':
      return { ...state, endedAt: event.ended_at, lines: state.lines.filter((l) => l.seq !== null) };
    case 'notes.ready':
    case 'notes.error':
      return state;
  }
}

export function formatOffset(ms: number): string {
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = String(m).padStart(2, '0');
  const ss = String(s).padStart(2, '0');
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export interface OverlaySnapshot {
  lines: CaptionLine[];
  outputLang: string;
  active: boolean;
  problem: string | null;
}

export const OVERLAY_EVENT = 'parley://captions';
export const OVERLAY_READY = 'parley://captions-ready';
export const OVERLAY_HIDDEN = 'parley://captions-hidden';
export const OVERLAY_LINES = 4;
