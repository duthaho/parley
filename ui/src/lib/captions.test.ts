import { describe, expect, it } from 'vitest';
import { applyEvent, emptyCaptions, formatOffset, type CaptionState } from './captions';
import type { SessionEvent } from './session';

function run(events: SessionEvent[], state: CaptionState = emptyCaptions()): CaptionState {
  return events.reduce(applyEvent, state);
}

function final(over: Partial<Extract<SessionEvent, { type: 'caption.final' }>> = {}): SessionEvent {
  return {
    type: 'caption.final', segment_tmp_id: 't1', segment_id: 's1', session_id: 'x', source: 'remote',
    seq: 1, start_ms: 1500, end_ms: 2500, lang: 'en', text: 'Hello team', ...over,
  };
}

describe('applyEvent', () => {
  it('replaces a partial in place and turns it into the final line', () => {
    const state = run([
      { type: 'caption.partial', segment_tmp_id: 't1', source: 'remote', text: 'Hel' },
      { type: 'caption.partial', segment_tmp_id: 't1', source: 'remote', text: 'Hello te' },
      final(),
    ]);
    expect(state.lines).toHaveLength(1);
    expect(state.lines[0]).toMatchObject({ segmentId: 's1', text: 'Hello team', seq: 1, startMs: 1500 });
  });

  it('keeps partials from different sources apart even with the same temporary id', () => {
    const state = run([
      { type: 'caption.partial', segment_tmp_id: 't1', source: 'remote', text: 'remote words' },
      { type: 'caption.partial', segment_tmp_id: 't1', source: 'mic', text: 'mic words' },
      final({ source: 'mic', text: 'mic final' }),
    ]);
    expect(state.lines.map((l) => [l.source, l.text])).toEqual([['mic', 'mic final'], ['remote', 'remote words']]);
  });

  it('orders committed lines by seq and keeps open partials last', () => {
    const state = run([
      { type: 'caption.partial', segment_tmp_id: 'm', source: 'mic', text: 'still talking' },
      final({ segment_tmp_id: 'b', segment_id: 's2', seq: 2, text: 'second' }),
      final({ segment_tmp_id: 'a', segment_id: 's1', seq: 1, text: 'first' }),
    ]);
    expect(state.lines.map((l) => l.text)).toEqual(['first', 'second', 'still talking']);
  });

  it('ignores a duplicate final for an already committed segment', () => {
    const state = run([final(), final({ text: 'changed' })]);
    expect(state.lines).toHaveLength(1);
    expect(state.lines[0].text).toBe('Hello team');
  });

  it('attaches translations by segment id and keeps the original when translation fails', () => {
    const state = run([
      final(),
      final({ segment_tmp_id: 't2', segment_id: 's2', seq: 2, text: 'Next item' }),
      { type: 'translation.final', segment_id: 's1', lang: 'vi', text: 'Chào cả nhóm', same_language: false },
      { type: 'translation.error', segment_id: 's2', lang: 'vi', error_code: 'PROVIDER_TIMEOUT' },
    ]);
    expect(state.lines[0].translation).toEqual({ lang: 'vi', text: 'Chào cả nhóm', sameLanguage: false });
    expect(state.lines[1]).toMatchObject({ text: 'Next item', translation: null, translationError: 'PROVIDER_TIMEOUT' });
  });

  it('does not let a late error for the same language overwrite a delivered translation', () => {
    const state = run([
      final(),
      { type: 'translation.final', segment_id: 's1', lang: 'vi', text: 'Chào', same_language: false },
      { type: 'translation.error', segment_id: 's1', lang: 'vi', error_code: 'PROVIDER_REPLACED' },
    ]);
    expect(state.lines[0]).toMatchObject({ translation: { text: 'Chào' }, translationError: null });
  });

  it('tracks provider and capture status and logs gaps and errors in order', () => {
    const state = run([
      { type: 'provider.status', kind: 'stt', state: 'retrying', error_code: 'PROVIDER_NETWORK' },
      { type: 'capture.status', source: 'remote', state: 'running', error_code: null },
      { type: 'session.gap', source: 'remote', from_ms: 1000, to_ms: 4000, error_code: 'PROVIDER_NETWORK' },
      { type: 'session.error', error_code: 'STORE_ERROR' },
    ]);
    expect(state.providers.stt).toEqual({ state: 'retrying', errorCode: 'PROVIDER_NETWORK' });
    expect(state.captures.remote).toEqual({ state: 'running', errorCode: null });
    expect(state.log.map((e) => e.type)).toEqual(['gap', 'error']);
    expect(new Set(state.log.map((e) => e.id)).size).toBe(2);
  });

  it('drops unfinished partials when the session ends', () => {
    const state = run([
      final(),
      { type: 'caption.partial', segment_tmp_id: 'x', source: 'mic', text: 'cut off' },
      { type: 'session.ended', ended_at: 1 },
    ]);
    expect(state.endedAt).toBe(1);
    expect(state.lines.map((l) => l.text)).toEqual(['Hello team']);
  });
});

describe('formatOffset', () => {
  it('formats session-relative milliseconds', () => {
    expect(formatOffset(0)).toBe('00:00');
    expect(formatOffset(65_900)).toBe('01:05');
    expect(formatOffset(3_725_000)).toBe('1:02:05');
  });
});
